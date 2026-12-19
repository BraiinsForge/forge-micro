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

//! Shared OLED display rendering and task loop for the SH1106 128x64 display.
//!
//! Architecture: `../../../docs/OVERVIEW.md`.

use core::iter;

use embassy_time::{Duration, Timer};
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use embedded_graphics::text::Text;
use embedded_hal::digital::OutputPin;
use profont::PROFONT_12_POINT;

use ubos_display::screen::{Screen, Snapshot};
use ubos_display::sh1106::{SIZE, Sh1106};
use ubos_net::ntp;

use crate::font::{self, COVERAGE_MAX, Font, TEXT_BYTES, text};

/// A boot logo: each pixel of the screen as one bit, in rows from the top,
/// with the leftmost pixel of a byte in its highest bit.
type Logo = [u8; (SIZE.width * SIZE.height / u8::BITS) as usize];

/// The logo of the brand that the board ships, which `build.rs` renders.
static LOGO: Logo = *include_bytes!(concat!(env!("OUT_DIR"), "/oled-logo.bin"));

/// `build.rs` renders it at the size whose line is the pitch of the lines.
static FONT: Font = Font::new(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/braiins-sans-regular-11.bin"
)));

// The lines replace the frame before them only when they cover the screen.
const _: () = assert!(FONT.height() * LINE_COUNT == SIZE.height);

/// A pixel is lit when a glyph covers half of it or more.
const LIT: u8 = COVERAGE_MAX.div_ceil(2);

/// The screen of the SH1106 OLED.
pub struct Oled;

impl Screen for Oled {
    type Color = BinaryColor;

    fn boot(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = BinaryColor>)> {
        iter::once((Rectangle::new(Point::zero(), SIZE), pixels(&LOGO)))
    }

    /// None, because the lines of a frame cover the screen.
    fn backdrop(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = BinaryColor>)> {
        iter::empty::<(_, iter::Empty<_>)>()
    }

    fn frame(
        &self,
        snapshot: &Snapshot,
    ) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = BinaryColor>)> {
        lines(snapshot)
    }
}

/// The pixels of `logo`, row by row.
fn pixels(logo: &Logo) -> impl Iterator<Item = BinaryColor> {
    logo.iter().flat_map(|byte| {
        (0..u8::BITS)
            .rev()
            .map(move |bit| BinaryColor::from(byte >> bit & 1 != 0))
    })
}

/// Writes the text of a line into the buffer, `None` when it does not fit.
type Line = for<'a> fn(&Snapshot, &'a mut [u8]) -> Option<&'a str>;

const LINE_COUNT: u32 = 4;

/// The lines, top to bottom.
const LINES: [Line; LINE_COUNT as usize] = [
    |snapshot, buffer| match snapshot.ipv4 {
        Some(ipv4) => text(buffer, format_args!("{ipv4}")),
        None => Some("no ip"),
    },
    |snapshot, buffer| match snapshot.unix_secs {
        Some(unix_secs) => text(
            buffer,
            format_args!("{}", ntp::format_utc_time(unix_secs).as_str()),
        ),
        None => Some("no sync"),
    },
    // Blank on a board without a fan.
    |snapshot, buffer| match (snapshot.fan_pwm, snapshot.fan_rpm) {
        (Some(pwm), Some(rpm)) => {
            text(buffer, format_args!("{}% {} RPM", pwm.percent(), rpm.rpm()))
        }
        _ => Some(""),
    },
    |snapshot, buffer| text(buffer, format_args!("{}", snapshot.hashrate)),
];

/// The fills of the lines. Each covers the whole width of the screen, so
/// the lines together replace the frame before them.
fn lines(
    snapshot: &Snapshot,
) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = BinaryColor> + use<>)> + use<> {
    let snapshot = *snapshot;
    (0..).zip(LINES).flat_map(move |(index, read)| {
        let mut buffer = [0; TEXT_BYTES];
        let text = read(&snapshot, &mut buffer).unwrap_or_default();
        let top_left = Point::new(0, index * FONT.height().cast_signed());
        font::line(top_left, SIZE.width, &FONT, text, |coverage| {
            BinaryColor::from(coverage >= LIT)
        })
    })
}

/// How often the display loops re-render, blocking and async alike.
const RENDER_INTERVAL: Duration = Duration::from_secs(1);

