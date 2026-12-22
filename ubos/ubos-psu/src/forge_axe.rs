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

use core::convert::Infallible;
use core::range::RangeInclusive;

use embassy_time::{Duration, Timer};
use embedded_hal::digital::{InputPin, OutputPin};
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::{Power, Temperature, Voltage};
use ubos_logging::info;

use crate::bus::{Bounded, Timed};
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
    wall_power_range: None,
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

impl<I, EN, PG> PsuBuilder<(I, EN, PG)> for ForgeAxePsu
where
    I: I2c + 'static,
    EN: OutputPin<Error = Infallible>,
    PG: InputPin<Error = Infallible>,
{
    type Driver = ForgeAxePsuDriver<I, EN, PG>;

    /// `PWR_EN` arrives driven low.
    fn build(
        self,
        descriptor: &PsuDescriptor<Self>,
        (i2c, pwr_en, vr_rdy): (I, EN, PG),
    ) -> Self::Driver {
        ForgeAxePsuDriver::new(i2c, pwr_en, vr_rdy, self.config(descriptor))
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
/// stage by and the two pins of the regulator.
pub struct ForgeAxePsuDriver<I, EN, PG>
where
    I: I2c + 'static,
    EN: OutputPin<Error = Infallible>,
    PG: InputPin<Error = Infallible>,
{
    i2c: Bounded<I>,
    /// The enable of the regulator. The rail is up only while both this
    /// pin and the `OPERATION` on-bit are set.
    pwr_en: EN,
    /// The power-good output of the regulator, sampled once after each
    /// enable.
    vr_rdy: PG,
    config: ForgeAxePsuConfig,
    init: InitGate,
}

impl<I, EN, PG> ForgeAxePsuDriver<I, EN, PG>
where
    I: I2c + 'static,
    EN: OutputPin<Error = Infallible>,
    PG: InputPin<Error = Infallible>,
{
    fn new(i2c: I, pwr_en: EN, vr_rdy: PG, config: ForgeAxePsuConfig) -> Self {
        Self {
            i2c: Bounded::new(i2c),
            pwr_en,
            vr_rdy,
            config,
            init: InitGate::new(),
        }
    }

    /// Bring the TPS53647 VRM up on the first call.
    async fn ready(&mut self) -> Result<(), Error<Timed<I::Error>>> {
        let Self {
            i2c, config, init, ..
        } = self;
        init.ensure(tps53647::init(i2c, &config.tps)).await
    }
}

impl<I, EN, PG> PsuDriver for ForgeAxePsuDriver<I, EN, PG>
where
    I: I2c + 'static,
    EN: OutputPin<Error = Infallible>,
    PG: InputPin<Error = Infallible>,
{
    type BusError = Timed<I::Error>;

    /// Program the limits, pulse the supervisor, raise `PWR_EN`, set the
    /// `OPERATION` on-bit, then sample `VR_RDY` after the ramp.
    ///
    /// A refused on command takes the rail down as `disable` does, because
    /// the caller reads the error as a rail that is off, and an on command
    /// whose answer was lost has landed.
    async fn enable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        // The supervisor sees a pulse before `PWR_EN` rises.
        self.heartbeat().await?;
        let _ = self.pwr_en.set_high();
        let Self { i2c, config, .. } = self;
        if let Err(error) = tps53647::enable(i2c, &config.tps).await {
            let _ = self.disable().await;
            return Err(error);
        }
        Timer::after(VR_RDY_SETTLE).await;
        if self.vr_rdy.is_low().unwrap_or(true) {
            crate::events::psu_power_good_low();
        }
        Ok(())
    }

    /// Clear the `OPERATION` on-bit, then drop `PWR_EN`. The pin drops
    /// even when the bus fails, and the bus error is returned.
    async fn disable(&mut self) -> Result<(), Error<Self::BusError>> {
        let result = match self.ready().await {
            Ok(()) => tps53647::disable(&mut self.i2c, &self.config.tps).await,
            Err(error) => Err(error),
        };
        let _ = self.pwr_en.set_low();
        result
    }

    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::set_voltage(i2c, &config.tps, voltage).await
    }

    async fn read_wall_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_pin(i2c, &config.tps).await.map(Some)
    }

    async fn read_rail_power(&mut self) -> Result<Option<Power>, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        tps53647::read_pout(i2c, &config.tps).await.map(Some)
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
