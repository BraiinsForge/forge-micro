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

//! What the displays show. Their drivers and the task that draws live in
//! `ubos-display`.
//!
//! | Module | Holds |
//! |--------|-------|
//! | [`oled`] | [`oled::Oled`], the boot logo and the status lines of the SH1106 OLED |
//! | [`dashboard`] | [`dashboard::Dashboard`], the boot logo and the grid of the front panel |
//! | [`color`] | the background of the front panel |
//!
//! A screen implements [`ubos_display::screen::Screen`]: it draws from a
//! [`ubos_display::screen::Snapshot`], a plain struct of the values that
//! it shows, and yields fills. It reads no handle, no clock and no bus, so
//! a host test states a snapshot and reads the frame. A board names the
//! screen of its panel in `ubos_display::display_task!` and links no
//! other.
//!
//! `build.rs` renders what the firmware cannot: the logo of the brand that
//! the board ships, for both screens, from the one file that
//! `brand/README.md` describes, and the glyphs of the text from the font
//! files in `fonts/`.
#![no_std]

#[cfg(test)]
extern crate std;

pub mod color;
pub mod dashboard;
mod font;
mod logo;
pub mod oled;
