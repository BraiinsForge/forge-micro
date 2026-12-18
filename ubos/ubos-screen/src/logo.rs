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

//! The boot logo of the front panel: the logo of the brand in the middle
//! of the screen, on the background.
//!
//! `build.rs` renders the logo to fit the screen, as rows of coverage in
//! the layout of a glyph file, so the firmware decodes nothing and
//! [`Logo::colors`] reads the rows straight from the flash.

use core::iter;

use embedded_graphics::geometry::Size;
use embedded_graphics::pixelcolor::Rgb888;
use embedded_graphics::prelude::*;

use ubos_display::lcd::SIZE;

use crate::color::BACKGROUND_COLOR;
use crate::font::{self, PIXELS_PER_BYTE};

#[cfg(test)]
#[path = "tests/logo.rs"]
mod tests;

/// A logo file holds the shape of the logo and no color, and the screen
/// shows it in this one.
const COLOR: Rgb888 = Rgb888::WHITE;

/// The logo of the brand that the board ships.
pub(crate) static BRAND: Logo =
    Logo::new(include_bytes!(concat!(env!("OUT_DIR"), "/lcd-logo.bin")));

/// A logo that fits the screen, as rows of coverage.
pub(crate) struct Logo {
    size: Size,
    rows: &'static [u8],
}

impl Logo {
    /// Parses a logo file: the width and the height in pixels, each as two
    /// bytes with the low one first, then the rows of coverage in the
    /// layout that a glyph file has.
    ///
    /// # Panics
    ///
    /// On a file of another shape or a logo larger than the screen, which
    /// fails the build of a `static`.
    const fn new(file: &'static [u8]) -> Self {
        let [width_low, width_high, height_low, height_high, rows @ ..] = file else {
            panic!("BUG: a logo file starts with its width and its height");
        };
        let width = u16::from_le_bytes([*width_low, *width_high]);
        let height = u16::from_le_bytes([*height_low, *height_high]);
        assert!(
            width as u32 <= SIZE.width && height as u32 <= SIZE.height,
            "BUG: a logo is larger than the screen"
        );
        assert!(
            rows.len() == height as usize * (width as usize).div_ceil(PIXELS_PER_BYTE),
            "BUG: a logo file does not hold its rows"
        );
        Self {
            size: Size::new(width as u32, height as u32),
            rows,
        }
    }

    /// The colors of the screen row by row, with the logo in the middle
    /// on [`BACKGROUND_COLOR`].
    pub(crate) fn colors(&self) -> impl Iterator<Item = Rgb888> {
        let Size { width, height } = SIZE - self.size;
        let (left, top) = (width / 2, height / 2);
        let background = |pixels: u32| iter::repeat_n(BACKGROUND_COLOR, pixels as usize);
        let logo_width = self.size.width as usize;
        // The screen fills row by row: the rows above the logo, each row of
        // the logo between its margins, then the rows below it.
        let rows = self
            .rows
            .chunks(logo_width.div_ceil(PIXELS_PER_BYTE))
            .flat_map(move |row| {
                background(left)
                    .chain(
                        font::coverage(row, logo_width)
                            .map(|coverage| font::shade(COLOR, coverage)),
                    )
                    .chain(background(width - left))
            });
        background(top * SIZE.width)
            .chain(rows)
            .chain(background((height - top) * SIZE.width))
    }
}
