// Copyright (C) 2026  Braiins Systems s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. reserves the right to grant any party a license
// to this program, or any part thereof, under any terms, and such a grant
// shall be considered distinct from the grant above.

//! The dashboard of the front panel: a grid of two columns and four rows,
//! each cell a grey label over a white value in Braiins Sans.
//!
//! Each glyph is filled straight into the memory of the LCD, so the grid
//! needs no framebuffer of the screen.

use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::pixelcolor::Rgb888;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use embedded_hal::digital::OutputPin;
use embedded_hal_async::spi::SpiBus;
use ubos_config::ControlTarget;
use ubos_mining::MiningState;

use ubos_display::lcd::{Lcd, SCREEN, SIZE};

use crate::color::BACKGROUND_COLOR;
use crate::font::Font;

/// How long the boot logo stays before the grid replaces it.
const LOGO_HOLD: Duration = Duration::from_secs(3);
/// How often the values are redrawn.
const REFRESH: Duration = Duration::from_secs(1);

const COLUMNS: u32 = 2;
const ROWS: u32 = 4;
const CELL: Size = Size::new(SIZE.width / COLUMNS, SIZE.height / ROWS);

static LABEL_FONT: Font = Font::new(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/braiins-sans-semibold-16.bin"
)));
static VALUE_FONT: Font = Font::new(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/braiins-sans-regular-24.bin"
)));
const LABEL_COLOR: Rgb888 = Rgb888::new(0x8D, 0x8D, 0x8D);
const VALUE_COLOR: Rgb888 = Rgb888::WHITE;

/// The left inset of the text in its cell.
const INSET: u32 = 8;
/// A line of text, as wide as a cell less its insets.
const LINE_WIDTH: u32 = CELL.width - 2 * INSET;

/// Room for the longest value a line shows.
const VALUE_BYTES: usize = 32;

const HPS_PER_HUNDREDTH_TH: u64 = 10_000_000_000;
const MV_PER_HUNDREDTH_V: u32 = 10;
const MW_PER_W: u32 = 1_000;
const HUNDREDTHS_PER_UNIT: u64 = 100;
const SECS_PER_MINUTE: u64 = 60;
const SECS_PER_HOUR: u64 = 3_600;
const SECS_PER_DAY: u64 = 86_400;

/// The handles the dashboard reads.
#[derive(Clone, Copy)]
pub struct Sources {
    /// The hashrate of the chains and the state of the miner.
    pub mining: ubos_mining::Handle,
    /// The filtered temperatures.
    pub thermal: ubos_thermal::Handle,
    /// The power and the output voltage of the PSU.
    pub psu: ubos_psu::Handle,
    /// The fan speed and duty, and whether the fan control follows a target.
    pub cooling: ubos_cooling::Handle,
    /// The IP address of the board.
    pub net: ubos_net::net::Handle,
    /// The target temperature of the fan control.
    pub config: ubos_config::Handle,
}

/// Writes the value of a cell into the buffer, `None` while it is unknown.
type Value = for<'a> fn(Sources, ControlTarget, &'a mut [u8]) -> Option<&'a str>;

/// The cells of the web dashboard, left to right and then top to bottom.
// TODO: the web dashboard also shows the reason of a stop, the link to the
// board, the time in UTC and the ambient temperature, and the Braiins Mini
// Miner the BTC price and the MCR.
const CELLS: [(&str, Value); 8] = [
    ("Real Hashrate", |sources, _, buffer| {
        let hashrate = sources.mining.chains().machine_hashrate().hps();
        text(
            buffer,
            format_args!("{} TH/s", Hundredths(hashrate / HPS_PER_HUNDREDTH_TH)),
        )
    }),
    // The target is in force only while the fan control follows it.
    ("Temperature / Target", |sources, target, buffer| {
        let measured = sources.thermal.filtered()?.temp_stats(target.source)?;
        let celsius = measured.max.celsius_i32();
        if sources.cooling.current()?.control_source.is_some() {
            let target = target.temp.celsius_i32();
            text(buffer, format_args!("{celsius} °C / {target} °C"))
        } else {
            text(buffer, format_args!("{celsius} °C / -"))
        }
    }),
    ("Power in / out", |sources, _, buffer| {
        let psu = sources.psu.current()?;
        let [input, output] =
            [psu.input_power, psu.output_power].map(|power| power.mw() / MW_PER_W);
        text(buffer, format_args!("{input} W / {output} W"))
    }),
    ("Voltage set / measured", |sources, _, buffer| {
        let psu = sources.psu.current()?;
        let [set, measured] = [psu.output_voltage_set, psu.output_voltage_measured]
            .map(|voltage| Hundredths((voltage.mv() / MV_PER_HUNDREDTH_V).into()));
        text(buffer, format_args!("{set} V / {measured} V"))
    }),
    ("Fan speed / PWM", |sources, _, buffer| {
        let fan = sources.cooling.current()?;
        text(
            buffer,
            format_args!("{} RPM / {} %", fan.rpms.fastest().rpm(), fan.pwm.percent()),
        )
    }),
    ("Uptime", |_, _, buffer| {
        uptime(buffer, Instant::now().as_secs())
    }),
    ("Status", |sources, _, _| sources.mining.state().map(status)),
    ("IP address", |sources, _, buffer| {
        let ipv4 = sources.net.current()?.ipv4?;
        text(buffer, format_args!("{ipv4}"))
    }),
];

