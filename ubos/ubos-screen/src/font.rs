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

//! Text in color for the display, from the glyph files that
//! `fonts/glyphs.py` renders, because the firmware has no font rasterizer.

use core::num::NonZeroU8;

use embedded_graphics::pixelcolor::Rgb888;
use embedded_graphics::prelude::*;

use ubos_display::lcd::over_background;

/// The characters of a glyph file: printable ASCII and the degree sign.
const GLYPHS: usize = 96;
pub(crate) const PIXELS_PER_BYTE: usize = 2;
const NIBBLE_BITS: u8 = 4;
const COVERAGE_MAX: u8 = 0x0F;
const ALPHA_PER_COVERAGE: u8 = u8::MAX / COVERAGE_MAX;

/// A proportional font with 16 levels of coverage per pixel.
pub(crate) struct Font {
    height: u8,
    glyphs: [Glyph; GLYPHS],
}

/// A character and its rows of coverage.
#[derive(Clone, Copy)]
pub(crate) struct Glyph {
    code: u8,
    width: NonZeroU8,
    rows: &'static [u8],
}

impl Font {
    /// Parses a glyph file: a byte with the line height in pixels, then a
    /// record for each glyph with its Latin-1 code, its width in pixels and
    /// its rows of coverage, two pixels to a byte with the left one in the
    /// high nibble and each row starting on a byte.
    ///
    /// # Panics
    ///
    /// On a file of another shape, which fails the build of a `static`.
    pub(crate) const fn new(file: &'static [u8]) -> Self {
        let [height, rest @ ..] = file else {
            panic!("BUG: a glyph file starts with its line height");
        };
        let mut rest = rest;
        let mut glyphs = [Glyph {
            code: 0,
            width: NonZeroU8::MIN,
            rows: &[],
        }; GLYPHS];
        let mut index = 0;
        while index < GLYPHS {
            let [code, width, tail @ ..] = rest else {
                panic!("BUG: a glyph file holds fewer glyphs than a font");
            };
            let Some(width) = NonZeroU8::new(*width) else {
                panic!("BUG: a glyph has no width");
            };
            let row_bytes = (width.get() as usize).div_ceil(PIXELS_PER_BYTE);
            let Some((rows, next)) = tail.split_at_checked(*height as usize * row_bytes) else {
                panic!("BUG: a glyph file ends inside a glyph");
            };
            glyphs[index] = Glyph {
                code: *code,
                width,
                rows,
            };
            rest = next;
            index += 1;
        }
        assert!(
            rest.is_empty(),
            "BUG: a glyph file holds more glyphs than a font"
        );
        Self {
            height: *height,
            glyphs,
        }
    }

    pub(crate) fn height(&self) -> u32 {
        self.height.into()
    }

    /// The glyph of `character`, `None` when the font lacks it.
    pub(crate) fn glyph(&self, character: char) -> Option<Glyph> {
        let code = u8::try_from(character).ok()?;
        self.glyphs.iter().copied().find(|glyph| glyph.code == code)
    }
}

impl Glyph {
    pub(crate) fn width(self) -> u32 {
        self.width.get().into()
    }

    /// Its pixels in `color` over the background of the screen, row by row.
    pub(crate) fn pixels(self, color: Rgb888) -> impl Iterator<Item = Rgb888> {
        coverage(self.rows, usize::from(self.width.get()))
            .map(move |coverage| shade(color, coverage))
    }
}

/// The coverage of the pixels of `rows`, row by row. A row holds `width`
/// pixels, two to a byte with the left one in the high nibble, and starts
/// on a byte.
pub(crate) fn coverage(rows: &'static [u8], width: usize) -> impl Iterator<Item = u8> {
    rows.chunks(width.div_ceil(PIXELS_PER_BYTE))
        .flat_map(move |row| {
            row.iter()
                .flat_map(|byte| [byte >> NIBBLE_BITS, byte & COVERAGE_MAX])
                .take(width)
        })
}

/// The color of a pixel that `color` covers at `coverage`, over the
/// background of the screen.
pub(crate) fn shade(color: Rgb888, coverage: u8) -> Rgb888 {
    over_background([
        color.r(),
        color.g(),
        color.b(),
        coverage * ALPHA_PER_COVERAGE,
    ])
}
