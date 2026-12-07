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

//! The config of version 1, with the schema hash of its record.

use super::super::{Versioned, schema_hash};
use super::{
    ApiConfig, CoolingConfig, MAX_POOLS, MinerConfig, NetworkConfig, PoolEntry, ThermalConfig,
};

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
    const HASH: [u8; 8] = [0x16, 0x5E, 0xA7, 0x41, 0x7A, 0x5F, 0xBA, 0x6C];
}

const _: () = assert!(
    u64::from_ne_bytes(schema_hash::<Config>()) == u64::from_ne_bytes(<Config as Versioned>::HASH),
    "The config schema is not the schema of version 1. Do the steps for a schema change in ubos/ubos-config/src/versions/mod.rs."
);
