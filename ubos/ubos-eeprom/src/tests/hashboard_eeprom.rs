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

use crate::HashboardEeprom;
use crate::format::EEPROM_LEN;
use crate::format::tests::valid_dump;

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
    let serial = block_on(Image(Some(valid_dump())).log_identity());
    assert_eq!(serial.as_deref(), Some("SN0000001"));
}

#[test]
fn failed_read_yields_no_serial() {
    assert_eq!(block_on(Image(None).log_identity()), None);
}

#[test]
fn erased_image_yields_no_serial() {
    let erased = [0xFF; EEPROM_LEN];
    assert_eq!(block_on(Image(Some(erased)).log_identity()), None);
}
