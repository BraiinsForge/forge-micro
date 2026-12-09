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

//! The config a boot starts on: the stored record, upgraded when an
//! older version wrote it, with the seed of the board written over it.

use ubos_logging::{info, warn};

use crate::commit::persist;
use crate::seed::Taken;
use crate::storage::{LOAD_BUFFER_SIZE, SEED_KEY, TAKEN_BUFFER_SIZE};
use crate::{
    CONFIG_KEY, Config, HashboardDefaults, LoadError, MiningBounds, MiningInfo, Seed, SeedFailure,
    Source, Storage, ThermalBounds, ThermalConfig, decode_blob, versions,
};

#[cfg(test)]
#[path = "tests/load.rs"]
mod tests;

#[cfg(all(test, feature = "std"))]
#[path = "tests/seed.rs"]
mod tests_seed;

/// The persisted [`Config`], or the defaults on any failure, with each
/// seed field whose fingerprint differs from the taken one written over
/// it. A key never written is a clean first boot and logs nothing. A
/// stored config this build cannot read takes every seed field and is
/// stored at once; an I/O error takes none, so a flash fault never writes.
pub(crate) async fn load_initial<S: Storage>(
    storage: &mut S,
    defaults: &HashboardDefaults,
    info: &'static MiningInfo,
    thermal_bounds: &ThermalBounds,
    seed: Option<&Seed>,
) -> Config {
    // The loaded record is scoped to the load and its upgrade, so the task
    // does not hold it across the seed writes.
    let (stored, lost) = {
        // The buffer is scoped to the load, so the task does not hold it
        // across the upgrade's store. An empty store reads as the defaults,
        // so `None` is a record this build cannot read.
        let loaded = {
            let mut buffer = [0u8; LOAD_BUFFER_SIZE];
            match storage.load(CONFIG_KEY, &mut buffer).await {
                Ok(Some(blob)) => decode_stored::<S::Error>(blob, defaults, info, thermal_bounds),
                Ok(None) => {
                    info!("config: no stored config, using defaults");
                    Some(Loaded::Live(Config::for_board(
                        defaults,
                        info.default_tuning,
                    )))
                }
                Err(_) => {
                    warn!("config: load failed, using defaults");
                    crate::events::config_unusable();
                    return Config::for_board(defaults, info.default_tuning);
                }
            }
        };
        // An upgraded record is stored again in this build's schema, so a
        // later build reads it after it drops the version that wrote it.
        // The store borrows the config, so the task holds one copy of it.
        if let Some(Loaded::Upgraded(config)) = &loaded {
            persist(config, storage).await;
        }
        let lost = loaded.is_none();
        (loaded.map(Loaded::into_config), lost)
    };
    let Some(seed) = seed else {
        return stored.unwrap_or_else(|| Config::for_board(defaults, info.default_tuning));
    };
    // The boot config is scoped to the merge, so the task holds one config
    // across the writes below rather than two. The merge moves `stored`
    // whole and never borrows it, because a borrowed local keeps its room
    // in the task until its scope ends.
    let (config, taken, store) = {
        let base = stored.unwrap_or_else(|| Config::for_board(defaults, info.default_tuning));
        let Some(taken) = load_taken(storage).await else {
            return base;
        };
        let from = if lost { Taken::default() } else { taken };
        let Some((config, taken)) = seeded(&base, from, seed, info.bounds, thermal_bounds) else {
            return base;
        };
        // A lost record is replaced even by a seed that matches the
        // defaults, so the next boot reads the config directly.
        let store = lost || config != base;
        (config, taken, store)
    };
    // The fingerprints are saved only once the config is stored, so a power
    // cut or a failed write between the two takes the seed again on the
    // next boot rather than losing it.
    if store {
        if !persist(&config, storage).await {
            crate::events::config_seed_failed(SeedFailure::Store);
            return config;
        }
        // A seed that left the config as it was changed nothing to record.
        crate::events::config_seeded();
    }
    persist_taken(&taken, storage).await;
    config
}

