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

// A table of example words across the register's range, so the decode
// is checked at both signs and at every fraction step. Each row is the
// temperature in millicelsius, truncated toward zero as the decode's
// integer math is, beside the register's high and low byte.
#[test]
fn decodes_the_temperature_data_format() {
    let examples = [
        (-64_000, [0xE0, 0x00]),
        (-50_000, [0xE7, 0x00]),
        (-25_000, [0xF3, 0x80]),
        (-125, [0xFF, 0xF0]),
        (-62, [0xFF, 0xF8]),
        (0, [0x00, 0x00]),
        (62, [0x00, 0x08]),
        (125, [0x00, 0x10]),
        (187, [0x00, 0x18]),
        (250, [0x00, 0x20]),
        (312, [0x00, 0x28]),
        (375, [0x00, 0x30]),
        (437, [0x00, 0x38]),
        (500, [0x00, 0x40]),
        (562, [0x00, 0x48]),
        (625, [0x00, 0x50]),
        (687, [0x00, 0x58]),
        (750, [0x00, 0x60]),
        (812, [0x00, 0x68]),
        (875, [0x00, 0x70]),
        (937, [0x00, 0x78]),
        (1000, [0x00, 0x80]),
        (5000, [0x02, 0x80]),
        (10_000, [0x05, 0x00]),
        (25_000, [0x0C, 0x80]),
        (50_000, [0x19, 0x00]),
        (75_000, [0x25, 0x80]),
        (100_000, [0x32, 0x00]),
        (125_000, [0x3E, 0x80]),
        (127_000, [0x3F, 0x80]),
        (150_000, [0x4B, 0x00]),
        (175_000, [0x57, 0x80]),
        (191_000, [0x5F, 0x80]),
    ];
    for (millicelsius, register) in examples {
        assert_eq!(
            Temperature::from(RawTmp464(register)),
            Temperature::from_millicelsius(millicelsius),
            "{register:02X?}"
        );
    }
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

const ADDRESS: u8 = 0x48;

/// A sensor with its second and fourth diodes unwired, so the tests see
/// which channels a read visits.
const SENSOR: Tmp464 = Tmp464 {
    address: ADDRESS,
    local: TempSource::ControlBoard,
    remote: [Some(TempSource::Ambient), None, Some(TempSource::Psu), None],
};

/// Every open-status bit of the status register's high byte.
const ALL_OPEN: u8 = 0x0F;

/// One register read that answers `word`.
fn reads(register: u8, word: [u8; 2]) -> Transaction {
    Transaction::write_read(ADDRESS, vec![register], word.to_vec())
}

/// One register read that fails on the bus.
fn fails(register: u8) -> Transaction {
    reads(register, [0, 0]).with_error(ErrorKind::Other)
}

/// The reads of one remote channel: the open status, whose high byte is
/// `open`, then the channel's result register.
fn remote(channel: RemoteChannel, open: u8, word: [u8; 2]) -> Vec<Transaction> {
    vec![
        reads(REG_REMOTE_OPEN_STATUS, [open, 0x00]),
        reads(channel.register(), word),
    ]
}

/// Reads one remote channel over a bus that expects `transactions`, and
/// checks that the driver made every one of them.
fn read_remote(
    channel: RemoteChannel,
    transactions: &[Transaction],
) -> Result<Temperature, Error<ErrorKind>> {
    let mut bus = Mock::new(transactions);
    let result = embassy_futures::block_on(SENSOR.read_remote_temperature(&mut bus, channel));
    bus.done();
    result
}

fn read_local(transactions: &[Transaction]) -> Result<Temperature, Error<ErrorKind>> {
    let mut bus = Mock::new(transactions);
    let result = embassy_futures::block_on(SENSOR.read_local_temperature(&mut bus));
    bus.done();
    result
}

// Each channel answers from the result register that follows the local
// one, so one chip's die temperature is never taken for another's.
#[test]
fn remote_reads_each_channel_from_its_own_register() {
    let channels = [
        (RemoteChannel::One, 0x01, [0x2A, 0xC0], 85_500),
        (RemoteChannel::Two, 0x02, [0x32, 0x00], 100_000),
        (RemoteChannel::Three, 0x03, [0x19, 0x00], 50_000),
        (RemoteChannel::Four, 0x04, [0x3E, 0x88], 125_062),
    ];
    for (channel, register, word, millicelsius) in channels {
        let transactions = [
            reads(REG_REMOTE_OPEN_STATUS, [0x00, 0x00]),
            reads(register, word),
        ];
        assert_eq!(
            read_remote(channel, &transactions),
            Ok(Temperature::from_millicelsius(millicelsius)),
            "{channel:?}"
        );
    }
}

// An open diode, the state of an unpowered ASIC, ends the read at the
// status register, so the stale result register is never taken for a
// die temperature.
#[test]
fn remote_reports_an_open_diode_without_reading_further() {
    let channels = [
        (RemoteChannel::One, 0x01),
        (RemoteChannel::Two, 0x02),
        (RemoteChannel::Three, 0x04),
        (RemoteChannel::Four, 0x08),
    ];
    for (channel, open) in channels {
        assert_eq!(
            read_remote(channel, &[reads(REG_REMOTE_OPEN_STATUS, [open, 0x00])]),
            Err(Error::OpenCircuit),
            "{channel:?}"
        );
    }
}

// A channel is judged by its own status bit alone, so the open diodes
// of its neighbours and the low status byte do not cost its reading.
#[test]
fn remote_reads_a_channel_whose_neighbours_are_open() {
    let channels = [
        (RemoteChannel::One, 0x01),
        (RemoteChannel::Two, 0x02),
        (RemoteChannel::Three, 0x04),
        (RemoteChannel::Four, 0x08),
    ];
    for (channel, open) in channels {
        let transactions = [
            reads(REG_REMOTE_OPEN_STATUS, [ALL_OPEN & !open, 0xFF]),
            reads(channel.register(), [0x2A, 0xC0]),
        ];
        assert_eq!(
            read_remote(channel, &transactions),
            Ok(Temperature::from_millicelsius(85_500)),
            "{channel:?}"
        );
    }
}

#[test]
fn remote_reports_a_shorted_diode() {
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &remote(RemoteChannel::One, 0, [0x80, 0x00])
        ),
        Err(Error::ShortCircuit)
    );
}

