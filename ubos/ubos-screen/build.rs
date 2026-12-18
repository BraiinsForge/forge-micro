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

//! Renders the logo of the brand for each screen that shows it at boot.
//!
//! A brand keeps one logo, `screen-logo.svg` in the directory that
//! `UBOS_BRAND` names, and a screen needs it in its own size and color
//! depth. So the logo is rendered here, scaled by one factor to fit the
//! screen inside a margin, and the firmware embeds the result.
//!
//! The rasterizer decides each pixel, so a new version of it can change
//! a logo with no edit to the brand. `screen-logo.sha256` beside the logo
//! records the hash of each rendering, and the build stops when a
//! rendering has another hash.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use resvg::tiny_skia::{IntSize, Pixmap, Size, Transform};
use resvg::usvg;
use sha2::{Digest, Sha256};

const LOGO_FILE: &str = "screen-logo.svg";
const HASH_FILE: &str = "screen-logo.sha256";

/// A pixel of the OLED is lit when the logo covers half of it or more.
const LIT: u8 = 0x80;
const BITS_PER_BYTE: u32 = u8::BITS;

/// The LCD takes 16 levels of coverage, two pixels to a byte.
const ALPHA_PER_COVERAGE: u8 = 0x11;
const NIBBLE_BITS: u8 = 4;
const PIXELS_PER_BYTE: usize = 2;

/// A screen and the margin that the logo keeps to each of its edges.
struct Screen {
    /// The name of the screen in the hash file and in the output file.
    name: &'static str,
    width: u32,
    height: u32,
    margin: u32,
}

// A build script cannot name the sizes of `ubos_display`, so they stand
// here again. The type of `oled::LOGO` and the parse of `logo::BRAND`
// fail the build when a logo does not fit the screen of the driver.
const OLED: Screen = Screen {
    name: "oled",
    width: 128,
    height: 64,
    margin: 2,
};
const LCD: Screen = Screen {
    name: "lcd",
    width: 480,
    height: 320,
    margin: 40,
};

impl Screen {
    /// The logo at the largest size that keeps its shape and fits the
    /// screen inside the margins.
    fn fit(&self, logo: &usvg::Tree) -> Pixmap {
        let area = IntSize::from_wh(self.width - 2 * self.margin, self.height - 2 * self.margin)
            .expect("BUG: a screen is larger than its margins");
        let size = logo.size().scale_to(area.to_size());
        let scale = size.width() / logo.size().width();
        // Rounded up, because the nearest size cuts the last part of a
        // pixel off the logo. The size still fits, since the area is whole.
        let size = Size::from_wh(size.width().ceil(), size.height().ceil())
            .expect("BUG: a fitted logo has no size")
            .to_int_size();
        let mut pixmap =
            Pixmap::new(size.width(), size.height()).expect("BUG: a fitted logo has no pixels");
        resvg::render(
            logo,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        pixmap
    }

    /// The whole screen with `logo` in its middle, one bit a pixel in rows
    /// from the top, with the leftmost pixel of a byte in its highest bit.
    fn bits(&self, logo: &Pixmap) -> Vec<u8> {
        let left = (self.width - logo.width()) / 2;
        let top = (self.height - logo.height()) / 2;
        let lit = |x: u32, y: u32| {
            x.checked_sub(left)
                .zip(y.checked_sub(top))
                .filter(|(x, _)| *x < logo.width())
                .and_then(|(x, y)| logo.pixel(x, y))
                .is_some_and(|pixel| pixel.alpha() >= LIT)
        };
        let mut bytes = Vec::new();
        for y in 0..self.height {
            for byte in 0..self.width / BITS_PER_BYTE {
                bytes.push((0..BITS_PER_BYTE).fold(0, |bits, bit| {
                    bits << 1 | u8::from(lit(byte * BITS_PER_BYTE + bit, y))
                }));
            }
        }
        bytes
    }
}

/// The line of a hash file that records the `rendering` of `name`.
fn hash_line(name: &str, rendering: &[u8]) -> String {
    let hash = Sha256::digest(rendering)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("BUG: a string takes every write");
            hex
        });
    format!("{hash}  {name}")
}

