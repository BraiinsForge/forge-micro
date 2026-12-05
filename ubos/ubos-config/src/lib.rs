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

//! Mining firmware configuration schema and distribution handle.
//!
//! Defines the [`Config`] type that carries all runtime-tunable
//! parameters and the [`Handle`] consumers use to read the current
//! config and wait for changes.
//!
//! Firmware spawns [`run`], which publishes one config at boot: the
//! stored one, or on a first boot [`Config::for_board`], with each field
//! of the board's [`Seed`] written over it whose source changed since
//! the store last took it. It then drains the command channel forever.
//! On each [`Message::Update`] it persists the new value and publishes
//! it to every [`Handle`].

#![cfg_attr(not(feature = "std"), no_std)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

pub mod api;
pub mod board;
mod commit;
mod config;
pub mod cooling;
pub mod fee;
#[cfg(feature = "std")]
pub mod file_storage;
pub mod flash_storage;
mod handle;
mod load;
mod message;
pub mod miner;
pub mod mining;
pub mod network;
pub mod pool;
mod preview;
pub mod pubkey;
mod run;
pub mod seed;
pub mod storage;
pub mod sync_flash;
pub mod thermal;
mod update;
mod versions;

#[cfg(test)]
#[path = "tests/fixture.rs"]
mod tests_fixture;

#[cfg(all(test, feature = "defmt"))]
#[path = "tests/logger.rs"]
mod tests_logger;

#[cfg(test)]
#[path = "tests/memory.rs"]
mod tests_memory;

#[cfg(test)]
#[path = "tests/storage.rs"]
mod tests_storage;

#[cfg(test)]
#[path = "tests/versions.rs"]
mod tests_versions;

#[cfg(all(test, feature = "schema"))]
#[path = "tests/schema.rs"]
mod tests_schema;

pub use api::ApiConfig;
pub use board::HashboardDefaults;
pub use cooling::{
    BOUNDS as COOLING_BOUNDS, CoolingBounds, CoolingConfig, CoolingInfo, FanMode,
    INFO as COOLING_INFO, PidConfig, PidTarget, Statistic,
};
pub use fee::{
    FEE_DEN, FeePool, FeeSlot, FeeWorker, Fixed, MAX_FEE_PERMILLE, MIN_FEE_SLOTS, REPAY_SPACING,
    UNREGISTERED,
};
#[cfg(feature = "std")]
pub use file_storage::FileStorage;
pub use flash_storage::FlashStorage;
pub use handle::{ConfigSubscription, GenerationSubscription, Handle, NetworkSubscription, Runner};
pub use message::Message;
pub use miner::{MinerConfig, Tuning};
pub use mining::{
    DefaultTuning, FrequencyVoltageTarget, MiningBounds, MiningInfo, PowerTarget, TunerInfo,
    bounds, mining_info,
};
pub use network::{NetworkConfig, NetworkMode};
pub use pool::{
    DEFAULT_POOL_HOST, DEFAULT_POOL_PORT, DEFAULT_POOL_SV2_PUBKEY, DEFAULT_POOL_USER, DEVFEE,
    MAX_POOL_WEIGHT, NAME_CAPACITY, POOL_SLOTS, PoolEntry, ProtocolKind,
};
pub use run::run;
pub use seed::{Seed, SeedFailure, SeedField};
pub use storage::{CONFIG_KEY, LoadError, Storage, decode_blob, encode_blob};
pub use sync_flash::SyncFlash;
pub use thermal::{
    BOUNDS as THERMAL_BOUNDS, INFO as THERMAL_INFO, Source, TemperatureDescriptor, ThermalBounds,
    ThermalConfig, ThermalInfo, thermal_info,
};
pub use update::{ConfigUpdate, CoolingUpdate};
pub use versions::live::Config;
pub use versions::{MIN_SCHEMA_PREFIX_LEN, SchemaPrefix, StagedConfig};

use ubos_core::units::{Efficiency, Frequency, Power, Voltage};

ubos_events::events! {
    tuning_changed_fixed(frequency: Frequency, voltage: Voltage) info = "Configuration changed: {} MHz, {} V",
    tuning_changed_power(power: Power, efficiency: Efficiency)  info = "Configuration changed: {} W, {} J/TH",
    config_pool_changed()                                info = "Pool list changed",
    config_cooling_changed()                             info = "Cooling config changed",
    config_thermal_changed()                             info = "Thermal config changed",
    config_credentials_changed()                         info = "Login credentials changed",
    config_save_failed()                                 error = "Cannot save the config, it is not kept after a reboot",
    config_change_dropped()                              warn = "A config change is dropped while an update installs",
    factory_reset()                                      warn = "Factory reset to defaults",
    network_previewed()                                  info = "Network config previewed, waiting for the confirm",
    network_applied()                                    info = "Network config applied",
    network_reverted()                                   warn = "Network config reverted",
    config_upgraded(from: u16, to: u16)                  info = "Configuration upgraded from version {} to version {}",
    config_upgrade_failed(from: u16, to: u16)            warn = "Cannot upgrade the configuration from version {} to version {}, defaults in use",
    config_version_unknown()                             warn = "Stored configuration has an unknown version, defaults in use",
    config_unusable()                                    warn = "Cannot use the stored configuration, defaults in use",
    config_tuning_adjusted()                             warn = "Stored tuning does not fit this firmware and is adjusted",
    config_thermal_adjusted()                            warn = "Stored dangerous temperatures do not fit this machine and are replaced",
    config_cooling_adjusted()                            warn = "Stored cooling target does not fit this machine and is replaced",
    config_seeded()                                      info = "Config set from the settings of the replaced firmware",
    config_seed_failed(cause: SeedFailure)               warn = "Config not set from the replaced firmware: {}",
    config_downgraded(from: u16, to: u16)                info = "Configuration converted from version {} to version {} for the update",
    config_downgrade_failed(from: u16, to: u16)           warn = "Cannot convert the configuration from version {} to version {} for the update",
}
