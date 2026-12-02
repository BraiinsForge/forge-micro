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
        Temperature::from(RawTmp461 {
            high: 0x00,
            low: 0x00,
            extended: false,
        }),
        Temperature::from_millicelsius(0)
    );
}

#[test]
fn integer_degree() {
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x32,
            low: 0x00,
            extended: false,
        }),
        Temperature::from_millicelsius(50_000)
    );
}

#[test]
fn half_degree() {
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x32,
            low: 0x80,
            extended: false,
        }),
        Temperature::from_millicelsius(50_500)
    );
}

#[test]
fn one_sixteenth_degree() {
    // The fractional step truncates rather than rounds.
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x32,
            low: 0x10,
            extended: false,
        }),
        Temperature::from_millicelsius(50_062)
    );
}

#[test]
fn max_standard() {
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x7F,
            low: 0xF0,
            extended: false,
        }),
        Temperature::from_millicelsius(127_937)
    );
}

#[test]
fn typical_die_temp() {
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x55,
            low: 0x00,
            extended: false,
        }),
        Temperature::from_millicelsius(85_000)
    );
}

#[test]
fn standard_range_is_twos_complement() {
    // In standard range 0xC0 is −64 °C in two's complement, not +192 °C:
    // the open remote-diode reading, which is out of range.
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0xC0,
            low: 0x00,
            extended: false,
        }),
        Temperature::from_millicelsius(-64_000)
    );
}

#[test]
fn extended_range_applies_offset() {
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0xC0,
            low: 0x00,
            extended: true,
        }),
        Temperature::from_millicelsius(128_000)
    );
    // 0x40 is the extended-range zero point.
    assert_eq!(
        Temperature::from(RawTmp461 {
            high: 0x40,
            low: 0x00,
            extended: true,
        }),
        Temperature::from_millicelsius(0)
    );
}

// ---------------------------------------------------------------------------
// Register reads and fault classification
// ---------------------------------------------------------------------------

extern crate std;

use embedded_hal_async::i2c::ErrorKind;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use std::vec;
use std::vec::Vec;

use crate::{ReadingError, SensorFault};
use ubos_thermal::Reading;

const ADDRESS: u8 = 0x4c;

const SENSOR: Tmp461 = Tmp461 {
    address: ADDRESS,
    local: TempSource::Ambient,
    remote: TempSource::ControlBoard,
};

/// One register read that answers `value`.
fn reads(register: u8, value: u8) -> Transaction {
    Transaction::write_read(ADDRESS, vec![register], vec![value])
}

/// The reads of the remote channel after a clear status: the range, then
/// the high byte before the low one.
fn remote(config: u8, high: u8, low: u8) -> Vec<Transaction> {
    vec![
        reads(REG_STATUS, 0),
        reads(REG_CONFIG, config),
        reads(REG_REMOTE_HIGH, high),
        reads(REG_REMOTE_LOW, low),
    ]
}

/// The reads of the local channel: the range, then high before low.
fn local(config: u8, high: u8, low: u8) -> Vec<Transaction> {
    vec![
        reads(REG_CONFIG, config),
        reads(REG_LOCAL_HIGH, high),
        reads(REG_LOCAL_LOW, low),
    ]
}

/// Reads the remote channel over a bus that expects `transactions`, and
/// checks that the driver made every one of them.
fn read_remote(transactions: &[Transaction]) -> Result<Temperature, Error<ErrorKind>> {
    let mut bus = Mock::new(transactions);
    let result = embassy_futures::block_on(SENSOR.read_remote_temperature(&mut bus));
    bus.done();
    result
}

fn read_local(transactions: &[Transaction]) -> Result<Temperature, Error<ErrorKind>> {
    let mut bus = Mock::new(transactions);
    let result = embassy_futures::block_on(SENSOR.read_local_temperature(&mut bus));
    bus.done();
    result
}

#[test]
fn remote_reads_a_die_temperature_in_either_range() {
    assert_eq!(
        read_remote(&remote(0, 0x55, 0x80)),
        Ok(Temperature::from_millicelsius(85_500))
    );
    assert_eq!(
        read_remote(&remote(CONFIG_EXTENDED_RANGE, 0x95, 0x00)),
        Ok(Temperature::from_millicelsius(85_000))
    );
}

// An open diode, the state of an unpowered ASIC, ends the read at the
// status register.
#[test]
fn remote_reports_an_open_diode_without_reading_further() {
    assert_eq!(
        read_remote(&[reads(REG_STATUS, STATUS_OPEN)]),
        Err(Error::OpenCircuit)
    );
}

