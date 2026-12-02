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

//! Build-script support shared by the board crates.
//!
//! Cargo runs a build script with the crate's manifest directory as the
//! working directory, so a relative path here resolves against the board.
//! That is what lets the file copy live in a library at all:
//! `include_bytes!` resolves against this source file instead, so it
//! cannot move out of the board.

mod board;
mod build_id;

pub use board::{copy_memory_x, cortex_m_board};
pub use build_id::{build_id, open_board_build_id};
