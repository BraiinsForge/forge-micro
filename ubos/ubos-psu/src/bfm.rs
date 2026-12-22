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

use core::convert::Infallible;
use core::fmt::Write as _;
use core::range::RangeInclusive;

use embedded_hal::digital::OutputPin;
use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::{Current, Power, Temperature, Voltage};

use crate::bus::{Bounded, Timed};
use crate::init::InitGate;
use crate::sic45x::{LoopScale, Sic45xConfig};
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
    wall_power_range: None,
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

impl<I: I2c + 'static, EN: OutputPin<Error = Infallible>> PsuBuilder<(I, EN)> for BfmPsu {
    type Driver = BfmPsuDriver<I, EN>;

    /// The `SIC_EN` pin arrives driven low.
    fn build(self, descriptor: &PsuDescriptor<Self>, (i2c, sic_en): (I, EN)) -> Self::Driver {
        BfmPsuDriver::new(i2c, sic_en, hashnode_config(descriptor.voltage))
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

/// The driver of the BFM PSU, over the bus it reaches the power stage by
/// and the pin that switches its rail.
pub struct BfmPsuDriver<I: I2c + 'static, EN: OutputPin<Error = Infallible>> {
    i2c: Bounded<I>,
    /// The one switch of the rail, because the converter rejects the
    /// `PMBus` `OPERATION` register.
    sic_en: EN,
    config: BfmPsuConfig,
    init: InitGate,
    /// The model that the init identified, or `None` before a successful
    /// init and for a part that names none.
    model: Option<ModelString>,
}

impl<I: I2c + 'static, EN: OutputPin<Error = Infallible>> BfmPsuDriver<I, EN> {
    fn new(i2c: I, sic_en: EN, config: BfmPsuConfig) -> Self {
        Self {
            i2c: Bounded::new(i2c),
            sic_en,
            config,
            init: InitGate::new(),
            model: None,
        }
    }

    /// Bring the power stage up on the first call: the INA230 monitor,
    /// then the `SIC45x` converter.
    async fn ready(&mut self) -> Result<(), Error<Timed<I::Error>>> {
        let Self {
            i2c,
            config,
            init,
            model,
            ..
        } = self;
        init.ensure(async {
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
            let mut name = ModelString::new();
            let identified = sic45x::read_device_id(i2c, config.sic.address)
                .await
                .filter(|&id| id != 0x0000 && id != 0xFFFF)
                .is_some_and(|id| write!(name, "SIC450 id={id:#06x}").is_ok());
            *model = identified.then_some(name);
            Ok(())
        })
        .await
    }
}

impl<I: I2c + 'static, EN: OutputPin<Error = Infallible>> PsuDriver for BfmPsuDriver<I, EN> {
    type BusError = Timed<I::Error>;

    /// Program the protection limits, then raise `SIC_EN`. A failed init
    /// leaves the pin low.
    async fn enable(&mut self) -> Result<(), Error<Self::BusError>> {
        self.ready().await?;
        let _ = self.sic_en.set_high();
        Ok(())
    }

    /// Drop `SIC_EN`, with no bus traffic, so the rail goes down whatever
    /// the bus does.
    async fn disable(&mut self) -> Result<(), Error<Self::BusError>> {
        let _ = self.sic_en.set_low();
        Ok(())
    }

    async fn set_voltage(&mut self, voltage: Voltage) -> Result<Voltage, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        sic45x::set_voltage(i2c, &config.sic, voltage).await
    }

    async fn read_wall_power(&mut self) -> Result<Power, Error<Self::BusError>> {
        // This stage has no input-side power monitor: the only sensor,
        // INA230, sits on the output rail and is reported by
        // read_rail_power. Report zero so callers leave input blank
        // instead of echoing the output reading under the wrong label.
        Ok(Power::from_mw(0))
    }

    async fn read_rail_power(&mut self) -> Result<Power, Error<Self::BusError>> {
        // The INA230 measures the output (chip) rail directly and is the
        // accurate figure. The SIC's own READ_POUT is less accurate and
        // intentionally not reported.
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        ina230::read_power(i2c, config.ina_address, config.ina_max_current)
            .await
            .map_err(Error::Bus)
    }

    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<Self::BusError>> {
        // See `sic45x::read_vout` for why this reads the SIC rather
        // than the INA230.
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        sic45x::read_vout(i2c, &config.sic).await
    }

    async fn read_secondary_voltage(&mut self) -> Option<Result<Voltage, Error<Self::BusError>>> {
        // Cross-checks the SIC's READ_VOUT against the INA230's bus
        // voltage on the same rail. The INA is powered from that rail, so
        // this errors until it comes up and the caller drops the series
        // for that tick.
        if let Err(error) = self.ready().await {
            return Some(Err(error));
        }
        Some(
            ina230::read_bus_voltage(&mut self.i2c, self.config.ina_address)
                .await
                .map_err(Error::Bus),
        )
    }

    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Psu
    }

    async fn read_status(&mut self) -> Result<crate::StatusFlags, Error<Self::BusError>> {
        self.ready().await?;
        let Self { i2c, config, .. } = self;
        sic45x::read_status(i2c, &config.sic).await
    }

    fn model(&self) -> Option<ModelString> {
        self.model.clone()
    }
}