#[test]
fn remote_reports_a_shorted_diode() {
    assert_eq!(
        read_remote(&remote(0, 0xC0, 0x00)),
        Err(Error::ShortCircuit)
    );
}

// The full-scale rail is a floating diode, not a die temperature, and
// where it lies depends on the range.
#[test]
fn remote_reports_the_saturation_rail_of_the_active_range() {
    assert_eq!(read_remote(&remote(0, 0x7F, 0xF0)), Err(Error::Saturated));
    assert_eq!(
        read_remote(&remote(CONFIG_EXTENDED_RANGE, 0xFF, 0xF0)),
        Err(Error::Saturated)
    );
}

#[test]
fn remote_refuses_a_reading_outside_the_operating_range() {
    // 234 - 64 = 170 °C in extended range, above the 160 °C limit.
    assert_eq!(
        read_remote(&remote(CONFIG_EXTENDED_RANGE, 0xEA, 0x00)),
        Err(Error::OutOfRange(Temperature::from_millicelsius(170_000)))
    );
    // 0xFF is -1 °C in standard range, below zero.
    assert_eq!(
        read_remote(&remote(0, 0xFF, 0x00)),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-1_000)))
    );
}

#[test]
fn remote_reports_a_bus_error() {
    let failing =
        Transaction::write_read(ADDRESS, vec![REG_STATUS], vec![0]).with_error(ErrorKind::Other);
    assert_eq!(read_remote(&[failing]), Err(Error::I2c(ErrorKind::Other)));
}

#[test]
fn local_reads_the_package_temperature() {
    assert_eq!(
        read_local(&local(0, 0x28, 0x40)),
        Ok(Temperature::from_millicelsius(40_250))
    );
}

// The local channel never reads a rail on a working sensor, so a rail
// marks the package defective.
#[test]
fn local_reports_the_rails_of_a_defective_package() {
    assert_eq!(read_local(&local(0, 0xC0, 0x00)), Err(Error::ShortCircuit));
    assert_eq!(read_local(&local(0, 0x7F, 0xF0)), Err(Error::Saturated));
    assert_eq!(
        read_local(&local(CONFIG_EXTENDED_RANGE, 0xFF, 0xF0)),
        Err(Error::Saturated)
    );
}

#[test]
fn local_refuses_a_reading_below_zero() {
    assert_eq!(
        read_local(&local(0, 0xF6, 0x00)),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-10_000)))
    );
}

/// Reads both channels over a bus that expects `transactions`, and
/// checks that the driver made every one of them.
fn read_all(transactions: &[Transaction]) -> Readings<ErrorKind> {
    let mut bus = Mock::new(transactions);
    let readings = embassy_futures::block_on(SENSOR.read_temperatures(&mut bus));
    bus.done();
    readings
}

// The local channel comes first and each reading carries the source
// its channel was declared with.
#[test]
fn both_channels_are_read_and_tagged_with_their_source() {
    let mut transactions = local(0, 0x28, 0x40);
    transactions.extend(remote(0, 0x55, 0x80));
    assert_eq!(
        read_all(&transactions).as_slice(),
        [
            Ok(Reading {
                source: TempSource::Ambient,
                value: Temperature::from_millicelsius(40_250),
            }),
            Ok(Reading {
                source: TempSource::ControlBoard,
                value: Temperature::from_millicelsius(85_500),
            }),
        ]
    );
}

// A fault of the diode is reported under the diode's source and leaves
// the package reading in place, and the reverse holds too.
#[test]
fn a_faulted_channel_is_reported_beside_the_reading_of_the_other() {
    let mut transactions = local(0, 0x28, 0x40);
    transactions.push(reads(REG_STATUS, STATUS_OPEN));
    assert_eq!(
        read_all(&transactions).as_slice(),
        [
            Ok(Reading {
                source: TempSource::Ambient,
                value: Temperature::from_millicelsius(40_250),
            }),
            Err(ReadingError {
                source: TempSource::ControlBoard,
                fault: SensorFault::OpenCircuit,
            }),
        ]
    );

    let mut transactions = local(0, 0x7F, 0xF0);
    transactions.extend(remote(0, 0x55, 0x80));
    assert_eq!(
        read_all(&transactions).as_slice(),
        [
            Err(ReadingError {
                source: TempSource::Ambient,
                fault: SensorFault::Saturated,
            }),
            Ok(Reading {
                source: TempSource::ControlBoard,
                value: Temperature::from_millicelsius(85_500),
            }),
        ]
    );
}