/// A config the boot loaded, in the live schema or upgraded to it.
///
/// The boot stores an upgraded record again, and only the decode knows
/// which path a record took, so it hands the answer on in the type.
enum Loaded {
    /// A config in the live schema: the defaults or a record of this build.
    Live(Config),
    /// A record that an older version stored, upgraded to the live schema.
    Upgraded(Config),
}

impl Loaded {
    /// The config in the live schema, whichever path it took, for the
    /// boot to merge the seed into once the upgrade is stored.
    fn into_config(self) -> Config {
        let (Self::Live(config) | Self::Upgraded(config)) = self;
        config
    }
}

/// The config in a stored `blob`, or `None` after a logged reason when
/// it does not decode or fails validation.
fn decode_stored<E>(
    blob: &[u8],
    defaults: &HashboardDefaults,
    info: &'static MiningInfo,
    thermal_bounds: &ThermalBounds,
) -> Option<Loaded> {
    let mut loaded = decode_record::<E>(blob, defaults)?;
    let (Loaded::Live(config) | Loaded::Upgraded(config)) = &mut loaded;
    // Firmware updates narrow the tuners and ranges a stored tuning
    // passed. Only the tuning is replaced then, so the operator keeps
    // the rest of their config.
    let stored = config.miner.tuning;
    if info.bounds.tuners.iter().any(|tuner| tuner.reads(&stored)) {
        config.miner.tuning = stored.clamped(info.bounds);
        if config.miner.tuning != stored {
            warn!("config: stored tuning outside the accepted ranges, clamped into them");
            crate::events::config_tuning_adjusted();
        }
    } else {
        warn!(
            "config: stored tuning selects a tuner this machine does not offer, using the default tuning"
        );
        crate::events::config_tuning_adjusted();
        config.miner.tuning = info.default_tuning.tuning(defaults);
    }
    // A firmware update can change the kinds of reading a machine
    // measures, and a threshold is kept only for a kind the machine reads.
    // Only the thresholds are replaced then, as the tuning is.
    let dangerous = config.thermal.dangerous;
    if (dangerous.chip.is_some() && !thermal_bounds.reads(Source::Chip))
        || (dangerous.hashboard.is_some() && !thermal_bounds.reads(Source::Hashboard))
    {
        warn!(
            "config: stored dangerous temperatures name a reading kind the machine does not measure, using the default ones"
        );
        crate::events::config_thermal_adjusted();
        let board = ThermalConfig::for_board(defaults);
        // A cooldown that is not below the highest limit fails the
        // validation, and a record that fails it loses every setting.
        let stored = config.thermal.cooldown_temp;
        let cooldown_temp = if board.dangerous.max().is_some_and(|max| stored < max) {
            stored
        } else {
            board.cooldown_temp
        };
        config.thermal = ThermalConfig {
            cooldown_temp,
            ..board
        };
    }
    // The target follows one kind, so a target of a kind the machine does
    // not read is replaced with the board's, as the thresholds are.
    if !thermal_bounds.reads(config.cooling.target.source) {
        warn!(
            "config: stored cooling target follows a reading kind the machine does not measure, using the default target"
        );
        crate::events::config_cooling_adjusted();
        config.cooling.target = defaults.cooling_target;
    }
    if config.validate(info.bounds, thermal_bounds).is_err() {
        warn!("config: stored config failed validation, using defaults");
        crate::events::config_unusable();
        return None;
    }
    info!("config: loaded from storage");
    Some(loaded)
}

/// The live config in a stored record, or `None` after a logged reason
/// when it does not decode: decoded directly when the record is in this
/// build's schema, and upgraded when an older version wrote it.
fn decode_record<E>(blob: &[u8], defaults: &HashboardDefaults) -> Option<Loaded> {
    let error = match decode_blob::<E>(blob) {
        Ok(config) => return Some(Loaded::Live(config)),
        Err(error) => error,
    };
    if let LoadError::SchemaMismatch { stored, .. } = error
        && let Some(version) = versions::older_version(stored, versions::VERSIONS)
    {
        return upgrade_record(version, &blob[stored.len()..], defaults).map(Loaded::Upgraded);
    }
    log_decode_error(&error);
    None
}

