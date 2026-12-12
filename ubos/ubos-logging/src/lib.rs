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

//! Logging macro facade that swaps between `defmt` and `log` at compile time.
//!
//! Consumer crates call `ubos_logging::{info, warn, error, debug, trace}`
//! unconditionally, rather than `defmt::*!` or `log::*!` directly, and the
//! `defmt` feature decides which backend they expand to. The firmware
//! builds turn it on; the host binary leaves it off. The same source
//! compiles for both targets, and the host build installs `env_logger` as
//! the `log` backend.
//!
//! A type that derives `defmt::Format` must gate the derive itself, and a
//! call site using a defmt-specific specifier such as `{=[u8]:a}` must be
//! rewritten to a form `core::fmt` understands.

#![no_std]

#[cfg(feature = "defmt")]
pub use defmt as __backend;

#[cfg(not(feature = "defmt"))]
pub use log as __backend;

mod format;
mod macros;

pub use format::Debug2Format;
