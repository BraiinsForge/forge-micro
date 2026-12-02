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

//! The tuner trait and the types it takes and returns.
//!
//! A tuner returns a [`Plan`] from the readings the loop passes it. The
//! loop owns the hardware, writes the plan and calls [`Tuner::step`]
//! again after the plan's delay. Readings a board reports beyond the
//! common ones are the tuner's [`Tuner::PlatformReadings`].

#![no_std]

mod plan;
mod readings;
mod tuner;

pub use plan::Plan;
pub use readings::{ChainReadings, Readings};
pub use tuner::Tuner;
