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

//! Subsystem-scoped constants, the hardware-watchdog feed loop, the
//! hold-to-trigger button monitor, the I2C bus clear, and the shape of
//! the seeds a board draws at boot. The "core" of the firmware
//! framework: the shared values and task shells the board-facing ubos-*
//! crates build on.
//!
//! The crate stays thin, because every crate depends on it. It holds
//! the units, the indices, the constants and the task shells that have
//! no owner among the subsystems. An estimator, a sampler, a counter
//! and a publisher belong to the subsystem that owns the source: the
//! hashrate estimator to `ubos-mining`, and the idle counter of a core
//! to its platform crate.
#![no_std]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

pub mod build_id;
pub mod button;
pub mod consts;
pub mod entropy;
pub mod i2c;
pub mod index;
pub mod reboot;
pub mod take_once;
pub mod units;
pub mod watchdog;
