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

use core::cell::Cell;
use core::marker::PhantomData;
use core::range::RangeInclusive;

use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_time::Duration;
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use portable_atomic::{AtomicBool, Ordering};
use ubos_logging::info;

use ubos_core::units::{Current, Power, Voltage};

use crate::state::{Device, RawMutex, Shared};
use crate::tps6287x::{SoftStartRampTime, Tps6287xConfig, VoltageRampSpeed, VoltageRange};
use crate::{
    Error, ModelString, PsuBuilder, PsuDescriptor, PsuDriver, StatusFlags, StatusHold,
    VoltageSource, heartbeat, ina230, tps6287x,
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
    input_power: Some(RangeInclusive {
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

/// The BMM power stage as a [`Device`]. A marker type: it names the bus
/// and the config the guarded state is built from, and carries the init
/// sequence. Nothing constructs it.
struct BmmDevice<I>(PhantomData<I>);

impl<I: I2c> Device for BmmDevice<I> {
    type Bus = I;
    type Config = BmmPsuConfig;
    type BusError = I::Error;

    /// Initialization sequence for the BMM power stage: both INA230
    /// monitors and the `TPS6287x` converter.
    async fn init(
        i2c: &mut I,
        config: &mut BmmPsuConfig,
    ) -> Result<Option<ModelString>, Error<I::Error>> {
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
        tps6287x::init(i2c, &config.dcdc).await?;
        Ok(None)
    }
}

/// The lock, the termination flag and the guarded state of a
/// [`BmmPsuDriver`], which owns it.
type BmmShared<I> = Shared<BmmDevice<I>>;

/// The driver of the BMM PSU, over the bus it reaches the power stage by.
pub struct BmmPsuDriver<I: I2c + 'static> {
    shared: BmmShared<I>,
    /// The fault flags a disable read off the converter before it stopped
    /// it, kept until the next status read reports them. The STATUS
    /// register clears on read, so they exist nowhere else by then.
    latched: BlockingMutex<RawMutex, Cell<StatusFlags>>,
    /// Set once an enable has run to its end, where it clears the
    /// undervoltage the soft-start ramp latches, and cleared by a disable.
    /// A disable reads the flags as faults only while this is set, because
    /// an enable dropped during the ramp leaves that undervoltage behind.
    ramped: AtomicBool,
}

impl<I: I2c + 'static> BmmPsuDriver<I> {
    fn new(i2c: I, config: BmmPsuConfig) -> Self {
        Self {
            shared: BmmShared::new(i2c, config),
            latched: BlockingMutex::new(Cell::new(StatusFlags::default())),
            ramped: AtomicBool::new(false),
        }
    }
}

impl<I: I2c + 'static> PsuDriver for BmmPsuDriver<I> {
    type BusError = I::Error;

    async fn enable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        // The supervisor sees a pulse before the converter starts switching.
        heartbeat::pulse(i2c, config.heartbeat_address)
            .await
            .map_err(Error::Bus)?;
        tps6287x::enable(i2c, &config.dcdc).await?;
        self.ramped.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Stop the converter, after reading the fault flags it latched while
    /// it was switching.
    ///
    /// The status read clears a stopped converter's undervoltage, so a sag
    /// that latched just before a rail cut is read here and reported by
    /// the next status read. A read that fails is dropped, so the cut goes
    /// ahead.
    async fn disable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        if self.ramped.swap(false, Ordering::SeqCst)
            && let Ok(true) = tps6287x::is_switching(i2c, &config.dcdc).await
            && let Ok(flags) = tps6287x::read_status(i2c, &config.dcdc).await
        {
            self.latched
                .lock(|latched| latched.set(latched.get().union(flags)));
        }
        tps6287x::disable(i2c, &config.dcdc).await
    }

    async fn set_voltage(&self, voltage: Voltage) -> Result<Voltage, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        tps6287x::set_voltage(i2c, &config.dcdc, voltage).await
    }

    async fn read_input_power(&self) -> Result<Power, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        ina230::read_power(i2c, config.ina_input_address, config.ina_input_max_current)
            .await
            .map_err(Error::Bus)
    }

    async fn read_output_power(&self) -> Result<Power, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        ina230::read_power(
            i2c,
            config.ina_output_address,
            config.ina_output_max_current,
        )
        .await
        .map_err(Error::Bus)
    }

    async fn read_output_voltage(&self) -> Result<Voltage, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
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
    async fn read_status(&self) -> Result<crate::StatusFlags, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        let switching = tps6287x::is_switching(i2c, &config.dcdc).await?;
        let mut flags = tps6287x::read_status(i2c, &config.dcdc).await?;
        flags.undervoltage &= switching;
        Ok(flags.union(self.latched.lock(Cell::take)))
    }

    /// The STATUS register clears on read, and a converter that a fault
    /// stopped raises no flag again.
    fn status_hold(&self) -> StatusHold {
        StatusHold::OneRead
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
            let _ = tps6287x::disable(i2c, &config.dcdc).await;
        }
    }
}
