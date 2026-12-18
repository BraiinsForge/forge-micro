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

//! Unit tests for [`super::Logo`].

use std::vec::Vec;

use crate::color::over_background;

use super::*;

/// A logo of two pixels in a row: full coverage, then about half.
static TWO_PIXELS: Logo = Logo::new(&[2, 0, 1, 0, 0xF8]);

#[test]
fn the_logo_stands_in_the_middle_of_the_background() {
    let screen: Vec<_> = TWO_PIXELS.colors().collect();
    let (width, height) = (2, 1);
    let left = ((SIZE.height - height) / 2 * SIZE.width + (SIZE.width - width) / 2) as usize;

    assert_eq!(screen.len(), (SIZE.width * SIZE.height) as usize);
    assert_eq!(screen[left], COLOR);
    assert_eq!(screen[left + 1], over_background([255, 255, 255, 0x88]));
    let background = screen
        .iter()
        .filter(|color| **color == BACKGROUND_COLOR)
        .count();
    assert_eq!(background, screen.len() - 2);
}

#[test]
fn the_logo_of_the_brand_covers_the_screen_and_has_ink() {
    let screen: Vec<_> = BRAND.colors().collect();

    assert_eq!(screen.len(), (SIZE.width * SIZE.height) as usize);
    assert!(screen.iter().any(|color| *color != BACKGROUND_COLOR));
}
