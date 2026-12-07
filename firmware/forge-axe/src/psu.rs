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

//! Forge Axe PSU integration over the shared I2C1 bus. The driver takes
//! the bus device, the `PWR_EN` pin, already driven low, and the `VR_RDY`
//! power-good input.

use embassy_rp::gpio::{Input, Output};
use ubos_rp::i2c::Device;

ubos_psu::psu!(
    ubos_psu::ForgeAxePsu,
    (Device, Output<'static>, Input<'static>)
);
