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

//! `BmmPsuDriver` handle and `PsuDriver` trait impl.

use core::range::RangeInclusive;

use embassy_time::Duration;
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_logging::info;

use ubos_core::units::{Current, Power, Voltage};

use crate::bus::{Bounded, Timed};
use crate::init::InitGate;
use crate::tps6287x::{SoftStartRampTime, Tps6287xConfig, VoltageRampSpeed, VoltageRange};
use crate::{
    Error, PsuBuilder, PsuDescriptor, PsuDriver, StatusFlags, StatusHold, VoltageSource, heartbeat,
    ina230, tps6287x,
};

#[cfg(test)]
#[path = "tests/bmm.rs"]
mod tests;

/// The power stage of the BMM101, which every miniminer carries, as the
/// descriptor of a machine names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BmmPsu;

/// What the BMM power stage can do.
pub const BMM_PSU: PsuDescriptor<BmmPsu> = PsuDescriptor {
    voltage: RangeInclusive {
        start: Voltage::from_mv(400),
        last: Voltage::from_mv(1675),
    },
    voltage_step: Voltage::from_mv(5),
    wall_power_range: Some(RangeInclusive {
        start: Power::from_mw(19_000),
        last: Power::from_mw(67_000),
    }),
    heartbeat_period: Some(Duration::from_secs(5)),
    builder: BmmPsu,
};

impl BmmPsu {
    /// The config of the driver of a supply that `descriptor` describes.
    /// The converter is set to the range of the descriptor, and a
    /// descriptor that its register has no setting for is a bug.
    const fn config(descriptor: &PsuDescriptor<Self>) -> BmmPsuConfig {
        BmmPsuConfig {
            dcdc: Tps6287xConfig {
                address: 0x40,
                initial_voltage: Voltage::from_mv(750),
                voltage_range: VoltageRange::of(descriptor.voltage, descriptor.voltage_step)
                    .expect("BUG: the converter has no setting for the range of the descriptor"),
                ramp_speed: VoltageRampSpeed::VRamp1_25,
                soft_start: SoftStartRampTime::SSTime1,
            },
            heartbeat_address: 0x08,
            ina_input_address: 0x46,
            ina_output_address: 0x43,
            ina_input_max_current: Current::from_amps(6),
            ina_output_max_current: Current::from_amps(30),
            ina_input_shunt_microohm: 6_000,
            ina_output_shunt_microohm: 1_960,
        }
    }
}

// A descriptor that the converter has no setting for stops the build.
const _: BmmPsuConfig = BmmPsu::config(&BMM_PSU);

impl<I: I2c + 'static> PsuBuilder<I> for BmmPsu {
    type Driver = BmmPsuDriver<I>;

    fn build(self, descriptor: &PsuDescriptor<Self>, i2c: I) -> Self::Driver {
        BmmPsuDriver::new(i2c, Self::config(descriptor))
    }
}

/// Runtime configuration for `BmmPsuDriver`, shared verbatim between the
/// BMM100 and BMM101 boards.
#[derive(Clone, Copy, Debug)]
struct BmmPsuConfig {
    dcdc: Tps6287xConfig,
    heartbeat_address: SevenBitAddress,
    ina_input_address: SevenBitAddress,
    ina_output_address: SevenBitAddress,
    ina_input_max_current: Current,
    ina_output_max_current: Current,
    ina_input_shunt_microohm: u32,
    ina_output_shunt_microohm: u32,
}

/// The driver of the BMM PSU, over the bus it reaches the power stage by.
pub struct BmmPsuDriver<I: I2c + 'static> {
    i2c: Bounded<I>,
    config: BmmPsuConfig,
    init: InitGate,
    /// The fault flags a disable read off the converter before it stopped
    /// it, kept until the next status read reports them. The STATUS
    /// register clears on read, so they exist nowhere else by then.
    latched: StatusFlags,
    /// Set once an enable has run to its end, where it clears the
    /// undervoltage the soft-start ramp latches, and cleared by a disable.
    /// A disable reads the flags as faults only while this is set, because
    /// an enable dropped during the ramp leaves that undervoltage behind.
    ramped: bool,
}

