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

use embassy_futures::block_on;
use embedded_hal_async::i2c::{ErrorKind, ErrorType, Operation};
use rusty_fork::rusty_fork_test;
use ubos_core::units::Temperature;

use super::*;
use crate::lm75a::Lm75a;
use crate::temp_sensor::READ_TIMEOUT;
use embedded_hal_async::i2c::SevenBitAddress;
use ubos_thermal::{Reading, TempSource};

/// The address of the sensor that answers.
const ANSWERS: SevenBitAddress = 0x48;

/// The address of the sensor that the bus fails.
const FAILS: SevenBitAddress = 0x49;

/// The register bytes of 25 degrees.
const DEGREES_25: [u8; 2] = [25, 0];

/// A bus that answers every read of [`ANSWERS`] with [`DEGREES_25`] and
/// fails every transfer to another address.
struct Bus;

impl ErrorType for Bus {
    type Error = ErrorKind;
}

impl I2c for Bus {
    async fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), ErrorKind> {
        if address != ANSWERS {
            return Err(ErrorKind::Other);
        }
        for operation in operations {
            if let Operation::Read(buffer) = operation {
                buffer.copy_from_slice(&DEGREES_25);
            }
        }
        Ok(())
    }
}

/// A bus that never answers a transfer to another address than
/// [`ANSWERS`], and answers [`ANSWERS`] as [`Bus`] does.
struct Silent;

impl ErrorType for Silent {
    type Error = ErrorKind;
}

impl I2c for Silent {
    async fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), ErrorKind> {
        if address != ANSWERS {
            core::future::pending::<()>().await;
        }
        Bus.transaction(address, operations).await
    }
}

static SENSORS: [SensorDescriptor; 2] = [
    SensorDescriptor::Lm75a(Lm75a::hashboard(0, FAILS)),
    SensorDescriptor::Lm75a(Lm75a::hashboard(0, ANSWERS)),
];

// Each test takes the one handle of thermal, so each runs in a process
// of its own.
rusty_fork_test! {
    #[test]
    fn a_sample_submits_each_reading_and_passes_over_a_sensor_that_fails() {
        let (taken, thermal) = Handle::take();
        let mut array = SensorArray::<2, Bus>::new(&SENSORS, thermal, || Bus);
        block_on(array.sample());
        let expected = Reading {
            source: TempSource::hashboard(ubos_core::index::HashboardIndex(0), ANSWERS),
            value: Temperature::from_celsius(25),
        };
        assert_eq!(taken.try_take_submitted(), Some(expected));
        assert_eq!(taken.try_take_submitted(), None, "the failed sensor gave none");
    }

    #[test]
    fn a_sensor_that_never_answers_does_not_stop_the_sensor_behind_it() {
        let driver = embassy_time::MockDriver::get();
        driver.reset();
        let (taken, thermal) = Handle::take();
        let mut array = SensorArray::<2, Silent>::new(&SENSORS, thermal, || Silent);
        let mut sample = core::pin::pin!(array.sample());
        let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
        assert!(sample.as_mut().poll(&mut cx).is_pending(), "the first sensor holds the read");
        assert_eq!(taken.try_take_submitted(), None);
        driver.advance(READ_TIMEOUT);
        assert!(sample.as_mut().poll(&mut cx).is_ready(), "the read of the first sensor ended");
        let expected = Reading {
            source: TempSource::hashboard(ubos_core::index::HashboardIndex(0), ANSWERS),
            value: Temperature::from_celsius(25),
        };
        assert_eq!(taken.try_take_submitted(), Some(expected));
    }
}
