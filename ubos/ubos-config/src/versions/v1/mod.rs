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

//! Version 1 of the config schema, the oldest that a build upgrades from.
//!
//! It defines every type of the schema, one file per domain of the
//! config. The capacities of its strings and lists are defined here as
//! well, because the schema hash does not cover them.

mod api;
mod config;
mod cooling;
mod miner;
mod mining;
mod network;
mod pool;
mod thermal;

pub use api::ApiConfig;
pub use config::Config;
pub use cooling::{ControlTarget, CoolingConfig, FanMode, PidConfig, Statistic};
pub use miner::{MinerConfig, Tuning};
pub use mining::{FrequencyVoltageTarget, PowerTarget};
pub use network::{DNS_SERVERS, HOSTNAME_MAX, NetworkConfig, NetworkMode};
pub use pool::{MAX_POOLS, NAME_CAPACITY, PoolEntry, ProtocolKind};
pub use thermal::{Source, TemperatureDescriptor, ThermalConfig};
