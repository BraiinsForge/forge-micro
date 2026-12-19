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

//! Renders what a screen draws and the firmware cannot render: the logo
//! of the brand for each screen that shows it at boot, and the glyphs of
//! the text.
//!
//! # The logo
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
//!
//! # The glyphs
//!
//! The firmware has no font rasterizer, so each font that a screen draws
//! is rendered here from its file in `fonts/`, into a glyph file that
//! `Font::new` in `src/font.rs` parses. A glyph file holds printable
//! ASCII and the degree sign at whole-pixel advances, without kerning and
//! without hinting. The font of the OLED is fitted to the pixels instead,
//! as [`GlyphFile::fitted`] says. `glyphs.sha256` beside the fonts records
//! the hash of each glyph file, for the reason the hash file of a logo
//! has.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use resvg::tiny_skia::{FillRule, IntSize, Paint, PathBuilder, Pixmap, Size, Transform};
use resvg::usvg;
use sha2::{Digest, Sha256};

const LOGO_FILE: &str = "screen-logo.svg";
const HASH_FILE: &str = "screen-logo.sha256";

/// A pixel of the OLED is lit when the logo covers half of it or more.
const LIT: u8 = 0x80;
const BITS_PER_BYTE: u32 = u8::BITS;

/// The LCD takes 16 levels of coverage, two pixels to a byte, and so does
/// a glyph file.
const ALPHA_PER_COVERAGE: u8 = 0x11;
const NIBBLE_BITS: u8 = 4;
const PIXELS_PER_BYTE: usize = 2;

const FONT_DIR: &str = "fonts";
const GLYPH_HASH_FILE: &str = "glyphs.sha256";
/// The characters of a glyph file.
const CHARACTERS: [std::ops::RangeInclusive<char>; 2] = [' '..='~', '°'..='°'];

/// A font at one size.
struct GlyphFile {
    /// The font file in [`FONT_DIR`].
    font: &'static str,
    /// The size of the em square in pixels.
    pixels: u16,
    /// The output file, and the name of the font in the hash file.
    name: &'static str,
    /// Whether the glyphs are fitted to the pixels. A panel of one bit a
    /// pixel lights a pixel or leaves it dark, so an edge that falls
    /// inside a pixel shows as a stem of uneven width, and a panel that
    /// takes the coverage needs no fit.
    fitted: bool,
}

/// The eighths of a pixel that a fitted glyph is tried at. No move stands
/// last, because the last of the sharpest renderings wins.
const PHASES: [i8; 8] = [4, -3, 3, -2, 2, -1, 1, 0];
/// The eighths of a pixel in a pixel.
const PHASES_PER_PIXEL: i8 = 8;

const GLYPH_FILES: [GlyphFile; 3] = [
    GlyphFile {
        font: "braiinssans-regular.otf",
        // The largest size whose line is a quarter of the OLED, which
        // shows four lines.
        pixels: 11,
        name: "braiins-sans-regular-11.bin",
        fitted: true,
    },
    GlyphFile {
        font: "braiinssans-semibold.otf",
        pixels: 16,
        name: "braiins-sans-semibold-16.bin",
        fitted: false,
    },
    GlyphFile {
        font: "braiinssans-regular.otf",
        pixels: 24,
        name: "braiins-sans-regular-24.bin",
        fitted: false,
    },
];

/// The outline of a glyph as a path of the rasterizer.
struct Outline(PathBuilder);

// The fault that bars `f32` is one of an FPU of the firmware, and a build
// script runs on the host. The font parser and the rasterizer take `f32`.
#[expect(clippy::disallowed_types)]
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

