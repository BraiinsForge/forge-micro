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

//! Version 3 of the config schema, which reads an absent dangerous limit
//! as a limit that is off, and drops the values of the PID that nothing
//! reads: the gains and the smoothers. The fan floor, which is all that
//! the PID section then holds, moves up into the cooling section. It
//! also adds the switch that lets a machine mine with a chain that
//! failed, and the fan mode that takes the duty from the heat balance.

mod config;
mod cooling;
mod miner;
mod thermal;

pub use super::v2::{
    ApiConfig, DNS_SERVERS, FrequencyVoltageTarget, HOSTNAME_MAX, MAX_POOLS, NAME_CAPACITY,
    NetworkConfig, NetworkMode, PidTarget, PoolEntry, PowerTarget, ProtocolKind, Statistic, Tuning,
};
pub use config::Config;
pub use cooling::{CoolingConfig, FanMode};
pub use miner::MinerConfig;
pub use thermal::{Source, TemperatureDescriptor, ThermalConfig};
