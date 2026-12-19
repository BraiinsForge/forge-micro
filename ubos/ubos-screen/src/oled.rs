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

//! The SH1106 OLED: the boot logo of the brand, then four status lines
//! in Braiins Sans.
//!
//! Architecture: `../../../docs/OVERVIEW.md`.

use core::iter;

use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

use ubos_display::screen::{Screen, Snapshot};
use ubos_display::sh1106::SIZE;
use ubos_net::ntp;

use crate::font::{self, COVERAGE_MAX, Font, TEXT_BYTES, text};

#[cfg(test)]
#[path = "tests/oled.rs"]
mod tests;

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
