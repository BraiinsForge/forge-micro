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

//! The descriptor a board declares a sensor with, the sensor that reads
//! through it, and the readings and faults that every driver answers in.

use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use heapless::Vec;
use ubos_core::units::Temperature;
use ubos_thermal::{Reading, TempSource};

use crate::lm75a::Lm75a;
use crate::tmp102::Tmp102;
use crate::tmp461::Tmp461;
use crate::tmp464::Tmp464;
use crate::{lm75a, tmp102, tmp461, tmp464};

#[cfg(test)]
#[path = "tests/sensor.rs"]
mod tests;

/// One sensor's board topology, supplied by the board as const data.
#[derive(Clone, Copy)]
pub enum SensorDescriptor {
    /// A sensor that the [`lm75a`] driver reads.
    Lm75a(Lm75a),
    /// A sensor that the [`tmp102`] driver reads.
    Tmp102(Tmp102),
    /// A sensor that the [`tmp461`] driver reads.
    Tmp461(Tmp461),
    /// A sensor that the [`tmp464`] driver reads.
    Tmp464(Tmp464),
}

impl SensorDescriptor {
    /// The 7-bit I2C address that the board gives the sensor.
    #[must_use]
    pub const fn address(&self) -> SevenBitAddress {
        match self {
            Self::Lm75a(sensor) => sensor.address,
            Self::Tmp102(sensor) => sensor.address,
            Self::Tmp461(sensor) => sensor.address,
            Self::Tmp464(sensor) => sensor.address,
        }
    }

    /// What each channel measures, the local channel first and then the
    /// remote channels in order. A channel that the board leaves
    /// unwired is `None`.
    #[must_use]
    pub const fn sources(&self) -> [Option<TempSource>; MAX_READINGS] {
        match self {
            Self::Lm75a(sensor) => [Some(sensor.local()), None, None, None, None],
            Self::Tmp102(sensor) => [Some(sensor.local()), None, None, None, None],
            Self::Tmp461(sensor) => [
                Some(sensor.local()),
                Some(sensor.remote()),
                None,
                None,
                None,
            ],
            Self::Tmp464(sensor) => {
                let remote = sensor.remote();
                [
                    Some(sensor.local()),
                    remote[0],
                    remote[1],
                    remote[2],
                    remote[3],
                ]
            }
        }
    }
}

/// A driver of one sensor, which the temperature task reads on each
/// sample.
#[allow(async_fn_in_trait)]
pub trait Sensor {
    /// What a failed transfer on the bus of the driver gives.
    type Error: core::fmt::Debug;

    /// The I2C address of the sensor, which names it in its events and
    /// its series. The address alone names it, so two sensors of one
    /// machine with one address, each on a bus of its own, would write
    /// one series and record one event.
    fn address(&self) -> SevenBitAddress;

    /// Read every channel, each tagged with what it measures, or with the
    /// fault that kept it from a reading.
    async fn read(&mut self) -> Readings<Self::Error>;
}

/// The sensor that a [`SensorDescriptor`] names. Each owns its bus
/// device, so a device that serialises a shared bus, such as embassy's
/// `I2cDevice`, lets every sensor be read on its own.
pub struct I2cSensor<Bus> {
    descriptor: &'static SensorDescriptor,
    bus: Bus,
}

impl<Bus> I2cSensor<Bus> {
    /// The sensor of `descriptor` on `bus`, which the sensor owns from here on.
    #[must_use]
    pub const fn new(descriptor: &'static SensorDescriptor, bus: Bus) -> Self {
        Self { descriptor, bus }
    }
}

impl<Bus: I2c> Sensor for I2cSensor<Bus> {
    type Error = Bus::Error;

    fn address(&self) -> SevenBitAddress {
        self.descriptor.address()
    }

    async fn read(&mut self) -> Readings<Bus::Error> {
        match self.descriptor {
            SensorDescriptor::Lm75a(driver) => driver.read_temperatures(&mut self.bus).await,
            SensorDescriptor::Tmp102(driver) => driver.read_temperatures(&mut self.bus).await,
            SensorDescriptor::Tmp461(driver) => driver.read_temperatures(&mut self.bus).await,
            SensorDescriptor::Tmp464(driver) => driver.read_temperatures(&mut self.bus).await,
        }
    }
}

pub(crate) fn add_source<E, F: Into<SensorFault<E>>>(
    source: TempSource,
    result: Result<Temperature, F>,
) -> Result<Reading, ReadingError<E>> {
    result
        .map(|value| Reading { source, value })
        .map_err(|fault| ReadingError {
            source,
            fault: fault.into(),
        })
}

/// Why a channel gave no reading, normalised across every driver's
/// `Error` enum.
#[derive(Debug, PartialEq, Eq)]
pub enum SensorFault<E> {
    /// The bus transfer failed, with the error of the bus.
    I2c(E),
    /// The decoded value, which is outside the range that the driver accepts.
    OutOfRange(Temperature),
    /// The remote diode is open, which is its state while the chip that it
    /// senses has no power.
    OpenCircuit,
    /// The remote diode is shorted.
    ShortCircuit,
    /// The channel is at full scale, which a diode with no bias gives.
    Saturated,
    /// Every bit read as one, so no part drove the bus.
    Undriven,
}

impl<E> From<lm75a::Error<E>> for SensorFault<E> {
    fn from(e: lm75a::Error<E>) -> Self {
        match e {
            lm75a::Error::I2c(e) => Self::I2c(e),
            lm75a::Error::OutOfRange(temperature) => Self::OutOfRange(temperature),
            lm75a::Error::Undriven => Self::Undriven,
        }
    }
}

impl<E> From<tmp102::Error<E>> for SensorFault<E> {
    fn from(e: tmp102::Error<E>) -> Self {
        match e {
            tmp102::Error::I2c(e) => Self::I2c(e),
            tmp102::Error::OutOfRange(temperature) => Self::OutOfRange(temperature),
            tmp102::Error::Undriven => Self::Undriven,
        }
    }
}

impl<E> From<tmp461::Error<E>> for SensorFault<E> {
    fn from(e: tmp461::Error<E>) -> Self {
        match e {
            tmp461::Error::I2c(e) => Self::I2c(e),
            tmp461::Error::OutOfRange(temperature) => Self::OutOfRange(temperature),
            tmp461::Error::OpenCircuit => Self::OpenCircuit,
            tmp461::Error::ShortCircuit => Self::ShortCircuit,
            tmp461::Error::Saturated => Self::Saturated,
        }
    }
}

impl<E> From<tmp464::Error<E>> for SensorFault<E> {
    fn from(e: tmp464::Error<E>) -> Self {
        match e {
            tmp464::Error::I2c(e) => Self::I2c(e),
            tmp464::Error::OutOfRange(temperature) => Self::OutOfRange(temperature),
            tmp464::Error::OpenCircuit => Self::OpenCircuit,
            tmp464::Error::ShortCircuit => Self::ShortCircuit,
        }
    }
}

/// A channel that gave no reading in one sample: what it measures and why it
/// failed.
#[derive(Debug, PartialEq, Eq)]
pub struct ReadingError<E> {
    /// What the channel would have measured.
    pub source: TempSource,
    /// Why the channel gave no reading.
    pub fault: SensorFault<E>,
}

/// A TMP464's local channel and its remote channels.
pub const MAX_READINGS: usize = 5;

/// The caller decides what a fault means.
pub type Readings<E> = Vec<Result<Reading, ReadingError<E>>, MAX_READINGS>;
