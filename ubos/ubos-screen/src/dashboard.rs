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
//! The labels never change, so they are the backdrop with the background
//! of the screen, and a frame draws the values alone. The driver writes
//! each fill straight into the memory of the LCD, so the grid needs no
//! framebuffer of the screen.

use core::iter;

use embedded_graphics::pixelcolor::Rgb888;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use ubos_mining::MiningState;

use ubos_display::lcd::{SCREEN, SIZE};
use ubos_display::screen::{Screen, Snapshot};

use crate::color::BACKGROUND_COLOR;
use crate::font::{self, Font, TEXT_BYTES, text};
use crate::logo;

#[cfg(test)]
#[path = "tests/dashboard.rs"]
mod tests;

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

const HPS_PER_HUNDREDTH_TH: u64 = 10_000_000_000;
const MV_PER_HUNDREDTH_V: u32 = 10;
const MW_PER_W: u32 = 1_000;
const HUNDREDTHS_PER_UNIT: u64 = 100;
const SECS_PER_MINUTE: u64 = 60;
const SECS_PER_HOUR: u64 = 3_600;
const SECS_PER_DAY: u64 = 86_400;

/// The screen of the LCD of a front panel.
pub struct Dashboard;

impl Screen for Dashboard {
    type Color = Rgb888;

    fn boot(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888>)> {
        iter::once((SCREEN, logo::BRAND.colors()))
    }

    fn backdrop(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888>)> {
        let background = iter::once((SCREEN, None));
        let labels = labels().map(|(area, colors)| (area, Some(colors)));
        background.chain(labels).map(|(area, colors)| {
            // A fill with no colors of its own is all background.
            let colors = colors
                .into_iter()
                .flatten()
                .chain(iter::repeat(BACKGROUND_COLOR))
                .take((area.size.width * area.size.height) as usize);
            (area, colors)
        })
    }

    fn frame(
        &self,
        snapshot: &Snapshot,
    ) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888>)> {
        values(snapshot)
    }
}

/// The fills of the value of each cell. Each covers its whole line, so it
/// also clears the value before it.
fn values(
    snapshot: &Snapshot,
) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888> + use<>)> + use<> {
    let snapshot = *snapshot;
    cells().zip(CELLS).flat_map(move |(cell, (_, read))| {
        let mut buffer = [0; TEXT_BYTES];
        let text = read(&snapshot, &mut buffer).unwrap_or("-");
        line(cell + value_offset(), &VALUE_FONT, text, VALUE_COLOR)
    })
}

/// Writes the value of a cell into the buffer, `None` while it is unknown.
type Value = for<'a> fn(&Snapshot, &'a mut [u8]) -> Option<&'a str>;

/// The cells of the web dashboard, left to right and then top to bottom.
// TODO: the web dashboard also shows the reason of a stop, the link to the
// board, the time in UTC and the ambient temperature, and the Braiins Mini
// Miner the BTC price and the MCR.
const CELLS: [(&str, Value); 8] = [
    ("Real Hashrate", |snapshot, buffer| {
        text(
            buffer,
            format_args!(
                "{} TH/s",
                Hundredths(snapshot.hashrate.hps() / HPS_PER_HUNDREDTH_TH)
            ),
        )
    }),
    ("Temperature / Target", |snapshot, buffer| {
        let celsius = snapshot.temperature?.celsius_i32();
        let Some(target) = snapshot.target else {
            return text(buffer, format_args!("{celsius} °C / -"));
        };
        let target = target.celsius_i32();
        text(buffer, format_args!("{celsius} °C / {target} °C"))
    }),
    ("Power in / out", |snapshot, buffer| {
        let psu = snapshot.psu?;
        let [wall, rail] = [psu.wall_power, psu.rail_power]
            .map(|power| Watts(power.map(|power| power.mw() / MW_PER_W)));
        text(buffer, format_args!("{wall} / {rail}"))
    }),
    ("Voltage set / measured", |snapshot, buffer| {
        let psu = snapshot.psu?;
        let [set, measured] = [psu.output_voltage_set, psu.output_voltage_measured]
            .map(|voltage| Hundredths((voltage.mv() / MV_PER_HUNDREDTH_V).into()));
        text(buffer, format_args!("{set} V / {measured} V"))
    }),
    ("Fan speed / PWM", |snapshot, buffer| {
        let (rpm, percent) = (snapshot.fan_rpm?.rpm(), snapshot.fan_pwm?.percent());
        text(buffer, format_args!("{rpm} RPM / {percent} %"))
    }),
    ("Uptime", |snapshot, buffer| {
        uptime(buffer, snapshot.uptime.as_secs())
    }),
    ("Status", |snapshot, _| snapshot.state.map(status)),
    ("IP address", |snapshot, buffer| {
        text(buffer, format_args!("{}", snapshot.ipv4?))
    }),
];

// `codes` keeps the first `TEXT_BYTES` characters of a line, so a longer
// label would lose its end.
const _: () = {
    let mut index = 0;
    while index < CELLS.len() {
        assert!(CELLS[index].0.len() <= TEXT_BYTES);
        index += 1;
    }
};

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

/// A power in whole watts, or `-` for a power the supply does not
/// measure.
struct Watts(Option<u32>);

impl core::fmt::Display for Watts {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self(watts) = self;
        match watts {
            Some(watts) => write!(formatter, "{watts} W"),
            None => formatter.write_str("-"),
        }
    }
}

/// The fills of the label of each cell.
fn labels() -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888>)> {
    cells()
        .zip(CELLS)
        .flat_map(|(cell, (text, _))| line(cell + label_offset(), &LABEL_FONT, text, LABEL_COLOR))
}

/// Where the label starts in its cell. It sits over the value, the pair
/// centered in the cell.
fn label_offset() -> Size {
    Size::new(
        INSET,
        (CELL.height - LABEL_FONT.height() - VALUE_FONT.height()) / 2,
    )
}

fn value_offset() -> Size {
    label_offset() + Size::new(0, LABEL_FONT.height())
}

/// The fills of a line of text at `top_left`: each glyph that fits in
/// `color`, then the rest of the line in [`BACKGROUND_COLOR`].
fn line(
    top_left: Point,
    font: &'static Font,
    text: &str,
    color: Rgb888,
) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888> + use<>)> + use<> {
    font::line(top_left, LINE_WIDTH, font, text, move |coverage| {
        font::shade(color, coverage)
    })
}

/// The top-left corner of each cell, in the order of [`CELLS`].
fn cells() -> impl Iterator<Item = Point> {
    (0..ROWS).flat_map(|row| {
        (0..COLUMNS).map(move |column| Point::zero() + CELL.component_mul(Size::new(column, row)))
    })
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
