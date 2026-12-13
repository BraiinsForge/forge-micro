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

//! The config of version 3, with the schema hash of its record and the
//! step from version 2.

use ubos_core::units::Temperature;

use super::super::{Step, Versioned, schema_hash, v2};
use super::{
    ApiConfig, CoolingConfig, MAX_POOLS, MinerConfig, NetworkConfig, PoolEntry,
    TemperatureDescriptor, ThermalConfig,
};
use crate::HashboardDefaults;

/// The whole stored configuration, one section for each consumer.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Config {
    /// Tried in order.
    pub pool: heapless::Vec<PoolEntry, MAX_POOLS>,
    /// The thresholds of the thermal monitor.
    pub thermal: ThermalConfig,
    /// The fan mode, its setpoint and its duties.
    pub cooling: CoolingConfig,
    /// The tuning of the hashboards.
    pub miner: MinerConfig,
    /// The credentials of the API.
    pub api: ApiConfig,
    /// The IP assignment and the hostname, read at boot before the
    /// network stack starts.
    pub network: NetworkConfig,
}

impl Versioned for Config {
    const HASH: [u8; 8] = [0x42, 0xC8, 0x2A, 0x5C, 0x6C, 0x65, 0x0B, 0xE4];
}

const _: () = assert!(
    u64::from_ne_bytes(schema_hash::<Config>()) == u64::from_ne_bytes(<Config as Versioned>::HASH),
    "The config schema is not the schema of version 3. Do the steps for a schema change in ubos/ubos-config/src/versions/mod.rs."
);

/// The values that a record of version 2 holds and version 3 lacks: the
/// gains and smoothers of the PID. Nothing reads them, so a firmware that
/// reads version 2 runs as it did.
const VERSION_2_P_GAIN: f64 = -5.0;
const VERSION_2_I_GAIN: f64 = -0.15;
const VERSION_2_D_GAIN: f64 = -100.0;
const VERSION_2_SMOOTHER_HALF_DECAY_SECS: u32 = 10;
const VERSION_2_INPUT_SMOOTHER_HALF_DECAY_SECS: u32 = 0;

/// How far below the highest limit `down` puts a cooldown that is not
/// below it, in millidegrees. Version 2 accepts any cooldown below that
/// limit.
const VERSION_2_COOLDOWN_GAP_MC: i32 = 1000;

/// How far below the limit of its kind `down` puts a setpoint that is not
/// below it, in millidegrees. Version 2 accepts any setpoint below the
/// limit.
const VERSION_2_TARGET_GAP_MC: i32 = 1000;

impl Step for v2::Config {
    type Next = Config;

    /// The unread PID fields are dropped, and the fan floor moves out of
    /// the PID section. An absent limit takes the limit of the board,
    /// because version 2 has no limit that is off: it holds no limit only
    /// for a kind that the machine did not read when it stored the record.
    /// The switch for a failed chain is off.
    fn up(self, defaults: &HashboardDefaults) -> Config {
        let v2::Config {
            pool,
            thermal,
            cooling,
            miner,
            api,
            network,
        } = self;
        Config {
            pool,
            thermal: ThermalConfig {
                dangerous: TemperatureDescriptor {
                    chip: thermal.dangerous.chip.or(defaults.dangerous.chip),
                    hashboard: thermal.dangerous.hashboard.or(defaults.dangerous.hashboard),
                },
                cooldown_temp: thermal.cooldown_temp,
            },
            cooling: CoolingConfig {
                mode: cooling.mode.into(),
                target: cooling.target,
                fixed_fan_pwm: cooling.fixed_fan_pwm,
                min_fan_pwm: cooling.pid.min_fan_pwm,
            },
            miner: miner.into(),
            api,
            network,
        }
    }

    /// A limit that is off takes the limit of the board, because version 2
    /// reads an absent limit as a kind that the machine does not read and
    /// then replaces both limits. The hashboard limit, the cooldown and
    /// the setpoint are lowered to what version 2 accepts, because a
    /// firmware that refuses the record boots on its defaults.
    /// The switch for a failed chain is dropped.
    fn down(next: &Config, defaults: &HashboardDefaults) -> Self {
        let Config {
            pool,
            thermal,
            cooling,
            miner,
            api,
            network,
        } = next.clone();
        let mut dangerous = TemperatureDescriptor {
            chip: thermal.dangerous.chip.or(defaults.dangerous.chip),
            hashboard: thermal.dangerous.hashboard.or(defaults.dangerous.hashboard),
        };
        if let Some(chip) = dangerous.chip {
            dangerous.hashboard = dangerous.hashboard.map(|hashboard| hashboard.min(chip));
        }
        // The lowered hashboard limit can leave the cooldown at or above
        // both limits.
        let mut cooldown_temp = thermal.cooldown_temp;
        if let Some(highest) = dangerous.chip.max(dangerous.hashboard)
            && cooldown_temp >= highest
        {
            cooldown_temp =
                Temperature::from_millicelsius(highest.millicelsius() - VERSION_2_COOLDOWN_GAP_MC);
        }
        let mut target = cooling.target;
        if let Some(limit) = dangerous.temp(target.source)
            && target.temp >= limit
        {
            target.temp =
                Temperature::from_millicelsius(limit.millicelsius() - VERSION_2_TARGET_GAP_MC);
        }
        Self {
            pool,
            thermal: v2::ThermalConfig {
                dangerous,
                cooldown_temp,
            },
            cooling: v2::CoolingConfig {
                mode: cooling.mode.into(),
                target,
                fixed_fan_pwm: cooling.fixed_fan_pwm,
                pid: v2::PidConfig {
                    min_fan_pwm: cooling.min_fan_pwm,
                    p_gain: VERSION_2_P_GAIN,
                    i_gain: VERSION_2_I_GAIN,
                    d_gain: VERSION_2_D_GAIN,
                    smoother_half_decay_secs: VERSION_2_SMOOTHER_HALF_DECAY_SECS,
                    input_smoother_half_decay_secs: VERSION_2_INPUT_SMOOTHER_HALF_DECAY_SECS,
                },
            },
            miner: miner.into(),
            api,
            network,
        }
    }
}
