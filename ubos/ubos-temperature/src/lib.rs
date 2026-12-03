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

//! Board-temperature hardware drivers and the descriptor types a board
//! uses to declare its sensor topology. A driver implements [`Sensor`],
//! and [`I2cSensor`] is the driver that a descriptor names. A
//! [`TempSensor`] samples one driver and tells when it is down.
//! [`SensorArray`] holds one for each entry of a board's table, and
//! [`run`] samples a [`ReadingSource`] on each sample interval. A source
//! submits each reading through the handle of `ubos-thermal`, which owns
//! the reading types, filters the readings and writes the series of
//! every reading.

#![no_std]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]

#[cfg(test)]
extern crate std;

mod array;
pub mod lm75a;
mod sensor;
mod source;
mod temp_sensor;
pub mod tmp102;
pub mod tmp461;
pub mod tmp464;

pub use array::SensorArray;
pub use sensor::{
    I2cSensor, MAX_READINGS, ReadingError, Readings, Sensor, SensorDescriptor, SensorFault,
};
pub use source::{ReadingSource, Runner, run};
pub use temp_sensor::TempSensor;

// An event shows an integer in decimal, so each text names the base
// beside the address that the series and the log give in hex.
ubos_events::events! {
    sensor_down(address: u8)     warn = "Temperature sensor at decimal I2C address {} gives no reading",
    sensor_restored(address: u8) info = "Temperature sensor at decimal I2C address {} reads again",
}

#[cfg(test)]
#[path = "tests/run.rs"]
mod tests_run;
