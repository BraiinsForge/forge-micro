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

//! `BfmPsuDriver` handle and `PsuDriver` trait impl for the Braiins Hashnode miner
//! power stage: one `SIC45x` `PMBus` DC/DC converter and one INA230
//! output monitor.

use core::fmt::Write as _;
use core::marker::PhantomData;
use core::range::RangeInclusive;

use embedded_hal::digital::OutputPin;
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::{Current, Power, Temperature, Voltage};

use crate::gated::{GatedPsu, InnerGate, NoPin};
use crate::sic45x::{LoopScale, Sic45xConfig};
use crate::state::{Device, Shared};
use crate::{
    Error, ModelString, PsuBuilder, PsuDescriptor, PsuDriver, VoltageSource, ina230, sic45x,
};

#[cfg(test)]
#[path = "tests/bfm.rs"]
mod tests;

/// The power stage of the Hashnode, as the descriptor of a machine names
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BfmPsu;

/// What the BFM power stage can do. The step is that of the output word
/// of its converter, to the nearest millivolt.
pub const BFM_PSU: PsuDescriptor<BfmPsu> = PsuDescriptor {
    voltage: RangeInclusive {
        start: Voltage::from_mv(400),
        last: Voltage::from_mv(4800),
    },
    voltage_step: Voltage::from_mv(2),
    input_power: None,
    heartbeat_period: None,
    builder: BfmPsu,
};

/// The config of the driver on the Hashnode, whose rail has four voltage
/// domains and tops at 4.8 V. The driver refuses a voltage outside
/// `voltage`.
///
/// The 3.3 V to 5.0 V VOUT range selects register `0xE802`, whose
/// LINEAR11 decode is 0.25, so `loop_scale` is `Scale0_25`.
const fn hashnode_config(voltage: RangeInclusive<Voltage>) -> BfmPsuConfig {
    BfmPsuConfig {
        sic: Sic45xConfig {
            address: 0x10,
            // Idle at the pre-open-core floor. The tuner programs the
            // operating voltage before enumerating the chips.
            initial_voltage: Voltage::from_mv(600),
            loop_scale: LoopScale::Scale0_25,
            // Headroom above the 4.8 V operating ceiling.
            vout_ov_fault: Voltage::from_mv(5000),
            vout_uv_fault: Voltage::from_mv(700),
            vin_ov_fault: Voltage::from_mv(22_000),
            vin_uv_warn: Voltage::from_mv(9_000),
            // Under the regulator's own 40 A limit, to protect the chips.
            // The highest output current measured on this board was
            // 25.9 A.
            iout_oc_fault: Current::from_ma(28_000),
            iout_oc_warn: Current::from_ma(26_000),
            // Warning only, because the device has no input-current fault
            // trip. The highest input current measured was 16 A.
            iin_oc_warn: Current::from_ma(16_000),
            ot_fault: Temperature::from_celsius(115),
            ot_warn: Temperature::from_celsius(95),
            power_good_on: Voltage::from_mv(1080),
            power_good_off: Voltage::from_mv(1020),
            voltage_min: voltage.start,
            voltage_max: voltage.last,
        },
        ..BfmPsuConfig::DEFAULT
    }
}

impl<I: I2c + 'static, EN: OutputPin> PsuBuilder<(I, EN)> for BfmPsu {
    type Driver = GatedPsu<BfmPsuDriver<I>, EN, NoPin, 1>;

    /// The converter is gated by its `SIC_EN` pin alone, because it
    /// rejects the `PMBus` `OPERATION` register, so the driver is built
    /// with no settle delay, no power-good input and no inner enable.
    /// The pin arrives driven low.
    fn build(self, descriptor: &PsuDescriptor<Self>, (i2c, enable): (I, EN)) -> Self::Driver {
        GatedPsu::new(
            BfmPsuDriver::new(i2c, hashnode_config(descriptor.voltage)),
            [enable],
            None,
            None,
            InnerGate::PinsOnly,
        )
    }
}

/// Runtime configuration for `BfmPsuDriver`.
#[derive(Clone, Copy, Debug)]
struct BfmPsuConfig {
    /// `SIC45x` `PMBus` converter configuration.
    pub sic: crate::sic45x::Sic45xConfig,
    /// INA230 7-bit I2C address. The hardware answers on 0x43 regardless
    /// of the schematic's nominal 0x53.
    pub ina_address: SevenBitAddress,
    /// Maximum expected load current for INA230 calibration.
    pub ina_max_current: Current,
    /// Shunt resistor value for INA230 calibration.
    pub ina_shunt_microohm: u32,
}

impl BfmPsuConfig {
    /// Default configuration for the BOS Hashnode board.
    pub const DEFAULT: Self = Self {
        sic: crate::sic45x::Sic45xConfig::DEFAULT,
        ina_address: 0x43,
        ina_max_current: Current::from_amps(30),
        ina_shunt_microohm: 2_000,
    };
}

