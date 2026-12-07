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

use super::*;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

const ADDRESS: SevenBitAddress = 0x49;

fn read_word(word: [u8; 2]) -> Result<Temperature, Error<embedded_hal_async::i2c::ErrorKind>> {
    use crate::clock::BlockOnMock as _;
    let mut bus = Mock::new(&[Transaction::write_read(
        ADDRESS,
        vec![REG_TEMPERATURE],
        word.to_vec(),
    )]);
    let temperature = read(&mut bus, ADDRESS).block_on_mock();
    bus.done();
    temperature
}

#[test]
fn a_word_decodes_to_its_temperature() {
    // 0x190 steps of 62.5 millidegrees are 25 degrees.
    assert_eq!(
        read_word([0x19, 0x00]).ok(),
        Some(Temperature::from_millicelsius(25_000))
    );
    // The sign bit set: -25 degrees.
    assert_eq!(
        read_word([0xE7, 0x00]).ok(),
        Some(Temperature::from_millicelsius(-25_000))
    );
}

#[test]
fn a_word_that_no_part_drove_is_refused() {
    assert!(matches!(read_word([0xFF, 0xFF]), Err(Error::OutOfRange)));
}

#[test]
fn a_value_outside_the_range_of_the_part_is_refused() {
    // 0x7FF steps are 127.9 degrees, inside; 0x800 is -128, outside.
    assert!(read_word([0x7F, 0xF0]).is_ok());
    assert!(matches!(read_word([0x80, 0x00]), Err(Error::OutOfRange)));
}
