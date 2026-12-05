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

//! Unit tests for the source identity, the fault kinds and the sensor
//! dispatch.

extern crate std;

use embedded_hal_async::i2c::ErrorKind;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use std::vec;

use super::*;
use ubos_core::index::{ChipAddress, HashboardIndex};

#[test]
fn a_hashboard_sensor_names_its_own_address_in_its_source() {
    let chain = HashboardIndex(1);
    let source = TempSource::Hashboard {
        chain,
        address: 0x48,
    };
    assert_eq!(Lm75a::hashboard(chain.0, 0x48).local(), source);
    assert_eq!(Tmp102::hashboard(chain.0, 0x48).local(), source);
    assert_eq!(
        SensorDescriptor::Lm75a(Lm75a::hashboard(chain.0, 0x48)).address(),
        0x48
    );
}

#[test]
fn sources_give_the_local_channel_first_and_leave_an_unwired_channel_empty() {
    let chain = HashboardIndex(1);
    let chip = ChipAddress::One(5);
    let local = TempSource::Hashboard {
        chain,
        address: 0x4A,
    };
    let diode = TempSource::Chip { chain, chip };
    assert_eq!(
        SensorDescriptor::Lm75a(Lm75a::hashboard(chain.0, 0x4A)).sources(),
        [Some(local), None, None, None, None]
    );
    assert_eq!(
        SensorDescriptor::Tmp102(Tmp102::hashboard(chain.0, 0x4A)).sources(),
        [Some(local), None, None, None, None]
    );
    assert_eq!(
        SensorDescriptor::Tmp461(Tmp461::hashboard(chain.0, 0x4A, chip)).sources(),
        [Some(local), Some(diode), None, None, None]
    );
    let sensor = Tmp464::hashboard(chain.0, 0x4A, [None, Some(chip), None, None]);
    assert_eq!(
        SensorDescriptor::Tmp464(sensor).sources(),
        [Some(local), None, Some(diode), None, None]
    );
}

#[test]
fn a_remote_diode_measures_a_chip_of_the_chain_of_its_sensor() {
    let chain = HashboardIndex(1);
    let chip = ChipAddress::One(5);
    let sensor = Tmp461::hashboard(chain.0, 0x4E, chip);
    assert_eq!(sensor.remote(), TempSource::Chip { chain, chip });
    let sensor = Tmp464::hashboard(chain.0, 0x4A, [Some(chip), None, None, None]);
    assert_eq!(
        sensor.remote(),
        [Some(TempSource::Chip { chain, chip }), None, None, None]
    );
}

#[test]
fn a_supply_sensor_measures_the_power_supply() {
    assert_eq!(Tmp102::psu(0x49).local(), TempSource::Psu);
}

/// The chain that the hashboard and chip sources of the dispatch tests
/// name.
const CHAIN: HashboardIndex = HashboardIndex(0);

const OUT_OF_RANGE: Temperature = Temperature::from_millicelsius(170_000);

// Every fault a driver can report arrives as the same kind of
// [`SensorFault`], so no driver's fault is taken for another kind or
// for a reading.
#[test]
fn every_driver_fault_keeps_its_kind() {
    let bus = SensorFault::I2c(ErrorKind::Other);
    let out_of_range = SensorFault::<ErrorKind>::OutOfRange(OUT_OF_RANGE);

    assert_eq!(SensorFault::from(lm75a::Error::I2c(ErrorKind::Other)), bus);
    assert_eq!(
        SensorFault::<ErrorKind>::from(lm75a::Error::OutOfRange(OUT_OF_RANGE)),
        out_of_range
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(lm75a::Error::Undriven),
        SensorFault::Undriven
    );

    assert_eq!(SensorFault::from(tmp102::Error::I2c(ErrorKind::Other)), bus);
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp102::Error::OutOfRange(OUT_OF_RANGE)),
        out_of_range
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp102::Error::Undriven),
        SensorFault::Undriven
    );

    assert_eq!(SensorFault::from(tmp461::Error::I2c(ErrorKind::Other)), bus);
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp461::Error::OutOfRange(OUT_OF_RANGE)),
        out_of_range
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp461::Error::OpenCircuit),
        SensorFault::OpenCircuit
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp461::Error::ShortCircuit),
        SensorFault::ShortCircuit
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp461::Error::Saturated),
        SensorFault::Saturated
    );

    assert_eq!(SensorFault::from(tmp464::Error::I2c(ErrorKind::Other)), bus);
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp464::Error::OutOfRange(OUT_OF_RANGE)),
        out_of_range
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp464::Error::OpenCircuit),
        SensorFault::OpenCircuit
    );
    assert_eq!(
        SensorFault::<ErrorKind>::from(tmp464::Error::ShortCircuit),
        SensorFault::ShortCircuit
    );
}

