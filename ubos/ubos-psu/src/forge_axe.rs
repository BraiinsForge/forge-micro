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

//! `ForgeAxePsuDriver` handle and `PsuDriver` trait impl for the Forge Axe power
//! stage: one TPS53647 multiphase `PMBus` VRM. All telemetry comes
//! from the controller itself — there is no separate output monitor.

use core::range::RangeInclusive;

use embassy_time::Duration;
use embedded_hal::digital::{InputPin, OutputPin};
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::{Power, Temperature, Voltage};
use ubos_logging::info;

use crate::bus::{Bounded, Timed};
use crate::gated::{GatedPsu, InnerGate};
use crate::init::InitGate;
use crate::tps53647::{self, Phases, Tps53647Config};
use crate::{Error, PsuBuilder, PsuDescriptor, PsuDriver, VoltageSource, heartbeat, tmp102};

#[cfg(test)]
#[path = "tests/forge_axe.rs"]
mod tests;

/// A PSU board of the Forge Axe, as the descriptor of a machine names
/// it. The EEPROM of the board picks the variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeAxePsu {
    /// The board whose EEPROM reads `FAPS0001`.
    Faps0001,
}

/// What the `FAPS0001` board can do. The floor and the step are those of
/// the VID table of its regulator, which the driver takes from here.
pub const FAPS0001_PSU: PsuDescriptor<ForgeAxePsu> = PsuDescriptor {
    voltage: RangeInclusive {
        start: Voltage::from_mv(250),
        last: Voltage::from_mv(1200),
    },
    voltage_step: Voltage::from_mv(5),
    input_power: None,
    heartbeat_period: Some(Duration::from_secs(5)),
    builder: ForgeAxePsu::Faps0001,
};

/// Covers the soft-start ramp between raising the enable pin and
/// sampling `VR_RDY`.
const VR_RDY_SETTLE: Duration = Duration::from_millis(10);

impl ForgeAxePsu {
    /// The config of the driver of this board, whose regulator takes its
    /// range and its step from `descriptor`. The driver refuses a voltage
    /// outside that range.
    const fn config(self, descriptor: &PsuDescriptor<Self>) -> ForgeAxePsuConfig {
        match self {
            Self::Faps0001 => ForgeAxePsuConfig {
                tps: Tps53647Config {
                    // The board populates three power stages.
                    phases: Some(Phases::Three),
                    ..Tps53647Config::new(descriptor.voltage, descriptor.voltage_step)
                },
                heartbeat_address: 0x08,
                temperature_address: 0x49,
            },
        }
    }
}

impl<I: I2c + 'static, EN: OutputPin, PG: InputPin> PsuBuilder<(I, EN, PG)> for ForgeAxePsu {
    type Driver = GatedPsu<ForgeAxePsuDriver<I>, EN, PG, 1>;

    /// The regulator is gated by `PWR_EN`, which arrives driven low, with
    /// a check of `VR_RDY` after the ramp.
    fn build(
        self,
        descriptor: &PsuDescriptor<Self>,
        (i2c, enable, power_good): (I, EN, PG),
    ) -> Self::Driver {
        GatedPsu::new(
            ForgeAxePsuDriver::new(i2c, self.config(descriptor)),
            [enable],
            Some(power_good),
            Some(VR_RDY_SETTLE),
            InnerGate::DriveOperation,
        )
    }
}

/// Runtime configuration for `ForgeAxePsuDriver`.
#[derive(Clone, Copy)]
struct ForgeAxePsuConfig {
    /// TPS53647 VRM configuration.
    tps: Tps53647Config,
    /// I2C address of the `SLG46826G` supervisor that takes the heartbeat.
    heartbeat_address: SevenBitAddress,
    /// I2C address of the TMP102 on the PSU.
    temperature_address: SevenBitAddress,
}

/// The driver of the Forge Axe PSU, over the bus it reaches the power
/// stage by.
pub struct ForgeAxePsuDriver<I: I2c + 'static> {
    i2c: Bounded<I>,
    config: ForgeAxePsuConfig,
    init: InitGate,
}

impl<I: I2c + 'static> ForgeAxePsuDriver<I> {
    fn new(i2c: I, config: ForgeAxePsuConfig) -> Self {
        Self {
            i2c: Bounded::new(i2c),
            config,
            init: InitGate::new(),
        }
    }

    /// Bring the TPS53647 VRM up on the first call.
    async fn ready(&mut self) -> Result<(), Error<Timed<I::Error>>> {
        let Self { i2c, config, init } = self;
        init.ensure(tps53647::init(i2c, &config.tps)).await
    }
}

impl<I: I2c + 'static> PsuDriver for ForgeAxePsuDriver<I> {
    type BusError = Timed<I::Error>;

    async fn enable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::enable(i2c, &config.tps).await
    }

    async fn disable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::disable(i2c, &config.tps).await
    }

    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::set_voltage(i2c, &config.tps, voltage).await
    }

    async fn read_input_power(&mut self) -> Result<Power, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_pin(i2c, &config.tps).await
    }

    async fn read_output_power(&mut self) -> Result<Power, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_pout(i2c, &config.tps).await
    }

    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_vout(i2c, &config.tps).await
    }

    /// The TMP102 is a part of its own on the bus, so it is read with no
    /// init of the regulator and answers while the regulator is down.
    async fn read_temperature(&mut self) -> Option<Result<Temperature, Error<Self::BusError>>> {
        Some(tmp102::read(&mut self.i2c, self.config.temperature_address).await)
    }

    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Psu
    }

    async fn read_status(&mut self) -> Result<crate::StatusFlags, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_status(i2c, &config.tps).await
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
