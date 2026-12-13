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

//! The bus-agnostic read trait every EEPROM driver implements.

use ubos_core::index::HashboardIndex;
use ubos_logging::{Debug2Format, info, warn};

use crate::format;

#[cfg(test)]
#[path = "tests/hashboard_eeprom.rs"]
mod tests;

/// Raw byte-level access to a hashboard EEPROM. One implementation per
/// bus/chip; [`format::HashboardEepromData::parse`] consumes the bytes
/// this produces without needing to know how they were fetched.
pub trait HashboardEeprom {
    /// The failure of the bus that the bytes come over.
    type Error;

    /// Read `buf.len()` bytes starting at address 0 into `buf`.
    async fn read(&mut self, buf: &mut [u8]) -> Result<(), Self::Error>;

    /// Read the whole EEPROM of the hashboard on `chain` once, log the
    /// identity it carries, and return the parsed serial number. A board
    /// calls it before it powers anything, so the identity is in the log
    /// even if bring-up later fails.
    ///
    /// A read or parse failure warns and records an event that names
    /// `chain`, and nothing more: descriptors stay compile-time
    /// per the crate docs of `ubos_machine`, so the EEPROM is a traceability and
    /// sanity-check source, not a config source. See `docs/EEPROM.md`.
    /// The numeric fields are logged too, because the CRC validates
    /// bytes, not semantics: a byte-order mistake would parse cleanly
    /// and only a human reading the values catches it.
    ///
    /// Returns `None` when the read or the parse fails, since there is
    /// then no serial to report. Returns `Some` on a successful parse
    /// even when the serial falls back to `"INVALID"`: that string still
    /// tells a caller a board is present with corrupt EEPROM content,
    /// which is distinct from no board answering at all. That serial
    /// records the event of invalid data too.
    async fn log_identity(&mut self, chain: HashboardIndex) -> Option<heapless::String<40>>
    where
        Self::Error: core::fmt::Debug,
    {
        let mut raw = [0u8; format::EEPROM_LEN];
        if let Err(e) = self.read(&mut raw).await {
            warn!("hashboard EEPROM read failed: {:?}", Debug2Format(&e));
            crate::events::hashboard_eeprom_unreadable(chain.0);
            return None;
        }

        match format::HashboardEepromData::parse(&raw) {
            Ok(data) => {
                info!(
                    "hashboard EEPROM: product={} serial={} asic={} batch={}",
                    data.board_info.product_name,
                    data.board_info.serial_number,
                    data.board_info.asic_type,
                    data.board_info.product_batch,
                );
                info!(
                    "hashboard EEPROM: voltage={}V freq={}MHz hashrate={}GH power={}W temp={}C fw={}",
                    data.board_info.voltage,
                    data.board_info.frequency,
                    data.board_info.hashrate_gh,
                    data.board_info.power,
                    data.board_info.temperature,
                    data.firmware_info.version,
                );
                if data.board_info.serial_number == format::INVALID_TEXT {
                    crate::events::hashboard_eeprom_invalid(chain.0);
                }
                let mut serial = heapless::String::<40>::new();
                // `serial_number` comes from a 16-byte wire field, well
                // within this 40-byte capacity, so push_str cannot fail.
                let _ = serial.push_str(data.board_info.serial_number);
                Some(serial)
            }
            Err(e) => {
                warn!("hashboard EEPROM parse failed: {:?}", Debug2Format(&e));
                crate::events::hashboard_eeprom_invalid(chain.0);
                None
            }
        }
    }
}
