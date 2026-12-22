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

//! The config of version 4, with the schema hash of its record and the
//! step from version 3.

use super::super::{Step, Versioned, schema_hash, v3};
use super::{
    ApiConfig, CoolingConfig, MAX_POOLS, MinerConfig, NetworkConfig, PoolEntry, ThermalConfig,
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
    const HASH: [u8; 8] = [0x80, 0x0D, 0xBF, 0x97, 0x28, 0x4D, 0xFD, 0x4F];
}

const _: () = assert!(
    u64::from_ne_bytes(schema_hash::<Config>()) == u64::from_ne_bytes(<Config as Versioned>::HASH),
    "The config schema is not the schema of version 4. Do the steps for a schema change in ubos/ubos-config/src/versions/mod.rs."
);

impl Step for v3::Config {
    type Next = Config;

    /// The statistic of the target is dropped, and the power target keeps
    /// its values under its new name.
    fn up(self, _defaults: &HashboardDefaults) -> Config {
        let v3::Config {
            pool,
            thermal,
            cooling,
            miner,
            api,
            network,
        } = self;
        Config {
            pool,
            thermal,
            cooling: cooling.into(),
            miner: miner.into(),
            api,
            network,
        }
    }

    /// The target takes the statistic of the hottest reading, and the power
    /// target keeps its values under its old name.
    fn down(next: &Config, _defaults: &HashboardDefaults) -> Self {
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
            thermal,
            cooling: cooling.into(),
            miner: miner.into(),
            api,
            network,
        }
    }
}
