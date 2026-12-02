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

//! The identity read of a hashboard EEPROM: the serial a valid image
//! yields, and the two failures that yield none.

use embassy_futures::block_on;
use rusty_fork::rusty_fork_test;
use ubos_core::index::HashboardIndex;
use ubos_events::{EventRecord, const_fnv1a, test_util};

use crate::HashboardEeprom;
use crate::format::EEPROM_LEN;
use crate::format::tests::{dump_with_garbled_serial, valid_dump};

/// The chain of the hashboard, which is not the first, so an event that
/// names the first chain fails the test.
const CHAIN: HashboardIndex = HashboardIndex(2);

/// An EEPROM that answers every read with one image, or with an error.
struct Image(Option<[u8; EEPROM_LEN]>);

impl HashboardEeprom for Image {
    type Error = &'static str;

    async fn read(&mut self, buf: &mut [u8]) -> Result<(), Self::Error> {
        let image = self.0.ok_or("no device answers")?;
        buf.copy_from_slice(&image[..buf.len()]);
        Ok(())
    }
}

#[test]
fn valid_image_yields_its_serial() {
    let serial = block_on(Image(Some(valid_dump())).log_identity(CHAIN));
    assert_eq!(serial.as_deref(), Some("SN0000001"));
}

const UNREADABLE: u32 = const_fnv1a("hashboard_eeprom_unreadable");
const INVALID: u32 = const_fnv1a("hashboard_eeprom_invalid");

/// The code and the chain of each event in the ring, oldest first.
fn recorded() -> Vec<(u32, u8)> {
    let mut records = [EventRecord::EMPTY; 2];
    let count = ubos_events::snapshot_after(&mut records, 0);
    records[..count]
        .iter()
        .map(|record| (record.code, record.args[0]))
        .collect()
}

// Each test installs the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn valid_image_records_no_event() {
        test_util::install();
        let _ = block_on(Image(Some(valid_dump())).log_identity(CHAIN));
        assert_eq!(recorded(), []);
    }

    #[test]
    fn failed_read_yields_no_serial_and_records_its_chain() {
        test_util::install();
        assert_eq!(block_on(Image(None).log_identity(CHAIN)), None);
        assert_eq!(recorded(), [(UNREADABLE, CHAIN.0)]);
    }

    #[test]
    fn garbled_serial_yields_the_fallback_and_records_its_chain() {
        test_util::install();
        let serial = block_on(Image(Some(dump_with_garbled_serial())).log_identity(CHAIN));
        assert_eq!(serial.as_deref(), Some("INVALID"));
        assert_eq!(recorded(), [(INVALID, CHAIN.0)]);
    }

    #[test]
    fn erased_image_yields_no_serial_and_records_its_chain() {
        test_util::install();
        let erased = [0xFF; EEPROM_LEN];
        assert_eq!(block_on(Image(Some(erased)).log_identity(CHAIN)), None);
        assert_eq!(recorded(), [(INVALID, CHAIN.0)]);
    }
}