/// Render IP, UTC time, fan PWM and RPM where a fan is present, and
/// hashrate onto the display.
///
/// The caller must call `display.flush()` afterwards to push the
/// framebuffer to the hardware.
///
/// The 16-pixel line pitch fits four baselines in the SH1106's
/// 64-pixel height; any larger pitch clips the last line.
///
/// # Errors
///
/// Returns the display's draw error if any drawing operation fails.
pub fn render<D: DrawTarget<Color = BinaryColor>>(
    display: &mut D,
    cooling: ubos_cooling::Handle,
    net: ubos_net::net::Handle,
    mining: ubos_mining::Handle,
) -> Result<(), D::Error> {
    display.clear(BinaryColor::Off)?;

    let style = MonoTextStyle::new(&PROFONT_12_POINT, BinaryColor::On);

    // Line 1: IP address from DHCP, or "no ip" if DHCP has not assigned yet.
    if let Some(ipv4) = net.current().and_then(|state| state.ipv4) {
        let octets = ipv4.octets();
        let mut ip_buffer = [0u8; 16];
        if let Ok(text) = format_no_std::show(
            &mut ip_buffer,
            format_args!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3]),
        ) {
            Text::new(text, Point::new(0, 13), style).draw(display)?;
        }
    } else {
        Text::new("no ip", Point::new(0, 13), style).draw(display)?;
    }

    // Line 2: UTC time from NTP, or "no sync" if NTP has not completed.
    if let Some(unix_secs) = net.unix_secs() {
        let time = ntp::format_utc_time(unix_secs);
        Text::new(time.as_str(), Point::new(0, 29), style).draw(display)?;
    } else {
        Text::new("no sync", Point::new(0, 29), style).draw(display)?;
    }

    // Line 3: fan PWM and RPM, published by the cooling task. `current()`
    // is `None` on boards without a fan, so line 3 stays blank there.
    if let Some(fan) = cooling.current() {
        let mut fan_buffer = [0u8; 24];
        if let Ok(text) = format_no_std::show(
            &mut fan_buffer,
            format_args!("{}% {} RPM", fan.pwm.percent(), fan.rpms.fastest().rpm()),
        ) {
            Text::new(text, Point::new(0, 45), style).draw(display)?;
        }
    }

    // Line 4: current hashrate. Its text switches to GH/s at 1 GH/s, so
    // 24 bytes covers both representations.
    let hashrate = mining.chains().machine_hashrate();
    let mut hashrate_buffer = [0u8; 24];
    if let Ok(text) = format_no_std::show(&mut hashrate_buffer, format_args!("{hashrate}")) {
        Text::new(text, Point::new(0, 61), style).draw(display)?;
    }

    Ok(())
}

/// Run the display loop forever over a blocking SPI bus, rendering once
/// per second.
///
/// For a board whose DMA channels are all claimed, so the display bus
/// cannot go async. Each flush stalls the executor for one full-frame
/// transfer, about two milliseconds at the usual clock.
///
/// Every result is dropped because a transient SPI fault must not stop
/// the display for good.
pub async fn run_blocking<SPI: embedded_hal::spi::SpiDevice, DC: OutputPin>(
    display: &mut Sh1106<SPI, DC>,
    cooling: ubos_cooling::Handle,
    net: ubos_net::net::Handle,
    mining: ubos_mining::Handle,
) -> ! {
    let _ = display.init();
    loop {
        let _ = render(display, cooling, net, mining);
        let _ = display.flush();
        Timer::after(RENDER_INTERVAL).await;
    }
}

/// Run the display loop forever, rendering once per second.
pub async fn run<SPI: embedded_hal_async::spi::SpiDevice, DC: OutputPin>(
    display: &mut Sh1106<SPI, DC>,
    cooling: ubos_cooling::Handle,
    net: ubos_net::net::Handle,
    mining: ubos_mining::Handle,
) -> ! {
    loop {
        let _ = render(display, cooling, net, mining);
        let _ = display.flush_async().await;
        Timer::after(RENDER_INTERVAL).await;
    }
}

/// Task shell around [`run_blocking`], for a board
/// whose display bus is blocking. The reset pin is held for the same reason
/// as in [`display_task!`](crate::display_task).
#[macro_export]
macro_rules! blocking_display_task {
    ($display:ty, $reset:ty) => {
        #[embassy_executor::task]
        async fn display_task(
            mut display: $display,
            #[allow(clippy::used_underscore_binding)] _reset_pin: $reset,
            cooling: ubos_cooling::Handle,
            net: ubos_net::net::Handle,
            mining: ubos_mining::Handle,
        ) -> ! {
            $crate::oled::run_blocking(&mut display, cooling, net, mining).await
        }
    };
}

/// Task shell around [`run`], which renders the OLED
/// display.
///
/// The reset pin is moved in and held for the task's lifetime so the
/// panel's RESET line stays driven; dropping it would release the pad and
/// blank the panel. That is why the binding is unused rather than absent.
#[macro_export]
macro_rules! display_task {
    ($display:ty, $reset:ty) => {
        #[embassy_executor::task]
        async fn display_task(
            mut display: $display,
            #[allow(clippy::used_underscore_binding)] _reset_pin: $reset,
            cooling: ubos_cooling::Handle,
            net: ubos_net::net::Handle,
            mining: ubos_mining::Handle,
        ) -> ! {
            $crate::oled::run(&mut display, cooling, net, mining).await
        }
    };
}
