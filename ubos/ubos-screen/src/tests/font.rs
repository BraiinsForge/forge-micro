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

//! Unit tests for [`super::Font`] on the glyph files of the screens, and
//! for [`super::line`].

use std::vec::Vec;

use super::*;

const DEGREE_SIGN: u8 = 0xB0;

fn fonts() -> [Font; 3] {
    [
        Font::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/braiins-sans-regular-11.bin"
        ))),
        Font::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/braiins-sans-semibold-16.bin"
        ))),
        Font::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/braiins-sans-regular-24.bin"
        ))),
    ]
}

#[test]
fn a_font_holds_printable_ascii_and_the_degree_sign() {
    for font in fonts() {
        for code in (b' '..=b'~').chain([DEGREE_SIGN]) {
            assert!(font.glyph(code).is_some(), "{code:#04X}");
        }
        assert!(font.glyph(0).is_none());
    }
}

#[test]
fn a_glyph_yields_a_pixel_for_each_point_of_its_box() {
    for font in fonts() {
        for glyph in font.glyphs {
            let pixels = glyph.coverage().count();

            assert_eq!(pixels, (glyph.width() * font.height()) as usize);
        }
    }
}

#[test]
fn a_glyph_has_full_coverage_and_none() {
    for font in fonts() {
        let glyph = font.glyph(b'W').expect("a font holds W");

        assert!(glyph.coverage().any(|coverage| coverage == COVERAGE_MAX));
        assert!(glyph.coverage().any(|coverage| coverage == 0));
    }
}

#[test]
fn a_color_fades_into_the_background_with_its_coverage() {
    assert_eq!(shade(Rgb888::WHITE, COVERAGE_MAX), Rgb888::WHITE);
    assert_eq!(shade(Rgb888::WHITE, 0), Rgb888::BLACK);
    assert_eq!(shade(Rgb888::BLACK, COVERAGE_MAX), Rgb888::BLACK);
}

#[test]
fn a_text_wider_than_its_line_ends_at_the_last_glyph_that_fits() {
    let [.., font] = fonts();
    let font: &'static Font = std::boxed::Box::leak(std::boxed::Box::new(font));
    let (top_left, width) = (Point::new(3, 5), 100);
    let fills: Vec<_> = line(top_left, width, font, &"W".repeat(TEXT_BYTES), |coverage| {
        coverage
    })
    .map(|(area, _)| area)
    .collect();
    let drawn: u32 = fills.iter().map(|area| area.size.width).sum();

    assert_eq!(drawn, width);
    assert!(fills.len() < TEXT_BYTES);
    assert!(fills.iter().all(|area| area.top_left.y == top_left.y));
}

#[test]
fn a_line_yields_a_color_for_each_point_of_each_fill() {
    let [.., font] = fonts();
    let font: &'static Font = std::boxed::Box::leak(std::boxed::Box::new(font));

    for (area, colors) in line(Point::zero(), 100, font, "Wg 0", |coverage| coverage) {
        assert_eq!(colors.count(), area.points().count());
    }
}

#[test]
fn a_character_outside_latin_1_draws_nothing() {
    assert_eq!(codes("a€°"), codes("a\0°"));
    assert_eq!(codes("°")[0], 0xB0);
}
