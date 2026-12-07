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

//! Generic enable-pin sequencing around a [`PsuDriver`].
//!
//! A board whose power stage needs one or more GPIO enable lines raised
//! in order, an optional power-good input to sample, and a settle delay
//! between the two wraps its `PMBus` driver in [`GatedPsu`] instead of
//! writing that sequencing by hand.

use embassy_time::{Duration, Timer};
use embedded_hal::digital::{InputPin, OutputPin};
use ubos_core::units::{Power, Temperature, Voltage};

use crate::{Error, ModelString, PsuDriver, StatusFlags, StatusHold, VoltageSource};

#[cfg(test)]
#[path = "tests/gated.rs"]
mod tests;

/// The power-good input of a supply that has none. It has no value, so a
/// [`GatedPsu`] of it holds no pin.
pub enum NoPin {}

impl embedded_hal::digital::ErrorType for NoPin {
    type Error = core::convert::Infallible;
}

impl InputPin for NoPin {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        match *self {}
    }

    fn is_low(&mut self) -> Result<bool, Self::Error> {
        match *self {}
    }
}

/// Whether the inner device's own on and off commands are part of the
/// sequence.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InnerGate {
    /// The inner [`PsuDriver::enable`] and [`PsuDriver::disable`] run inside the
    /// sequence, after the lines rise and before they drop.
    DriveOperation,
    /// Only the enable lines gate the output, for a device that rejects
    /// the software on and off command.
    PinsOnly,
}

/// Sequences up to `N` enable outputs, an optional power-good input, and
/// a settle delay around an inner [`PsuDriver`].
///
/// `enable` sends the inner heartbeat, raises the enable lines in array
/// order, waits `settle` if set, then samples `power_good` if present
/// and logs a warning when it reads low. `disable` drops
/// the lines in reverse order, and so does an `enable` whose inner
/// [`PsuDriver::enable`] fails. `inner_gate` says whether the inner device's
/// own [`PsuDriver::enable`] and [`PsuDriver::disable`] are part of the sequence.
pub struct GatedPsu<D, EN, PG, const N: usize> {
    inner: D,
    enables: [EN; N],
    power_good: Option<PG>,
    settle: Option<Duration>,
    inner_gate: InnerGate,
}

impl<D, EN, PG, const N: usize> GatedPsu<D, EN, PG, N>
where
    D: PsuDriver,
    EN: OutputPin,
    PG: InputPin,
{
    /// Construct a `GatedPsu` from an inner driver and already-configured
    /// pins. `enables` are raised on `enable` in array order and dropped
    /// on `disable` in reverse order.
    pub fn new(
        inner: D,
        enables: [EN; N],
        power_good: Option<PG>,
        settle: Option<Duration>,
        inner_gate: InnerGate,
    ) -> Self {
        Self {
            inner,
            enables,
            power_good,
            settle,
            inner_gate,
        }
    }

    /// Drop the enable lines in reverse of the order `enable` raises them
    /// in, so the stage that came up last goes down first.
    fn drop_lines(&mut self) {
        for line in self.enables.iter_mut().rev() {
            let _ = line.set_low();
        }
    }
}

impl<D, EN, PG, const N: usize> PsuDriver for GatedPsu<D, EN, PG, N>
where
    D: PsuDriver,
    EN: OutputPin,
    PG: InputPin,
{
    type BusError = D::BusError;

    async fn enable(&mut self) -> Result<(), Error<D::BusError>> {
        // A no-mutation read that also drives the inner device's lazy
        // init, so protection limits are programmed before any enable
        // line goes high.
        self.inner.read_status().await?;
        // The supervisor of a supply with a heartbeat sees a pulse before
        // any enable line goes high.
        self.inner.heartbeat().await?;
        for line in &mut self.enables {
            let _ = line.set_high();
        }
        // A supply that refused the on command is left as `disable` leaves
        // it, because the caller takes the error as a rail that is off. The
        // off command goes out too, because an on command whose answer was
        // lost has landed.
        if self.inner_gate == InnerGate::DriveOperation
            && let Err(error) = self.inner.enable().await
        {
            let _ = self.disable().await;
            return Err(error);
        }
        if let Some(settle) = self.settle {
            Timer::after(settle).await;
        }
        if let Some(power_good) = &mut self.power_good {
            // A read that fails is reported as low: the event is the
            // only thing this sample feeds, and a rail whose readiness
            // cannot be read deserves it.
            if power_good.is_low().unwrap_or(true) {
                crate::events::psu_power_good_low();
            }
        }
        Ok(())
    }

    async fn disable(&mut self) -> Result<(), Error<D::BusError>> {
        let result = if self.inner_gate == InnerGate::DriveOperation {
            self.inner.disable().await
        } else {
            Ok(())
        };
        self.drop_lines();
        result
    }

    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<D::BusError>> {
        self.inner.set_voltage(voltage).await
    }

    async fn read_input_power(&mut self) -> Result<Power, Error<D::BusError>> {
        self.inner.read_input_power().await
    }

    async fn read_output_power(&mut self) -> Result<Power, Error<D::BusError>> {
        self.inner.read_output_power().await
    }

    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<D::BusError>> {
        self.inner.read_output_voltage().await
    }

    async fn read_secondary_voltage(&mut self) -> Option<Result<Voltage, Error<D::BusError>>> {
        self.inner.read_secondary_voltage().await
    }

    async fn read_temperature(&mut self) -> Option<Result<Temperature, Error<D::BusError>>> {
        self.inner.read_temperature().await
    }

    fn voltage_source(&self) -> VoltageSource {
        self.inner.voltage_source()
    }

    async fn read_status(&mut self) -> Result<StatusFlags, Error<D::BusError>> {
        self.inner.read_status().await
    }

    fn status_hold(&self) -> StatusHold {
        self.inner.status_hold()
    }

    fn model(&self) -> Option<ModelString> {
        self.inner.model()
    }

    async fn heartbeat(&mut self) -> Result<(), Error<D::BusError>> {
        self.inner.heartbeat().await
    }
}