#[test]
fn remote_refuses_a_reading_outside_the_operating_range() {
    // One step above the 160 °C limit.
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &remote(RemoteChannel::One, 0, [0x50, 0x08])
        ),
        Err(Error::OutOfRange(Temperature::from_millicelsius(160_062)))
    );
    // One step below zero.
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &remote(RemoteChannel::One, 0, [0xFF, 0xF8])
        ),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-62)))
    );
}

#[test]
fn remote_accepts_the_limits_of_the_operating_range() {
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &remote(RemoteChannel::One, 0, [0x50, 0x00])
        ),
        Ok(Temperature::from_millicelsius(160_000))
    );
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &remote(RemoteChannel::One, 0, [0x00, 0x00])
        ),
        Ok(Temperature::from_millicelsius(0))
    );
}

// A failed status read ends the read, and so does a failed result read.
#[test]
fn remote_reports_a_bus_error_on_either_register() {
    assert_eq!(
        read_remote(RemoteChannel::One, &[fails(REG_REMOTE_OPEN_STATUS)]),
        Err(Error::I2c(ErrorKind::Other))
    );
    assert_eq!(
        read_remote(
            RemoteChannel::One,
            &[reads(REG_REMOTE_OPEN_STATUS, [0x00, 0x00]), fails(0x01)]
        ),
        Err(Error::I2c(ErrorKind::Other))
    );
}

#[test]
fn local_reads_the_package_temperature() {
    assert_eq!(
        read_local(&[reads(REG_LOCAL, [0x14, 0x20])]),
        Ok(Temperature::from_millicelsius(40_250))
    );
}

