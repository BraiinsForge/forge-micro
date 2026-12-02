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

#[test]
fn zero() {
    assert_eq!(
        Temperature::from(RawTmp102([0x00, 0x00])),
        Temperature::from_millicelsius(0)
    );
}

#[test]
fn positive_integer_degree() {
    assert_eq!(
        Temperature::from(RawTmp102([0x19, 0x00])),
        Temperature::from_millicelsius(25_000)
    );
}

#[test]
fn positive_fractional_degree() {
    // The division truncates rather than rounds.
    assert_eq!(
        Temperature::from(RawTmp102([0x19, 0x10])),
        Temperature::from_millicelsius(25_062)
    );
}

#[test]
fn max_positive() {
    assert_eq!(
        Temperature::from(RawTmp102([0x7F, 0xF0])),
        Temperature::from_millicelsius(127_937)
    );
}

#[test]
fn negative_integer_degree() {
    assert_eq!(
        Temperature::from(RawTmp102([0xE7, 0x00])),
        Temperature::from_millicelsius(-25_000)
    );
}

#[test]
fn negative_half_degree() {
    assert_eq!(
        Temperature::from(RawTmp102([0xFF, 0x80])),
        Temperature::from_millicelsius(-500)
    );
}

// ---------------------------------------------------------------------------
// Register reads and fault classification
// ---------------------------------------------------------------------------

extern crate std;

use embedded_hal_async::i2c::ErrorKind;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use std::vec;

use crate::{ReadingError, SensorFault};
use ubos_thermal::Reading;

const ADDRESS: u8 = 0x4a;

const SENSOR: Tmp102 = Tmp102 {
    address: ADDRESS,
    local: TempSource::Psu,
};

/// The read of the temperature register that answers `word`.
fn reads(word: [u8; 2]) -> Transaction {
    Transaction::write_read(ADDRESS, vec![REG_TEMPERATURE], word.to_vec())
}

/// Reads the temperature over a bus that expects `transaction`, and
/// checks that the driver made it.
fn read(transaction: Transaction) -> Result<Temperature, Error<ErrorKind>> {
    let mut bus = Mock::new(&[transaction]);
    let result = embassy_futures::block_on(SENSOR.read_temperature(&mut bus));
    bus.done();
    result
}

fn read_all(transaction: Transaction) -> Readings<ErrorKind> {
    let mut bus = Mock::new(&[transaction]);
    let readings = embassy_futures::block_on(SENSOR.read_temperatures(&mut bus));
    bus.done();
    readings
}

#[test]
fn reads_the_temperature_register_of_its_address() {
    // 85.5 °C is 1368 steps, left-justified to 0x5580.
    assert_eq!(
        read(reads([0x55, 0x80])),
        Ok(Temperature::from_millicelsius(85_500))
    );
}

#[test]
fn accepts_the_lower_limit_of_the_operating_range() {
    // -55 °C is -880 steps, left-justified to 0xC900.
    assert_eq!(
        read(reads([0xC9, 0x00])),
        Ok(Temperature::from_millicelsius(-55_000))
    );
}

#[test]
fn refuses_a_reading_below_the_operating_range() {
    // One step below the -55 °C limit.
    assert_eq!(
        read(reads([0xC8, 0xF0])),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-55_062)))
    );
    // The negative full scale of the register.
    assert_eq!(
        read(reads([0x80, 0x00])),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-128_000)))
    );
}

#[test]
fn reports_a_bus_error() {
    assert_eq!(
        read(reads([0, 0]).with_error(ErrorKind::Other)),
        Err(Error::I2c(ErrorKind::Other))
    );
}

#[test]
fn the_reading_is_tagged_with_its_source() {
    assert_eq!(
        read_all(reads([0x55, 0x00])).as_slice(),
        [Ok(Reading {
            source: TempSource::Psu,
            value: Temperature::from_millicelsius(85_000),
        })]
    );
}

// A refused value reaches the caller as a fault under the sensor's
// source, so a broken sensor is never a missing entry.
#[test]
fn a_fault_is_reported_under_its_source() {
    assert_eq!(
        read_all(reads([0x80, 0x00])).as_slice(),
        [Err(ReadingError {
            source: TempSource::Psu,
            fault: SensorFault::OutOfRange(Temperature::from_millicelsius(-128_000)),
        })]
    );
    assert_eq!(
        read_all(reads([0, 0]).with_error(ErrorKind::Other)).as_slice(),
        [Err(ReadingError {
            source: TempSource::Psu,
            fault: SensorFault::I2c(ErrorKind::Other),
        })]
    );
}

#[test]
fn accepts_the_upper_limit_of_the_operating_range() {
    // 125 °C is 2000 steps, left-justified to 0x7D00.
    assert_eq!(
        read(reads([0x7D, 0x00])),
        Ok(Temperature::from_millicelsius(125_000))
    );
}

#[test]
fn keeps_a_reading_above_the_operating_range() {
    // One step above the 125 °C the part measures.
    assert_eq!(
        read(reads([0x7D, 0x10])),
        Ok(Temperature::from_millicelsius(125_062))
    );
    // The positive full scale of the register.
    assert_eq!(
        read(reads([0x7F, 0xF0])),
        Ok(Temperature::from_millicelsius(127_937))
    );
}

// A bus that no part drives reads every bit as one, which would decode
// to a cold reading, so the word is a fault under the sensor's source.
#[test]
fn refuses_the_word_of_an_undriven_bus() {
    assert_eq!(read(reads(UNDRIVEN_WORD)), Err(Error::Undriven));
    assert_eq!(
        read_all(reads(UNDRIVEN_WORD)).as_slice(),
        [Err(ReadingError {
            source: TempSource::Psu,
            fault: SensorFault::Undriven,
        })]
    );
}

// The coldest step below zero the part sends is a reading, so a board in
// a cold room is still measured.
#[test]
fn accepts_one_step_below_zero() {
    assert_eq!(
        read(reads([0xFF, 0xF0])),
        Ok(Temperature::from_millicelsius(-62))
    );
}
