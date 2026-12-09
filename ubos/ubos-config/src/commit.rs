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

//! The writes that the config task makes to the store and to the
//! watches, which the boot and the state machine of the preview share.

use ubos_logging::{info, warn};

use crate::storage::LOAD_BUFFER_SIZE;
use crate::{
    CONFIG_KEY, Config, DefaultTuning, HashboardDefaults, Runner, StagedConfig, Storage,
    encode_blob, versions,
};

#[cfg(all(test, feature = "std"))]
#[path = "tests/commit.rs"]
mod tests;

/// Store the record that the image an OTA staged reads, when that is an
/// older version than this build's.
///
/// The conversion runs without an await, so the task holds one config
/// across each suspend point. Only the encoded record waits for the
/// store.
pub(crate) async fn store_downgraded<S: Storage>(
    config: &Config,
    defaults: &HashboardDefaults,
    staged: StagedConfig,
    storage: &mut S,
) {
    let Some(version) = versions::downgrade_version(staged, versions::VERSIONS) else {
        info!("config: the new image gets the stored config as it is");
        return;
    };
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let Some(length) = (version.downgrade)(config, defaults, &mut buffer) else {
        warn!(
            "config: cannot encode the config of version {} for the new image",
            version.number
        );
        crate::events::config_downgrade_failed(versions::NEWEST_VERSION, version.number);
        return;
    };
    if storage.store(CONFIG_KEY, &buffer[..length]).await.is_err() {
        warn!(
            "config: cannot store the config of version {} for the new image",
            version.number
        );
        crate::events::config_downgrade_failed(versions::NEWEST_VERSION, version.number);
        return;
    }
    info!(
        "config: stored the config of version {} for the new image",
        version.number
    );
    crate::events::config_downgraded(versions::NEWEST_VERSION, version.number);
}

/// Persist, publish and bump the generation.
pub(crate) async fn apply_update<S: Storage>(runner: &Runner, new: &Config, storage: &mut S) {
    persist(new, storage).await;
    runner.publish(new.clone());
    let generation = runner.bump_generation();
    info!("config: applied update, generation {}", generation);
}

/// Persist and publish a network change without the generation bump: the
/// stratum client reconnects on its own when the socket drops.
pub(crate) async fn set_network<S: Storage>(runner: &Runner, config: &Config, storage: &mut S) {
    persist(config, storage).await;
    runner.publish(config.clone());
    info!("config: applied network update");
}

/// Persist and publish the defaults, and return them so a test drives
/// the real path.
pub(crate) async fn factory_reset<S: Storage>(
    runner: &Runner,
    storage: &mut S,
    defaults: &HashboardDefaults,
    default_tuning: DefaultTuning,
) -> Config {
    let config = Config::for_board(defaults, default_tuning);
    persist(&config, storage).await;
    runner.publish(config.clone());
    info!("config: factory reset to defaults");
    crate::events::factory_reset();
    config
}

/// Persist `config` and say whether it reached the store. A failure is
/// logged and swallowed: an in-memory update beats leaving mining stopped.
pub(crate) async fn persist<S: Storage>(config: &Config, storage: &mut S) -> bool {
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let Ok(length) = encode_blob(config, &mut buffer) else {
        warn!("config: encode failed, publishing in-memory only");
        crate::events::config_save_failed();
        return false;
    };
    if storage.store(CONFIG_KEY, &buffer[..length]).await.is_err() {
        warn!("config: store failed, publishing in-memory only");
        crate::events::config_save_failed();
        return false;
    }
    true
}
