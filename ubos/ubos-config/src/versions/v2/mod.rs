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

//! Version 2 of the config schema, which drops the sample interval of
//! thermal.
//!
//! Thermal samples on a constant, so the stored interval had nothing to
//! set. Only the thermal domain changed, and the rest is version 1.

mod thermal;

pub use super::v1::{
    ApiConfig, CoolingConfig, DNS_SERVERS, FanMode, FrequencyVoltageTarget, HOSTNAME_MAX,
    MAX_POOLS, MinerConfig, NAME_CAPACITY, NetworkConfig, NetworkMode, PidConfig, PidTarget,
    PoolEntry, PowerTarget, ProtocolKind, Statistic, Tuning,
};
pub use thermal::{Source, TemperatureDescriptor, ThermalConfig};

use super::{Step, Versioned, schema_hash, v1};

#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Config {
    /// Tried in order.
    pub pool: heapless::Vec<PoolEntry, MAX_POOLS>,
    pub thermal: ThermalConfig,
    pub cooling: CoolingConfig,
    pub miner: MinerConfig,
    pub api: ApiConfig,
    pub network: NetworkConfig,
}

impl Versioned for Config {
    const HASH: [u8; 8] = [0x6A, 0xD8, 0xF2, 0x72, 0x6C, 0x25, 0x27, 0x39];
}

const _: () = assert!(
    u64::from_ne_bytes(schema_hash::<Config>()) == u64::from_ne_bytes(<Config as Versioned>::HASH),
    "The config schema is not the schema of version 2. Do the steps for a schema change in ubos/ubos-config/src/versions/mod.rs."
);

/// The sample interval that a record of version 1 holds. Thermal samples
/// on one interval of 1 s, so a firmware that reads version 1 runs as it
/// did.
const VERSION_1_SAMPLE_INTERVAL_MS: u32 = 1000;

impl Step for v1::Config {
    type Next = Config;

    /// A stored interval other than 1 s is dropped, and thermal runs at 1 s.
    fn up(self) -> Config {
        let v1::Config {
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
                dangerous: thermal.dangerous,
                cooldown_temp: thermal.cooldown_temp,
            },
            cooling,
            miner,
            api,
            network,
        }
    }

    fn down(next: &Config) -> Self {
        let Config {
            pool,
            thermal,
            cooling,
            miner,
            api,
            network,
        } = next.clone();
        Self {
            pool,
            thermal: v1::ThermalConfig {
                sample_interval_ms: VERSION_1_SAMPLE_INTERVAL_MS,
                dangerous: thermal.dangerous,
                cooldown_temp: thermal.cooldown_temp,
            },
            cooling,
            miner,
            api,
            network,
        }
    }
}