/// The file that `logo::Logo::new` parses: the width and the height of
/// `logo`, then its rows of coverage in the layout of a glyph file.
fn coverage(logo: &Pixmap) -> Vec<u8> {
    let size = [logo.width(), logo.height()]
        .map(|pixels| u16::try_from(pixels).expect("BUG: a logo fits two bytes a side"));
    let width = usize::from(size[0]);
    let rows = logo.pixels().chunks(width).flat_map(|row| {
        row.chunks(PIXELS_PER_BYTE).map(|pair| {
            let [left, right] = [0, 1].map(|pixel| {
                // The nearest of the 16 levels.
                pair.get(pixel).map_or(0, |pixel| {
                    pixel.alpha().saturating_add(ALPHA_PER_COVERAGE / 2) / ALPHA_PER_COVERAGE
                })
            });
            left << NIBBLE_BITS | right
        })
    });
    size.into_iter()
        .flat_map(u16::to_le_bytes)
        .chain(rows)
        .collect()
}

fn main() {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("BUG: OUT_DIR unset by cargo"));
    // `relative = true` on the declaration resolves the value against
    // the board's crate directory, so this is an absolute path whichever
    // directory cargo ran in.
    let brand_dir = PathBuf::from(env::var_os("UBOS_BRAND").expect(
        "BUG: UBOS_BRAND is not set. Declare the brand directory in the board's .cargo/config.toml",
    ));
    let logo_path = brand_dir.join(LOGO_FILE);
    let hash_path = brand_dir.join(HASH_FILE);
    let svg =
        fs::read(&logo_path).unwrap_or_else(|_| panic!("BUG: read logo {}", logo_path.display()));
    let logo = usvg::Tree::from_data(&svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .unwrap_or_else(|e| panic!("BUG: parse logo {}: {e}", logo_path.display()));

    let oled = OLED.bits(&OLED.fit(&logo));
    let lcd = LCD.fit(&logo);
    let lcd_rows = coverage(&lcd);
    let lines = [hash_line(OLED.name, &oled), hash_line(LCD.name, &lcd_rows)];

    // A PBM image is a header and these same bits, so the copy with the
    // header is what a person opens to look at the logo of the OLED.
    let oled_view = out_dir.join("oled-logo.pbm");
    let header = format!("P4 {} {}\n", OLED.width, OLED.height);
    fs::write(&oled_view, [header.as_bytes(), &oled].concat())
        .expect("BUG: write the view of the logo of the OLED");
    fs::write(out_dir.join("oled-logo.bin"), oled).expect("BUG: write the logo of the OLED");
    // The PNG is what a person opens to look at the logo of the LCD.
    let lcd_view = out_dir.join("lcd-logo.png");
    lcd.save_png(&lcd_view)
        .expect("BUG: write the view of the logo of the LCD");
    fs::write(out_dir.join("lcd-logo.bin"), lcd_rows).expect("BUG: write the logo of the LCD");

    let recorded = fs::read_to_string(&hash_path)
        .unwrap_or_else(|_| panic!("BUG: read hash file {}", hash_path.display()));
    assert!(
        recorded.lines().eq(&lines),
        "The logo of the brand does not render to the recorded pixels. \
         Look at these two images:\n{}\n{}\n\
         A build under nix deletes them. To keep them, run `cargo build` \
         in the directory of the board crate.\n\
         If they are correct, make these the two lines of {}:\n{}",
        oled_view.display(),
        lcd_view.display(),
        hash_path.display(),
        lines.join("\n"),
    );

    println!("cargo:rerun-if-env-changed=UBOS_BRAND");
    for path in [&logo_path, &hash_path] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