impl GlyphFile {
    /// The file that `Font::new` parses: the line height, then the code,
    /// the width and the rows of coverage of each character. A glyph
    /// stands on the baseline in a box as wide as its advance, and what
    /// reaches out of the box is cut. A fitted glyph is moved along the
    /// line to where its rendering is the sharpest.
    // See `Outline`.
    #[expect(clippy::disallowed_types)]
    fn render(&self, face: &ttf_parser::Face) -> Vec<u8> {
        let scale = f32::from(self.pixels) / f32::from(face.units_per_em());
        // Whole pixels that hold the whole line: the ascent up, the
        // descent down.
        let ascent = (f32::from(face.ascender()) * scale).ceil();
        let descent = (f32::from(face.descender()) * scale).floor();
        // A capital that ends inside a row of pixels has a soft top, so a
        // fitted font is stretched until its capitals end on a row.
        let rise = if self.fitted {
            let capital = f32::from(
                face.capital_height()
                    .unwrap_or_else(|| panic!("BUG: {} has no capital height", self.font)),
            ) * scale;
            scale * capital.round() / capital
        } else {
            scale
        };
        let place = Transform::from_scale(scale, -rise).post_translate(0.0, ascent);
        let phases: &[i8] = if self.fitted { &PHASES } else { &[0] };
        let height = byte((ascent - descent).into());
        let mut file = vec![height];
        for character in CHARACTERS.into_iter().flatten() {
            let glyph = face
                .glyph_index(character)
                .unwrap_or_else(|| panic!("BUG: {} has no {character:?}", self.font));
            let advance = face
                .glyph_hor_advance(glyph)
                .unwrap_or_else(|| panic!("BUG: {character:?} of {} has no advance", self.font));
            let width = byte((f32::from(advance) * scale).round().into());
            let mut outline = Outline(PathBuilder::new());
            // A space has no outline.
            let path = face
                .outline_glyph(glyph, &mut outline)
                .and_then(|_| outline.0.finish());
            let pixmap = phases
                .iter()
                .map(|&phase| {
                    let mut pixmap =
                        Pixmap::new(width.into(), height.into()).unwrap_or_else(|| {
                            panic!("BUG: {character:?} of {} has no box", self.font)
                        });
                    if let Some(path) = &path {
                        let moved = f32::from(phase) / f32::from(PHASES_PER_PIXEL);
                        let place = place.post_translate(moved, 0.0);
                        pixmap.fill_path(path, &Paint::default(), FillRule::Winding, place, None);
                    }
                    pixmap
                })
                .max_by_key(sharpness)
                .expect("BUG: a glyph is tried at one phase or more");
            let code = u8::try_from(character).expect("BUG: a glyph file holds Latin-1");
            file.extend([code, width]);
            file.extend(rows(&pixmap));
        }
        file
    }
}

/// How far the pixels of `pixmap` are from the coverage that lights a
/// pixel of the OLED, which is how surely each one is lit or dark.
fn sharpness(pixmap: &Pixmap) -> u32 {
    pixmap
        .pixels()
        .iter()
        .map(|pixel| u32::from(pixel.alpha().abs_diff(LIT)))
        .sum()
}

/// A whole count of pixels, in the one byte that a glyph file gives it.
fn byte(pixels: f64) -> u8 {
    assert!(
        pixels.fract() == 0.0 && (0.0..=f64::from(u8::MAX)).contains(&pixels),
        "BUG: {pixels} pixels do not fit a byte of a glyph file"
    );
    // Checked above, so the cast keeps the value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = pixels as u8;
    byte
}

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

/// The rows of coverage of `pixmap`, each row starting on a byte.
fn rows(pixmap: &Pixmap) -> impl Iterator<Item = u8> {
    let width = pixmap.width() as usize;
    pixmap.pixels().chunks(width).flat_map(|row| {
        row.chunks(PIXELS_PER_BYTE).map(|pair| {
            let [left, right] = [0, 1].map(|pixel| {
                // The nearest of the 16 levels.
                pair.get(pixel).map_or(0, |pixel| {
                    pixel.alpha().saturating_add(ALPHA_PER_COVERAGE / 2) / ALPHA_PER_COVERAGE
                })
            });
            left << NIBBLE_BITS | right
        })
    })
}

/// The file that `logo::Logo::new` parses: the width and the height of
/// `logo`, then its rows of coverage in the layout of a glyph file.
fn coverage(logo: &Pixmap) -> Vec<u8> {
    [logo.width(), logo.height()]
        .map(|pixels| u16::try_from(pixels).expect("BUG: a logo fits two bytes a side"))
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .chain(rows(logo))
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

    let fonts = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("BUG: CARGO_MANIFEST_DIR unset by cargo"),
    )
    .join(FONT_DIR);
    let glyph_hash_path = fonts.join(GLYPH_HASH_FILE);
    let mut glyph_lines = Vec::new();
    for glyph_file in GLYPH_FILES {
        let font_path = fonts.join(glyph_file.font);
        let font = fs::read(&font_path)
            .unwrap_or_else(|_| panic!("BUG: read font {}", font_path.display()));
        let face = ttf_parser::Face::parse(&font, 0)
            .unwrap_or_else(|e| panic!("BUG: parse font {}: {e}", font_path.display()));
        let glyphs = glyph_file.render(&face);
        glyph_lines.push(hash_line(glyph_file.name, &glyphs));
        fs::write(out_dir.join(glyph_file.name), glyphs)
            .unwrap_or_else(|_| panic!("BUG: write glyph file {}", glyph_file.name));
        println!("cargo:rerun-if-changed={}", font_path.display());
    }
    let recorded = fs::read_to_string(&glyph_hash_path)
        .unwrap_or_else(|_| panic!("BUG: read hash file {}", glyph_hash_path.display()));
    assert!(
        recorded.lines().eq(&glyph_lines),
        "The fonts do not render to the recorded glyphs. \
         If a font, a size or the rasterizer changed and the text on the \
         screens is correct, make these the lines of {}:\n{}",
        glyph_hash_path.display(),
        glyph_lines.join("\n"),
    );
    println!("cargo:rerun-if-changed={}", glyph_hash_path.display());

    println!("cargo:rerun-if-env-changed=UBOS_BRAND");
    for path in [&logo_path, &hash_path] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
