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

//! Trait for runtime adjustment of a serial line's baud rate.
//!
//! `embedded-io-async` covers the byte-stream half of a serial port; this
//! crate adds the orthogonal capability of changing the line rate. It is
//! its own crate so a `no_std` consumer and a Linux-side implementation
//! can share the trait without either pulling the other in transitively.

#![no_std]

mod baud_rate;

pub use baud_rate::BaudRate;