impl<I: I2c + 'static> BmmPsuDriver<I> {
    fn new(i2c: I, config: BmmPsuConfig) -> Self {
        Self {
            i2c: Bounded::new(i2c),
            config,
            init: InitGate::new(),
            latched: StatusFlags::default(),
            ramped: false,
        }
    }

    /// Bring the power stage up on the first call: both INA230 monitors
    /// and the `TPS6287x` converter.
    async fn ready(&mut self) -> Result<(), Error<Timed<I::Error>>> {
        let Self {
            i2c, config, init, ..
        } = self;
        init.ensure(async {
            ina230::init(
                i2c,
                config.ina_input_address,
                config.ina_input_max_current,
                config.ina_input_shunt_microohm,
            )
            .await
            .map_err(Error::Bus)?;
            ina230::init(
                i2c,
                config.ina_output_address,
                config.ina_output_max_current,
                config.ina_output_shunt_microohm,
            )
            .await
            .map_err(Error::Bus)?;
            tps6287x::init(i2c, &config.dcdc).await
        })
        .await
    }
}

impl<I: I2c + 'static> PsuDriver for BmmPsuDriver<I> {
    type BusError = Timed<I::Error>;

    async fn enable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        // The supervisor sees a pulse before the converter starts switching.
        heartbeat::pulse(i2c, config.heartbeat_address)
            .await
            .map_err(Error::Bus)?;
        tps6287x::enable(i2c, &config.dcdc).await?;
        self.ramped = true;
        Ok(())
    }

    /// Stop the converter, after reading the fault flags it latched while
    /// it was switching.
    ///
    /// The status read clears a stopped converter's undervoltage, so a sag
    /// that latched just before a rail cut is read here and reported by
    /// the next status read. A read that fails is dropped, so the cut goes
    /// ahead.
    async fn disable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        if core::mem::take(&mut self.ramped)
            && let Ok(true) = tps6287x::is_switching(i2c, &config.dcdc).await
            && let Ok(flags) = tps6287x::read_status(i2c, &config.dcdc).await
        {
            self.latched = self.latched.union(flags);
        }
        tps6287x::disable(i2c, &config.dcdc).await
    }

    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps6287x::set_voltage(i2c, &config.dcdc, voltage).await
    }

    async fn read_wall_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        ina230::read_power(i2c, config.ina_input_address, config.ina_input_max_current)
            .await
            .map(Some)
            .map_err(Error::Bus)
    }

    async fn read_rail_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        ina230::read_power(
            i2c,
            config.ina_output_address,
            config.ina_output_max_current,
        )
        .await
        .map(Some)
        .map_err(Error::Bus)
    }

    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        ina230::read_bus_voltage(i2c, config.ina_output_address)
            .await
            .map_err(Error::Bus)
    }

    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Feedback
    }

    /// Read the converter's fault flags, with undervoltage cleared while
    /// the converter is stopped, and report with them the flags the last
    /// disable read before it stopped the converter.
    ///
    /// A stopped converter holds no voltage and reports that as
    /// undervoltage, so the flag is a fault only while the rail is on.
    async fn read_status(&mut self) -> Result<crate::StatusFlags, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        let switching = tps6287x::is_switching(i2c, &config.dcdc).await?;
        let mut flags = tps6287x::read_status(i2c, &config.dcdc).await?;
        flags.undervoltage &= switching;
        Ok(flags.union(core::mem::take(&mut self.latched)))
    }

    /// The STATUS register clears on read, and a converter that a fault
    /// stopped raises no flag again.
    fn status_hold(&self) -> StatusHold {
        StatusHold::OneRead
    }

    /// Send a heartbeat to the `SLG46826G` if init has succeeded.
    ///
    /// A heartbeat keeps a running device alive, so it never brings the
    /// device up itself.
    async fn heartbeat(&mut self) -> Result<(), Error<Self::BusError>> {
        if !self.init.is_initialized() {
            return Ok(());
        }
        info!("sending the heartbeat");
        heartbeat::pulse(&mut self.i2c, self.config.heartbeat_address)
            .await
            .map_err(Error::Bus)
    }
}