/// A count of hundredths, shown as units with two decimals.
struct Hundredths(u64);

impl core::fmt::Display for Hundredths {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self(hundredths) = self;
        write!(
            formatter,
            "{}.{:02}",
            hundredths / HUNDREDTHS_PER_UNIT,
            hundredths % HUNDREDTHS_PER_UNIT
        )
    }
}

/// Keeps the boot logo a while, then draws the labels once and the values
/// forever.
///
/// Every result is dropped, because a transient SPI fault must not stop
/// the display for good.
pub async fn run<SPI, DC, RST>(lcd: &mut Lcd<SPI, DC, RST>, sources: Sources) -> !
where
    SPI: SpiBus,
    DC: OutputPin<Error = core::convert::Infallible>,
    RST: OutputPin<Error = core::convert::Infallible>,
{
    // The label sits over the value, the pair centered in its cell.
    let label = Size::new(
        INSET,
        (CELL.height - LABEL_FONT.height() - VALUE_FONT.height()) / 2,
    );
    let value = label + Size::new(0, LABEL_FONT.height());
    Timer::after(LOGO_HOLD).await;
    let _ = lcd.fill_solid(SCREEN, BACKGROUND_COLOR).await;
    for (cell, (text, _)) in cells().zip(CELLS) {
        let _ = draw_text(lcd, cell + label, &LABEL_FONT, text, LABEL_COLOR).await;
    }
    loop {
        let target = sources.config.current().await.cooling.target;
        for (cell, (_, read)) in cells().zip(CELLS) {
            let mut buffer = [0; VALUE_BYTES];
            let text = read(sources, target, &mut buffer).unwrap_or("-");
            let _ = draw_text(lcd, cell + value, &VALUE_FONT, text, VALUE_COLOR).await;
        }
        Timer::after(REFRESH).await;
    }
}

/// Draws `text` in `color` on [`BACKGROUND_COLOR`], a glyph at a time,
/// then fills the rest of the line with the background, which covers what
/// the last text at `top_left` left behind.
async fn draw_text<SPI, DC, RST>(
    lcd: &mut Lcd<SPI, DC, RST>,
    top_left: Point,
    font: &Font,
    text: &str,
    color: Rgb888,
) -> Result<(), SPI::Error>
where
    SPI: SpiBus,
    DC: OutputPin<Error = core::convert::Infallible>,
    RST: OutputPin<Error = core::convert::Infallible>,
{
    let mut x = 0;
    for glyph in text.chars().filter_map(|character| font.glyph(character)) {
        if x + glyph.width() > LINE_WIDTH {
            break;
        }
        let size = Size::new(glyph.width(), font.height());
        let area = Rectangle::new(top_left + Size::new(x, 0), size);
        lcd.fill(area, glyph.pixels(color)).await?;
        x += glyph.width();
    }
    let rest = Rectangle::new(
        top_left + Size::new(x, 0),
        Size::new(LINE_WIDTH - x, font.height()),
    );
    lcd.fill_solid(rest, BACKGROUND_COLOR).await
}

/// The top-left corner of each cell, in the order of [`CELLS`].
fn cells() -> impl Iterator<Item = Point> {
    (0..ROWS).flat_map(|row| {
        (0..COLUMNS).map(move |column| Point::zero() + CELL.component_mul(Size::new(column, row)))
    })
}

fn text<'a>(buffer: &'a mut [u8], args: core::fmt::Arguments<'_>) -> Option<&'a str> {
    format_no_std::show(buffer, args).ok()
}

fn status(state: MiningState) -> &'static str {
    match state {
        MiningState::WaitingForPool => "Waiting for pool",
        MiningState::Starting => "Starting",
        MiningState::Running => "Running",
        MiningState::Stopped => "Stopped",
        MiningState::NoTemperature => "No temperature",
        MiningState::ChainFailed => "Chain failed",
    }
}

fn uptime(buffer: &mut [u8], secs: u64) -> Option<&str> {
    let days = secs / SECS_PER_DAY;
    let hours = secs % SECS_PER_DAY / SECS_PER_HOUR;
    let minutes = secs % SECS_PER_HOUR / SECS_PER_MINUTE;
    let seconds = secs % SECS_PER_MINUTE;
    match (days, hours) {
        (0, 0) => text(buffer, format_args!("{minutes}m {seconds}s")),
        (0, _) => text(buffer, format_args!("{hours}h {minutes}m")),
        _ => text(buffer, format_args!("{days}d {hours}h {minutes}m")),
    }
}

/// Task shell around [`run`].
#[macro_export]
macro_rules! dashboard_task {
    ($lcd:ty) => {
        #[embassy_executor::task]
        async fn dashboard_task(mut lcd: $lcd, sources: $crate::dashboard::Sources) -> ! {
            $crate::dashboard::run(&mut lcd, sources).await
        }
    };
}
