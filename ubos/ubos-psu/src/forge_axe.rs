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

use core::marker::PhantomData;

use embassy_time::Duration;
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::{Power, Temperature, Voltage};
use ubos_logging::info;

use crate::state::{Device, Shared};
use crate::tps53647::{self, Tps53647Config};
use crate::{Error, ModelString, PsuDriver, VoltageSource, heartbeat, tmp102};

#[cfg(test)]
#[path = "tests/forge_axe.rs"]
mod tests;

/// Runtime configuration for `ForgeAxePsuDriver`.
#[derive(Clone, Copy)]
pub struct ForgeAxePsuDescriptor {
    /// TPS53647 VRM configuration.
    pub tps: Tps53647Config,
    /// I2C address of the `SLG46826G` supervisor that takes the heartbeat.
    pub heartbeat_address: SevenBitAddress,
    /// How often the supervisor is sent its heartbeat.
    pub heartbeat_interval: Duration,
    /// I2C address of the TMP102 on the PSU.
    pub temperature_address: SevenBitAddress,
}

impl ForgeAxePsuDescriptor {
    /// Default configuration for the Forge Axe board.
    pub const DEFAULT: Self = Self {
        tps: Tps53647Config::DEFAULT,
        heartbeat_address: 0x08,
        heartbeat_interval: Duration::from_secs(5),
        temperature_address: 0x49,
    };
}

/// The Forge Axe power stage as a [`Device`]. A marker type: it names
/// the bus and the config the guarded state is built from, and carries
/// the init sequence. Nothing constructs it.
pub struct ForgeAxeDevice<I>(PhantomData<I>);

impl<I: I2c> Device for ForgeAxeDevice<I> {
    type Bus = I;
    type Config = ForgeAxePsuDescriptor;
    type BusError = I::Error;

    /// Initialization sequence for the TPS53647 VRM.
    async fn init(
        i2c: &mut I,
        config: &mut ForgeAxePsuDescriptor,
    ) -> Result<Option<ModelString>, Error<I::Error>> {
        tps53647::init(i2c, &config.tps).await?;
        Ok(None)
    }
}

/// The lock, the termination flag and the guarded state of a
/// [`ForgeAxePsuDriver`], which owns it.
pub type ForgeAxeShared<I> = Shared<ForgeAxeDevice<I>>;

/// The driver of the Forge Axe PSU, over the bus it reaches the power
/// stage by.
pub struct ForgeAxePsuDriver<I: I2c + 'static> {
    shared: ForgeAxeShared<I>,
}

impl<I: I2c + 'static> ForgeAxePsuDriver<I> {
    pub fn new(i2c: I, config: ForgeAxePsuDescriptor) -> Self {
        Self {
            shared: ForgeAxeShared::new(i2c, config),
        }
    }
}

impl<I: I2c + 'static> PsuDriver for ForgeAxePsuDriver<I> {
    type BusError = I::Error;

    async fn enable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::enable(i2c, &config.tps).await
    }

    async fn disable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::disable(i2c, &config.tps).await
    }

    async fn set_voltage(&self, voltage: Voltage) -> Result<Voltage, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::set_voltage(i2c, &config.tps, voltage).await
    }

    async fn read_input_power(&self) -> Result<Power, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::read_pin(i2c, &config.tps).await
    }

    async fn read_output_power(&self) -> Result<Power, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::read_pout(i2c, &config.tps).await
    }

    async fn read_output_voltage(&self) -> Result<Voltage, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::read_vout(i2c, &config.tps).await
    }

    /// The TMP102 is a part of its own on the bus, so it is read through
    /// [`Shared::with_bus`] and answers while the regulator is down.
    async fn read_temperature(&self) -> Option<Result<Temperature, Error<I::Error>>> {
        let read = async |i2c: &mut I, config: &ForgeAxePsuDescriptor| {
            tmp102::read(i2c, config.temperature_address).await
        };
        Some(self.shared.with_bus(read).await)
    }

    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Psu
    }

    async fn read_status(&self) -> Result<crate::StatusFlags, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps53647::read_status(i2c, &config.tps).await
    }

    async fn heartbeat_interval(&self) -> Option<Duration> {
        Some(
            self.shared
                .with_config(|config| config.heartbeat_interval)
                .await,
        )
    }

    /// Send a heartbeat to the `SLG46826G` if init has succeeded.
    ///
    /// A heartbeat keeps a running device alive, so it takes the lock
    /// through [`Shared::initialized`] and never brings the device up
    /// itself.
    async fn heartbeat(&self) -> Result<(), Error<I::Error>> {
        if self.shared.is_terminated() {
            return Err(Error::Terminated);
        }
        let Some(mut psu) = self.shared.initialized().await else {
            return Ok(());
        };
        let (i2c, config) = psu.split();
        info!("sending the heartbeat");
        heartbeat::pulse(i2c, config.heartbeat_address)
            .await
            .map_err(Error::Bus)
    }

    async fn terminate(&self) {
        if let Some(mut psu) = self.shared.terminate().await {
            let (i2c, config) = psu.split();
            let _ = tps53647::disable(i2c, &config.tps).await;
        }
    }
}