/// The BFM power stage as a [`Device`]. A marker type: it names the bus
/// and the config the guarded state is built from, and carries the init
/// sequence. Nothing constructs it.
struct BfmDevice<I>(PhantomData<I>);

impl<I: I2c> Device for BfmDevice<I> {
    type Bus = I;
    type Config = BfmPsuConfig;
    type BusError = I::Error;

    /// Initialization sequence for the BFM power stage: INA230 monitor,
    /// then the `SIC45x` converter.
    async fn init(
        i2c: &mut I,
        config: &mut BfmPsuConfig,
    ) -> Result<Option<ModelString>, Error<I::Error>> {
        // The INA230's VS pin is powered from the SIC output rail, so
        // during init it sits below its ~2.7 V operating voltage and
        // this probe is expected to fail. A failure here does not block
        // init: the stage is not faulty, just not yet powered.
        if ina230::init(
            i2c,
            config.ina_address,
            config.ina_max_current,
            config.ina_shunt_microohm,
        )
        .await
        .is_err()
        {
            ubos_logging::warn!("BFM INA230 init failed (rail not up yet?)");
        }

        sic45x::init(i2c, &config.sic).await?;
        // IC_DEVICE_ID's NVM default is 0x0000 and catalog parts may
        // ship unprogrammed, so only a real value is reported; a read
        // failure leaves the model null without affecting the init
        // outcome.
        let mut model = ModelString::new();
        let identified = sic45x::read_device_id(i2c, config.sic.address)
            .await
            .filter(|&id| id != 0x0000 && id != 0xFFFF)
            .is_some_and(|id| write!(model, "SIC450 id={id:#06x}").is_ok());
        Ok(identified.then_some(model))
    }
}

/// The lock, the termination flag and the guarded state of a
/// [`BfmPsuDriver`], which owns it.
type BfmShared<I> = Shared<BfmDevice<I>>;

/// The driver of the BFM PSU, over the bus it reaches the power stage by.
pub struct BfmPsuDriver<I: I2c + 'static> {
    shared: BfmShared<I>,
}

impl<I: I2c + 'static> BfmPsuDriver<I> {
    fn new(i2c: I, config: BfmPsuConfig) -> Self {
        Self {
            shared: BfmShared::new(i2c, config),
        }
    }
}

impl<I: I2c + 'static> PsuDriver for BfmPsuDriver<I> {
    type BusError = I::Error;

    async fn enable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        sic45x::enable(i2c, &config.sic).await
    }

    async fn disable(&self) -> Result<(), Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        sic45x::disable(i2c, &config.sic).await
    }

    async fn set_voltage(&self, voltage: Voltage) -> Result<Voltage, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        sic45x::set_voltage(i2c, &config.sic, voltage).await
    }

    async fn read_input_power(&self) -> Result<Power, Error<I::Error>> {
        // This stage has no input-side power monitor: the only sensor,
        // INA230, sits on the output rail and is reported by
        // read_output_power. Report zero so callers leave input blank
        // instead of echoing the output reading under the wrong label.
        if self.shared.is_terminated() {
            return Err(Error::Terminated);
        }
        Ok(Power::from_mw(0))
    }

    async fn read_output_power(&self) -> Result<Power, Error<I::Error>> {
        // The INA230 measures the output (chip) rail directly and is the
        // accurate figure. The SIC's own READ_POUT is less accurate and
        // intentionally not reported.
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        ina230::read_power(i2c, config.ina_address, config.ina_max_current)
            .await
            .map_err(Error::Bus)
    }

    async fn read_output_voltage(&self) -> Result<Voltage, Error<I::Error>> {
        // See `sic45x::read_vout` for why this reads the SIC rather
        // than the INA230.
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        sic45x::read_vout(i2c, &config.sic).await
    }

    async fn read_secondary_voltage(&self) -> Option<Result<Voltage, Error<I::Error>>> {
        // Cross-checks the SIC's READ_VOUT against the INA230's bus
        // voltage on the same rail. The INA is powered from that rail, so
        // this errors until it comes up and the caller drops the series
        // for that tick.
        let mut psu = match self.shared.acquire().await {
            Ok(psu) => psu,
            Err(error) => return Some(Err(error)),
        };
        let (i2c, config) = psu.split();
        Some(
            ina230::read_bus_voltage(i2c, config.ina_address)
                .await
                .map_err(Error::Bus),
        )
    }

    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Psu
    }

    async fn read_status(&self) -> Result<crate::StatusFlags, Error<I::Error>> {
        let mut psu = self.shared.acquire().await?;
        let (i2c, config) = psu.split();
        sic45x::read_status(i2c, &config.sic).await
    }

    async fn model(&self) -> Option<ModelString> {
        self.shared.model().await
    }

    async fn terminate(&self) {
        if let Some(mut psu) = self.shared.terminate().await {
            let (i2c, config) = psu.split();
            let _ = sic45x::disable(i2c, &config.sic).await;
        }
    }
}