static LM75A: SensorDescriptor = SensorDescriptor::Lm75a(Lm75a {
    address: 0x48,
    local: TempSource::ControlBoard,
});
static TMP102: SensorDescriptor = SensorDescriptor::Tmp102(Tmp102 {
    address: 0x49,
    local: TempSource::Psu,
});
static TMP461: SensorDescriptor = SensorDescriptor::Tmp461(Tmp461 {
    address: 0x4c,
    local: TempSource::Ambient,
    remote: TempSource::chip(CHAIN, ChipAddress::All),
});
static TMP464: SensorDescriptor = SensorDescriptor::Tmp464(Tmp464 {
    address: 0x4d,
    local: TempSource::hashboard(CHAIN, 0x4d),
    remote: [
        None,
        Some(TempSource::chip(CHAIN, ChipAddress::One(1))),
        None,
        None,
    ],
});

/// Reads the sensor `descriptor` names over a bus that expects
/// `transactions`, and checks that its driver made every one of them.
fn read(
    descriptor: &'static SensorDescriptor,
    transactions: &[Transaction],
) -> Readings<ErrorKind> {
    let mut bus = Mock::new(transactions);
    let mut sensor = I2cSensor::new(descriptor, bus.clone());
    let readings = embassy_futures::block_on(sensor.read());
    bus.done();
    readings
}

/// One read of `register` at the address of `descriptor` that answers
/// `bytes`.
fn reads(descriptor: &SensorDescriptor, register: u8, bytes: &[u8]) -> Transaction {
    Transaction::write_read(descriptor.address(), vec![register], bytes.to_vec())
}

fn reading(source: TempSource, millicelsius: i32) -> Reading {
    Reading {
        source,
        value: Temperature::from_millicelsius(millicelsius),
    }
}

#[test]
fn a_descriptor_gives_the_address_of_its_part() {
    assert_eq!(LM75A.address(), 0x48);
    assert_eq!(TMP102.address(), 0x49);
    assert_eq!(TMP461.address(), 0x4c);
    assert_eq!(TMP464.address(), 0x4d);
}

// Each sensor is read at its own address by the driver its descriptor
// names, because the same register word means a different temperature
// to each of the two-byte parts.
#[test]
fn a_sensor_is_read_by_the_driver_of_its_part() {
    assert_eq!(
        read(&LM75A, &[reads(&LM75A, 0x00, &[0x2A, 0xD0])]).as_slice(),
        [Ok(reading(TempSource::ControlBoard, 42_750))]
    );
    assert_eq!(
        read(&TMP102, &[reads(&TMP102, 0x00, &[0x2A, 0xD0])]).as_slice(),
        [Ok(reading(TempSource::Psu, 42_812))]
    );
    assert_eq!(
        read(
            &TMP461,
            &[
                reads(&TMP461, 0x03, &[0x00]),
                reads(&TMP461, 0x00, &[0x28]),
                reads(&TMP461, 0x15, &[0x40]),
                reads(&TMP461, 0x02, &[0x00]),
                reads(&TMP461, 0x03, &[0x00]),
                reads(&TMP461, 0x01, &[0x55]),
                reads(&TMP461, 0x10, &[0x80]),
            ]
        )
        .as_slice(),
        [
            Ok(reading(TempSource::Ambient, 40_250)),
            Ok(reading(TempSource::chip(CHAIN, ChipAddress::All), 85_500)),
        ]
    );
    assert_eq!(
        read(
            &TMP464,
            &[
                reads(&TMP464, 0x00, &[0x14, 0x20]),
                reads(&TMP464, 0x23, &[0x00, 0x00]),
                reads(&TMP464, 0x02, &[0x2A, 0xD0]),
            ]
        )
        .as_slice(),
        [
            Ok(reading(TempSource::hashboard(CHAIN, 0x4d), 40_250)),
            Ok(reading(
                TempSource::chip(CHAIN, ChipAddress::One(1)),
                85_625
            )),
        ]
    );
}

// A fault of the part reaches the caller of the sensor under the
// channel's source, so the thermal loop sees a dead sensor as a fault.
#[test]
fn a_sensor_reports_the_fault_of_its_driver() {
    assert_eq!(
        read(
            &TMP464,
            &[
                reads(&TMP464, 0x00, &[0x14, 0x20]).with_error(ErrorKind::Other),
                reads(&TMP464, 0x23, &[0x02, 0x00]),
            ]
        )
        .as_slice(),
        [
            Err(ReadingError {
                source: TempSource::hashboard(CHAIN, 0x4d),
                fault: SensorFault::I2c(ErrorKind::Other),
            }),
            Err(ReadingError {
                source: TempSource::chip(CHAIN, ChipAddress::One(1)),
                fault: SensorFault::OpenCircuit,
            }),
        ]
    );
}