// The local channel never reads the short rail on a working sensor, so
// the rail marks the package defective.
#[test]
fn local_reports_the_rail_of_a_defective_package() {
    assert_eq!(
        read_local(&[reads(REG_LOCAL, [0x80, 0x00])]),
        Err(Error::ShortCircuit)
    );
}

#[test]
fn local_refuses_a_reading_outside_the_operating_range() {
    assert_eq!(
        read_local(&[reads(REG_LOCAL, [0x50, 0x08])]),
        Err(Error::OutOfRange(Temperature::from_millicelsius(160_062)))
    );
    assert_eq!(
        read_local(&[reads(REG_LOCAL, [0xFB, 0x00])]),
        Err(Error::OutOfRange(Temperature::from_millicelsius(-10_000)))
    );
}

#[test]
fn local_reports_a_bus_error() {
    assert_eq!(
        read_local(&[fails(REG_LOCAL)]),
        Err(Error::I2c(ErrorKind::Other))
    );
}

/// Reads every channel of the sensor over a bus that expects
/// `transactions`, and checks that the driver made every one of them.
fn read_all(transactions: &[Transaction]) -> Readings<ErrorKind> {
    let mut bus = Mock::new(transactions);
    let readings = embassy_futures::block_on(SENSOR.read_temperatures(&mut bus));
    bus.done();
    readings
}

// The bus sees the local channel and then the wired diodes only, and
// each reading carries the source its channel was declared with.
#[test]
fn every_wired_channel_is_read_and_tagged_with_its_source() {
    let mut transactions = vec![reads(REG_LOCAL, [0x14, 0x20])];
    transactions.extend(remote(RemoteChannel::One, 0, [0x2A, 0xC0]));
    transactions.extend(remote(RemoteChannel::Three, 0, [0x32, 0x00]));
    assert_eq!(
        read_all(&transactions).as_slice(),
        [
            Ok(Reading {
                source: TempSource::ControlBoard,
                value: Temperature::from_millicelsius(40_250),
            }),
            Ok(Reading {
                source: TempSource::Ambient,
                value: Temperature::from_millicelsius(85_500),
            }),
            Ok(Reading {
                source: TempSource::Psu,
                value: Temperature::from_millicelsius(100_000),
            }),
        ]
    );
}

// Each channel's fault is reported under that channel's source and the
// channels after it are still read, so one bad diode hides no other.
#[test]
fn a_faulted_channel_is_reported_beside_the_readings_of_the_others() {
    let mut transactions = vec![fails(REG_LOCAL)];
    transactions.push(reads(REG_REMOTE_OPEN_STATUS, [0x01, 0x00]));
    transactions.extend(remote(RemoteChannel::Three, 0x01, [0x32, 0x00]));
    assert_eq!(
        read_all(&transactions).as_slice(),
        [
            Err(ReadingError {
                source: TempSource::ControlBoard,
                fault: SensorFault::I2c(ErrorKind::Other),
            }),
            Err(ReadingError {
                source: TempSource::Ambient,
                fault: SensorFault::OpenCircuit,
            }),
            Ok(Reading {
                source: TempSource::Psu,
                value: Temperature::from_millicelsius(100_000),
            }),
        ]
    );
}

// A shorted diode and an implausible value keep their own fault kind,
// so the caller can tell a broken channel from a hot one.
#[test]
fn a_shorted_and_an_implausible_diode_keep_their_fault_kind() {
    let mut transactions = vec![reads(REG_LOCAL, [0x14, 0x20])];
    transactions.extend(remote(RemoteChannel::One, 0, [0x80, 0x00]));
    transactions.extend(remote(RemoteChannel::Three, 0, [0x50, 0x08]));
    let readings = read_all(&transactions);
    assert_eq!(
        readings[1..],
        [
            Err(ReadingError {
                source: TempSource::Ambient,
                fault: SensorFault::ShortCircuit,
            }),
            Err(ReadingError {
                source: TempSource::Psu,
                fault: SensorFault::OutOfRange(Temperature::from_millicelsius(160_062)),
            }),
        ]
    );
}
