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

//! Hashboard EEPROM support: a bus-agnostic read trait plus the
//! BOS-compatible wire format for the factory-programmed operational
//! data every hashboard carries.
//!
//! Every hashboard (`BMM101_HASHBOARD` on the miniminers, `BFMX4_HASHBOARD`
//! on the Hashnode) carries an EEPROM with factory-programmed operational
//! data: product name, serial number, batch, ASIC type/count, and the
//! default voltage/frequency/hashrate/power operating point. This crate
//! reads and parses this data once at boot, reusing BOS's existing read-only
//! wire format so hashboards already flashed by its factory tooling read
//! correctly here without a second format or flasher.
//! [`forge`] parses the record that every EEPROM of a Forge machine
//! holds, whatever board it sits on.
//!
//! [`HashboardEeprom`] names no bus type, so a chip on another transport
//! implements it without [`format`] ever learning which transport
//! supplied the bytes. Vendor-specific transports and memory-map parsers
//! live in a downstream crate layered on this trait.
//!
//! # Format and trait
//!
//! The items of this crate hold the wire format, the read trait and the
//! checks of the parse: [`format`] for the layout of the hashboard
//! EEPROM, [`HashboardEeprom`] for the trait and its boot-time read,
//! and [`i2c`] for the part on the I2C bus.

#![cfg_attr(not(test), no_std)]
#![allow(async_fn_in_trait)]

pub mod forge;
pub mod format;
mod hashboard_eeprom;
pub mod i2c;

ubos_events::events! {
    hashboard_eeprom_unreadable(chain: u8) warn = "Hashboard {}: the EEPROM does not answer",
    hashboard_eeprom_invalid(chain: u8)    warn = "Hashboard {}: the EEPROM holds no valid data",
}

pub use hashboard_eeprom::HashboardEeprom;
