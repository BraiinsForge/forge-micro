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

//! Descriptor-driven multi-sensor hashboard temperature aggregator.
//!
//! A board describes its sensor topology as `&'static` [`SensorDescriptor`]
//! entries, then instantiates [`SensorArray`] with them. On each sample,
//! `SensorArray` samples the [`TempSensor`] of every entry. Boards supply
//! only the topology.

use embedded_hal_async::i2c::I2c;
use ubos_thermal::Handle;

use crate::{I2cSensor, ReadingSource, SensorDescriptor, TempSensor};

#[cfg(test)]
#[path = "tests/array.rs"]
mod tests;

/// Multi-sensor hashboard aggregator over a board's sensor table of up
/// to `N` sensors.
pub struct SensorArray<const N: usize, Bus> {
    sensors: heapless::Vec<TempSensor<I2cSensor<Bus>>, N>,
}

impl<const N: usize, Bus: I2c> SensorArray<N, Bus> {
    /// One [`TempSensor`] for each of `sensors`, each read through a
    /// device of its own from `bus_device`. Each reading goes to
    /// `thermal`.
    ///
    /// # Panics
    ///
    /// Panics when `sensors` holds more than `N` entries.
    #[must_use]
    pub fn new(
        sensors: impl IntoIterator<Item = &'static SensorDescriptor>,
        thermal: Handle,
        mut bus_device: impl FnMut() -> Bus,
    ) -> Self {
        Self {
            sensors: sensors
                .into_iter()
                .map(|descriptor| {
                    TempSensor::new(I2cSensor::new(descriptor, bus_device()), thermal)
                })
                .collect(),
        }
    }
}

impl<const N: usize, Bus> ReadingSource for SensorArray<N, Bus>
where
    Bus: I2c,
{
    async fn sample(&mut self) {
        for sensor in &mut self.sensors {
            sensor.sample().await;
        }
    }
}
