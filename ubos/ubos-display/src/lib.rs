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

//! The displays that a board carries: their drivers and the one task that
//! draws on them.
//!
//! | Module | Holds |
//! |--------|-------|
//! | [`lcd`] | [`lcd::Lcd`], the driver of the LCD of a front panel |
//! | [`sh1106`] | [`sh1106::Sh1106`], the driver of the SH1106 OLED |
//! | [`screen`] | [`screen::Screen`] and the [`screen::Snapshot`] that it draws from |
//! | [`task`] | [`display_task!`], its loop and the [`task::Sources`] that it reads |
//!
//! A driver moves pixels to its controller. [`task::run`] reads the
//! handles of the services into one snapshot, gives it to the screen of
//! the board and sends the fills that the screen yields to the driver,
//! through [`task::Panel`]. What a panel shows lives in `ubos-screen`,
//! which implements [`screen::Screen`] once for each panel and reaches no
//! handle, no clock and no bus.
//!
//! A front panel names its LCD controller with
//! [`ubos_machine::LcdController`], and [`lcd::Lcd::new`] maps that name
//! to what the driver sends. The rustdoc of `ubos-machine` says why the
//! name lives there.
#![no_std]

pub mod lcd;
pub mod screen;
pub mod sh1106;
pub mod task;
