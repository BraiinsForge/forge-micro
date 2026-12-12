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

//! Hashnode PSU integration over the shared I2C1 bus. `BoardPsu` is
//! built over an `I2cDevice` of that bus and owns the `SIC_EN` pin,
//! which `main` hands over already driven low. How the bus is
//! shared is "I2C bus sharing" in the [crate docs](crate).
//!
//! The `SIC_EN` pin gates the `SIC45x` rail, and no `PMBus` register
//! does, so the board has no PSU heartbeat task. Only `psu_task` drives
//! the pin, on the commands that `miner_task` sends through the PSU
//! handle: high during bring-up, and low when mining stops.

use embassy_rp::gpio::Output;
use ubos_rp::i2c::Device;

ubos_psu::psu!(ubos_psu::BfmPsu, (Device, Output<'static>));