/// The live config in the `payload` of a record of `version`, or `None`
/// after a logged reason when the payload does not decode.
///
/// The upgrade decodes and converts without an await, so the task never
/// holds the old and the new config across a suspend point.
fn upgrade_record(
    version: &versions::Version,
    payload: &[u8],
    defaults: &HashboardDefaults,
) -> Option<Config> {
    let Some(config) = (version.upgrade)(payload, defaults) else {
        warn!(
            "config: the record of version {} does not decode, using defaults",
            version.number
        );
        crate::events::config_upgrade_failed(version.number, versions::NEWEST_VERSION);
        return None;
    };
    info!("config: upgraded the record of version {}", version.number);
    crate::events::config_upgraded(version.number, versions::NEWEST_VERSION);
    Some(config)
}

/// `base` with each field of the board's `seed` written over it whose
/// fingerprint differs from the one in `taken`, and the fingerprints
/// to save with it.
///
/// `None` when the seed has no new field, or when its result fails
/// validation. A rejected seed leaves its fingerprints unsaved, so the
/// next boot tries it again.
fn seeded(
    base: &Config,
    taken: Taken,
    seed: &Seed,
    bounds: &MiningBounds,
    thermal_bounds: &ThermalBounds,
) -> Option<(Config, Taken)> {
    let mut config = base.clone();
    let mut now_taken = taken;
    seed.apply(&mut config, &mut now_taken);
    if now_taken == taken {
        return None;
    }
    if config.validate(bounds, thermal_bounds).is_err() {
        warn!("config: the config with the seed is not valid, seed not used");
        crate::events::config_seed_failed(SeedFailure::Invalid);
        return None;
    }
    Some((config, now_taken))
}

/// The seed fingerprints the store last took, or `None` when the
/// record cannot be read, so a flash fault never writes the seed over
/// the config.
///
/// An absent record takes nothing, so every seed field is new. So is
/// every field of a record that does not decode, because the record is
/// written again only when a seed is taken.
async fn load_taken<S: Storage>(storage: &mut S) -> Option<Taken> {
    let mut buffer = [0u8; TAKEN_BUFFER_SIZE];
    let Ok(record) = storage.load(SEED_KEY, &mut buffer).await else {
        warn!("config: cannot read the seed record, seed not used");
        crate::events::config_seed_failed(SeedFailure::Read);
        return None;
    };
    let Some(record) = record else {
        return Some(Taken::default());
    };
    Some(postcard::from_bytes(record).unwrap_or_else(|_| {
        warn!("config: seed record is damaged, all seed fields apply again");
        Taken::default()
    }))
}

/// Persist the seed fingerprints the store took. A failure is logged
/// and swallowed, and the next boot takes the same fields again.
async fn persist_taken<S: Storage>(taken: &Taken, storage: &mut S) {
    let mut buffer = [0u8; TAKEN_BUFFER_SIZE];
    let Ok(record) = postcard::to_slice(taken, &mut buffer) else {
        warn!("config: cannot encode the seed record");
        crate::events::config_seed_failed(SeedFailure::Store);
        return;
    };
    if storage.store(SEED_KEY, record).await.is_err() {
        warn!("config: cannot store the seed record");
        crate::events::config_seed_failed(SeedFailure::Store);
    }
}

/// Log why a stored blob could not be decoded, and record an event for a
/// schema bump alone: an update caused it, and a damaged or an unreadable
/// record is the same loss to the operator.
#[allow(clippy::match_same_arms)]
fn log_decode_error<E>(error: &LoadError<E>) {
    match error {
        LoadError::SchemaMismatch { .. } => {
            warn!(
                "config: the stored config has a schema that this firmware cannot read, using defaults"
            );
            crate::events::config_version_unknown();
        }
        LoadError::Corrupt => {
            warn!("config: stored blob corrupt, using defaults");
            crate::events::config_unusable();
        }
        LoadError::Io(_) => {
            warn!("config: storage error decoding blob, using defaults");
            crate::events::config_unusable();
        }
    }
}
