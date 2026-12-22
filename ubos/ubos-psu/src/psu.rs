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

//! The [`PsuDriver`] trait a board's driver implements.

use ubos_core::units::{Power, Temperature, Voltage};

use crate::{Error, StatusFlags};

/// Capacity of the detected PSU model string, matching the system-info
/// API's hardware-identity string width.
pub const MODEL_LEN: usize = 40;

/// The PSU model string a driver identifies during its one-shot init.
pub type ModelString = heapless::String<MODEL_LEN>;

/// Where a measured output-rail voltage comes from. It is the `type`
/// label of the measured-voltage gauge, so every board names its
/// readings the same way and a dashboard needs no list of parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoltageSource {
    /// The supply's own readback of its output.
    Psu,
    /// A separate monitor on the rail.
    Feedback,
}

impl VoltageSource {
    /// The label value the gauge carries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Psu => "psu",
            Self::Feedback => "feedback",
        }
    }
}

/// How long a fault flag stays in the answers of [`PsuDriver::read_status`]. It
/// decides whether the fall of a flag is recorded as the end of its
/// fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusHold {
    /// A flag stays raised for as long as the supply reports the fault,
    /// so its fall is the end of the fault.
    WhileReported,
    /// One read takes the flag, so its fall tells nothing about the
    /// fault.
    OneRead,
}

/// Async PSU control surface, with one implementation per hardware
/// platform.
///
/// Every call takes the driver mutably, because the PSU task is the one
/// caller of a driver and makes one call at a time. A driver holds its
/// bus and its state as plain fields, with no lock.
pub trait PsuDriver {
    /// The error of the bus that the driver holds.
    type BusError: crate::BusFault;

    /// Enable the output rail, initializing the hardware if needed.
    /// An implementation may wait for startup, but success does not guarantee
    /// that the measured voltage has settled.
    async fn enable(&mut self) -> Result<(), Error<Self::BusError>>;
    /// Turn the output rail off. The PSU task records the rail as cut
    /// after the call succeeds.
    async fn disable(&mut self) -> Result<(), Error<Self::BusError>>;
    /// Program the rail to `voltage`, or to the nearest value the supply
    /// can produce, and return the voltage the rail was set to.
    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<Self::BusError>>;
    /// Read the power the supply draws. `Ok(None)` means the supply has no
    /// monitor on its input, and the reading then carries no wall power.
    async fn read_wall_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>>;
    /// Read the power the supply delivers on the output rail. `Ok(None)`
    /// means the supply has no monitor on its rail, and the reading then
    /// carries no rail power.
    async fn read_rail_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>>;
    /// Read the actual output rail voltage; see
    /// [`crate::PsuReading::output_voltage_measured`] for why. The source
    /// register is implementation-defined.
    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<Self::BusError>>;
    /// Optional separate monitor on the same output rail, for
    /// cross-checking [`Self::read_output_voltage`]. `None`, the default, means the
    /// board exposes only one source. The reading is published as
    /// [`VoltageSource::Feedback`].
    async fn read_secondary_voltage(&mut self) -> Option<Result<Voltage, Error<Self::BusError>>> {
        None
    }
    /// Read the temperature of the supply. `None`, the default, means the
    /// supply has no sensor that the driver reads.
    async fn read_temperature(&mut self) -> Option<Result<Temperature, Error<Self::BusError>>> {
        None
    }
    /// Where [`Self::read_output_voltage`] reads the rail from.
    fn voltage_source(&self) -> VoltageSource;
    /// Read the PSU STATUS register and decode the four fault flags.
    async fn read_status(&mut self) -> Result<StatusFlags, Error<Self::BusError>>;
    /// How long a flag stays in the answers of [`PsuDriver::read_status`]. The
    /// default is a supply that reports a fault for as long as it lasts.
    fn status_hold(&self) -> StatusHold {
        StatusHold::WhileReported
    }
    /// The model string the driver identified, or `None` before it has
    /// and for a supply that reports none.
    fn model(&self) -> Option<ModelString> {
        None
    }
    /// Send the supply its heartbeat. [`crate::PowerSupply::run`] calls it
    /// every [`crate::PsuDescriptor::heartbeat_period`], so the PSU task stays the one
    /// task that reaches the driver.
    async fn heartbeat(&mut self) -> Result<(), Error<Self::BusError>> {
        Ok(())
    }
}
