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

//! Tests for the config a boot loads from the store.
//!
//! These drive [`super::load_initial`] directly, the same function
//! [`crate::run`] opens with, against the store in memory, so they run
//! on every feature set of the crate. The store has no suspend points,
//! so `embassy_futures::block_on` resolves each future on the first
//! poll.

extern crate std;

use std::vec::Vec;

use embassy_futures::block_on;
use rusty_fork::rusty_fork_test;
use ubos_core::units::{Efficiency, Frequency, Power, Temperature, Voltage};
use ubos_events::{const_fnv1a, test_util};

use super::load_initial;
use crate::storage::LOAD_BUFFER_SIZE;
use crate::storage::{SEED_KEY, encode_record};
use crate::tests_fixture::{
    BOTH_THERMAL_BOUNDS, BOUNDS, DEFAULTS, FIXED_ONLY_BOUNDS, INFO, THERMAL_BOUNDS, default_config,
    info,
};
use crate::tests_memory::{Fault, Memory};
use crate::{
    ApiConfig, CONFIG_KEY, Config, DefaultTuning, FrequencyVoltageTarget, MiningInfo, NetworkMode,
    PowerTarget, Seed, SeedFailure, SeedField, Source, TemperatureDescriptor, Tuning, decode_blob,
    encode_blob,
};

/// The mining metadata of a machine with a fixed tuner alone.
static FIXED_ONLY_INFO: MiningInfo = info(&FIXED_ONLY_BOUNDS);

/// A schema hash that no build reads.
const UNREADABLE: [u8; 8] = [0xA5; 8];

/// The fingerprint of the source of every field of [`seed`].
const SOURCE: u32 = 0x1111_1111;

/// The config the board starts on when the store gives it none.
fn defaults() -> Config {
    default_config()
}

/// An API login for `username` that differs from the board default.
fn login(username: &str) -> ApiConfig {
    ApiConfig {
        username: username.try_into().expect("BUG: test username too long"),
        password: "recovered".try_into().expect("BUG: test password too long"),
    }
}

/// A static network mode on `address`.
fn static_mode(address: [u8; 4]) -> NetworkMode {
    NetworkMode::Static {
        address,
        prefix_len: 24,
        gateway: [192, 168, 1, 1],
        dns: heapless::Vec::new(),
    }
}

/// A config an operator saved: a pool, a network, a login, a tuning and
/// a thermal limit that all differ from the board defaults, so a boot
/// that falls back to a default in any of them fails the comparison.
fn operator() -> Config {
    let mut config = defaults();
    let pool = &mut config.pool[0];
    pool.host = "pool.example.com"
        .try_into()
        .expect("BUG: test host too long");
    pool.port = 4444;
    pool.user = "operator.worker"
        .try_into()
        .expect("BUG: test user too long");
    config.network.mode = static_mode([192, 168, 1, 77]);
    config.api = login("operator");
    config.miner.tuning = Tuning::Fixed(FrequencyVoltageTarget {
        frequency: *BOUNDS.frequency.start(),
        voltage: Voltage::from_mv(1_200),
    });
    config.thermal.dangerous = TemperatureDescriptor {
        chip: None,
        hashboard: Some(Temperature::from_celsius(80)),
    };
    config
}

/// A seed that fills the API login and the network mode.
fn seed() -> Seed {
    Seed {
        api: Some(SeedField {
            value: login("seeded"),
            fingerprint: SOURCE,
        }),
        network_mode: Some(SeedField {
            value: static_mode([192, 168, 1, 10]),
            fingerprint: SOURCE,
        }),
        ..Seed::default()
    }
}

/// `base` with the fields of [`seed`] written over it.
fn seeded(base: Config) -> Config {
    let mut config = base;
    config.api = login("seeded");
    config.network.mode = static_mode([192, 168, 1, 10]);
    config
}

/// A store that holds `config` as an operator's save over the API
/// leaves it.
fn store_with(config: &Config) -> Memory {
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length = encode_blob(config, &mut buffer).expect("BUG: encode_blob failed in test");
    store_with_record(&buffer[..length])
}

/// A store that holds `record` under the config key.
fn store_with_record(record: &[u8]) -> Memory {
    let mut storage = Memory::default();
    storage.records.insert(CONFIG_KEY, record.to_vec());
    storage
}

/// The config the store holds, or `None` when it holds none.
fn stored(storage: &Memory) -> Option<Config> {
    let record = storage.records.get(&CONFIG_KEY)?;
    Some(decode_blob::<Fault>(record).expect("BUG: the stored record must decode"))
}

/// Boot on `storage` against `info` with `seed`, and return the config
/// the boot publishes.
fn boot(storage: &mut Memory, info: &'static MiningInfo, seed: Option<&Seed>) -> Config {
    block_on(load_initial(
        storage,
        &DEFAULTS,
        info,
        &THERMAL_BOUNDS,
        seed,
    ))
}

// The config an operator saved boots as saved, with its pool, network,
// login, tuning and thermal limit, and the boot writes nothing.
#[test]
fn stored_config_boots_as_the_operator_saved_it() {
    let mut storage = store_with(&operator());

    assert_eq!(boot(&mut storage, &INFO, None), operator());
    assert_eq!(storage.writes, 0, "a config that loads is not written");
    assert_ne!(
        operator(),
        defaults(),
        "the fixture must differ from the defaults"
    );
}

// A config read that fails boots on the defaults and writes nothing,
// with or without a seed, so a flash fault never replaces the record
// the operator saved.
#[test]
fn failed_config_read_boots_on_the_defaults_and_keeps_the_record() {
    let mut storage = store_with(&operator());
    storage.unreadable = Some(CONFIG_KEY);

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), defaults());
    assert_eq!(storage.writes, 0, "a failed read writes nothing");
    assert_eq!(stored(&storage), Some(operator()));
}

// A seed record read that fails boots on the stored config without the
// seed and writes nothing, so a flash fault never writes the seed over
// the operator's settings.
#[test]
fn failed_seed_record_read_boots_on_the_stored_config() {
    let mut storage = store_with(&operator());
    storage.unreadable = Some(SEED_KEY);

    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), operator());
    assert_eq!(storage.writes, 0, "a failed read writes nothing");
}

// A record whose payload is cut short, as a power cut in a write leaves
// it, boots on the defaults, and the boot writes nothing on a board
// with no seed.
#[test]
fn truncated_record_boots_on_the_defaults() {
    let whole = store_with(&operator()).records[&CONFIG_KEY].clone();
    let mut storage = store_with_record(&whole[..whole.len() - 1]);

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(storage.writes, 0, "the defaults are not persisted");
}

// A record shorter than a schema hash boots on the defaults.
#[test]
fn record_shorter_than_its_hash_boots_on_the_defaults() {
    let mut storage = store_with_record(&Config::SCHEMA_HASH[..7]);

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(storage.writes, 0, "the defaults are not persisted");
}

// A record behind a schema hash that no version of the list has boots
// on the defaults.
#[test]
fn record_of_an_unknown_schema_boots_on_the_defaults() {
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length = encode_record(UNREADABLE, &operator(), &mut buffer)
        .expect("BUG: encode_record failed in test");
    let mut storage = store_with_record(&buffer[..length]);

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(storage.writes, 0, "the defaults are not persisted");
}

// A stored config that decodes and fails validation boots on the
// defaults as a whole, so no part of a config the firmware rejects
// reaches the miner.
#[test]
fn stored_config_that_fails_validation_boots_on_the_defaults() {
    let mut invalid = operator();
    invalid.api = login("");
    assert!(invalid.validate(INFO.bounds, &THERMAL_BOUNDS).is_err());
    let mut storage = store_with(&invalid);

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(storage.writes, 0, "the defaults are not persisted");
}

// A stored tuning above a range is clamped into it at boot, and the
// rest of the stored config survives.
#[test]
fn stored_tuning_outside_a_range_is_clamped_and_the_rest_kept() {
    let frequency = BOUNDS.frequency.clone();
    let mut saved = operator();
    saved.miner.tuning = Tuning::Fixed(FrequencyVoltageTarget {
        frequency: Frequency::from_khz(frequency.end().khz() + 1),
        voltage: Voltage::from_mv(1_200),
    });
    let mut storage = store_with(&saved);

    let mut expected = saved;
    expected.miner.tuning = Tuning::Fixed(FrequencyVoltageTarget {
        frequency: *frequency.end(),
        voltage: Voltage::from_mv(1_200),
    });
    assert_eq!(boot(&mut storage, &INFO, None), expected);
}

// A stored tuning that no tuner of the machine reads is replaced by the
// default tuning at boot, and the rest of the stored config survives.
#[test]
fn stored_tuning_of_an_unoffered_tuner_takes_the_default_tuning() {
    let mut saved = operator();
    saved.miner.tuning = Tuning::Power(PowerTarget {
        input_power: Power::from_mw(44_000),
        efficiency: Efficiency::from_mj_per_th(
            core::num::NonZeroU32::new(40_000).expect("nonzero"),
        ),
    });
    let mut storage = store_with(&saved);

    let mut expected = saved;
    expected.miner.tuning = DefaultTuning::Fixed.tuning(&DEFAULTS);
    assert_eq!(boot(&mut storage, &FIXED_ONLY_INFO, None), expected);
}

// Stored dangerous temperatures that name a reading kind the machine does
// not measure take the machine's own, and the rest of the stored config
// survives.
#[test]
fn stored_thresholds_of_an_unread_kind_take_the_machine_ones() {
    let mut saved = operator();
    saved.thermal.dangerous = TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(110)),
        hashboard: Some(Temperature::from_celsius(80)),
    };
    saved.thermal.cooldown_temp = Temperature::from_celsius(50);
    assert_ne!(
        saved.thermal.cooldown_temp,
        defaults().thermal.cooldown_temp
    );
    let mut storage = store_with(&saved);

    let mut expected = saved;
    expected.thermal.dangerous = DEFAULTS.dangerous;
    assert_eq!(boot(&mut storage, &INFO, None), expected);
}

// The stored cooldown is not below the limits of the machine, so it
// goes with the thresholds, and the rest of the stored config survives.
#[test]
fn stored_cooldown_above_the_machine_thresholds_takes_the_default() {
    let mut saved = operator();
    saved.thermal.dangerous = TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(110)),
        hashboard: Some(Temperature::from_celsius(100)),
    };
    saved.thermal.cooldown_temp = Temperature::from_celsius(90);
    let mut storage = store_with(&saved);

    let mut expected = saved;
    expected.thermal = defaults().thermal;
    assert_eq!(boot(&mut storage, &INFO, None), expected);
}

// A stored limit that is absent for a kind that the machine reads is a
// limit that the operator turned off, so it stays off.
#[test]
fn stored_limit_that_is_off_stays_off() {
    let mut saved = operator();
    saved.thermal.dangerous = TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(110)),
        hashboard: None,
    };
    let mut storage = store_with(&saved);

    let booted = block_on(load_initial(
        &mut storage,
        &DEFAULTS,
        &INFO,
        &BOTH_THERMAL_BOUNDS,
        None,
    ));
    assert_eq!(booted, saved);
}

// A stored cooling target that follows a reading kind the machine does
// not measure takes the board's target, so the fan loop never follows
// a reading that does not exist, and the rest of the stored config
// survives.
#[test]
fn stored_cooling_target_of_an_unread_kind_takes_the_board_target() {
    let mut saved = operator();
    saved.cooling.target.source = Source::Chip;
    assert_ne!(saved.cooling.target, DEFAULTS.cooling_target);
    let mut storage = store_with(&saved);

    let mut expected = saved;
    expected.cooling.target = DEFAULTS.cooling_target;
    assert_eq!(boot(&mut storage, &INFO, None), expected);
}

/// The code and the first argument byte of each event recorded so far.
fn events() -> Vec<(u32, u8)> {
    test_util::records_after(0)
        .iter()
        .map(|record| (record.code, record.args[0]))
        .collect()
}

rusty_fork_test! {
    // The seed event comes once for the boot, whatever number of fields
    // it set.
    #[test]
    fn a_seed_that_applies_records_one_event() {
        test_util::install();
        let mut storage = store_with(&operator());

        boot(&mut storage, &INFO, Some(&seed()));

        assert_eq!(test_util::codes_after(0), [const_fnv1a("config_seeded")]);
    }

    #[test]
    fn a_seed_that_changes_nothing_records_no_event() {
        test_util::install();
        let mut storage = store_with(&seeded(operator()));

        boot(&mut storage, &INFO, Some(&seed()));

        assert_eq!(test_util::codes_after(0), Vec::<u32>::new());
    }

    #[test]
    fn a_seed_that_fails_validation_records_its_cause() {
        test_util::install();
        let mut storage = store_with(&operator());
        let invalid = Seed {
            api: Some(SeedField { value: login(""), fingerprint: SOURCE }),
            ..Seed::default()
        };

        boot(&mut storage, &INFO, Some(&invalid));

        assert_eq!(
            events(),
            [(const_fnv1a("config_seed_failed"), SeedFailure::Invalid as u8)]
        );
    }

    #[test]
    fn an_unreadable_seed_record_records_its_cause() {
        test_util::install();
        let mut storage = store_with(&operator());
        storage.unreadable = Some(SEED_KEY);

        boot(&mut storage, &INFO, Some(&seed()));

        assert_eq!(
            events(),
            [(const_fnv1a("config_seed_failed"), SeedFailure::Read as u8)]
        );
    }

    #[test]
    fn a_seed_record_that_does_not_store_records_its_cause() {
        test_util::install();
        let mut storage = store_with(&operator());
        storage.unwritable = Some(SEED_KEY);

        boot(&mut storage, &INFO, Some(&seed()));

        assert_eq!(
            events(),
            [
                (const_fnv1a("config_seeded"), 0),
                (const_fnv1a("config_seed_failed"), SeedFailure::Store as u8),
            ]
        );
    }

    #[test]
    fn a_seed_that_does_not_store_records_no_seed() {
        test_util::install();
        let mut storage = Memory {
            unwritable: Some(CONFIG_KEY),
            ..Memory::default()
        };

        boot(&mut storage, &INFO, Some(&seed()));

        assert_eq!(
            events(),
            [
                (const_fnv1a("config_save_failed"), 0),
                (const_fnv1a("config_seed_failed"), SeedFailure::Store as u8),
            ]
        );
    }

    // The operator reads the event to learn that a value of the stored
    // config is not the one in use.
    #[test]
    fn replaced_thresholds_record_their_event() {
        test_util::install();
        let mut saved = operator();
        saved.thermal.dangerous = TemperatureDescriptor {
            chip: Some(Temperature::from_celsius(110)),
            hashboard: Some(Temperature::from_celsius(80)),
        };
        let mut storage = store_with(&saved);

        boot(&mut storage, &INFO, None);

        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("config_thermal_adjusted")]
        );
    }

    #[test]
    fn replaced_cooling_target_records_its_event() {
        test_util::install();
        let mut saved = operator();
        saved.cooling.target.source = Source::Chip;
        let mut storage = store_with(&saved);

        boot(&mut storage, &INFO, None);

        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("config_cooling_adjusted")]
        );
    }
}

// An empty store boots on the board defaults and stays empty.
#[test]
fn empty_store_boots_on_the_defaults_and_stays_empty() {
    let mut storage = Memory::default();

    assert_eq!(boot(&mut storage, &INFO, None), defaults());
    assert_eq!(storage.writes, 0, "the defaults are not persisted");
}

// A stored config with no seed record takes every seed field once and
// keeps its other settings, and a later boot with the same seed keeps
// what the operator changed since.
#[test]
fn seed_is_taken_once_over_the_stored_config() {
    let mut storage = store_with(&operator());

    let taken = boot(&mut storage, &INFO, Some(&seed()));
    assert_eq!(taken, seeded(operator()));
    assert_eq!(stored(&storage), Some(seeded(operator())));

    let mut edited = seeded(operator());
    edited.api = login("edited");
    storage
        .records
        .insert(CONFIG_KEY, store_with(&edited).records[&CONFIG_KEY].clone());
    storage.writes = 0;
    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), edited);
    assert_eq!(storage.writes, 0, "an unchanged seed writes nothing");
}

// A record this build cannot read takes every seed field over the
// defaults, though the store took each of them before, and the result
// replaces the record so the next boot reads it directly.
#[test]
fn unreadable_record_takes_every_seed_field_over_the_defaults() {
    let mut storage = Memory::default();
    boot(&mut storage, &INFO, Some(&seed()));
    let whole = store_with(&operator()).records[&CONFIG_KEY].clone();
    storage
        .records
        .insert(CONFIG_KEY, whole[..whole.len() - 1].to_vec());

    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), seeded(defaults()));
    assert_eq!(stored(&storage), Some(seeded(defaults())));
}

// A seed record that does not decode makes every seed field apply
// again, because the damaged record names no field as taken.
#[test]
fn damaged_seed_record_applies_every_seed_field_again() {
    let mut storage = store_with(&operator());
    storage.records.insert(SEED_KEY, [0xFF; 4].to_vec());

    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), seeded(operator()));
    assert_eq!(stored(&storage), Some(seeded(operator())));
}

// A config write that fails leaves the fingerprints unsaved, so the
// next boot takes the seed again and stores it.
#[test]
fn failed_config_write_takes_the_seed_again_on_the_next_boot() {
    let mut storage = Memory {
        unwritable: Some(CONFIG_KEY),
        ..Memory::default()
    };
    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), seeded(defaults()));
    assert_eq!(storage.writes, 0, "the fingerprints wait for the config");

    storage.unwritable = None;
    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), seeded(defaults()));
    assert_eq!(stored(&storage), Some(seeded(defaults())));
}

// A seed record write that fails still boots on the seeded config and
// stores it, and the next boot takes the same fields again.
#[test]
fn failed_seed_record_write_keeps_the_seeded_config() {
    let mut storage = Memory {
        unwritable: Some(SEED_KEY),
        ..Memory::default()
    };

    assert_eq!(boot(&mut storage, &INFO, Some(&seed())), seeded(defaults()));
    assert_eq!(stored(&storage), Some(seeded(defaults())));
    assert!(!storage.records.contains_key(&SEED_KEY));
}

// A seed whose result fails validation is dropped for the stored
// config, and nothing is written.
#[test]
fn seed_that_fails_validation_keeps_the_stored_config() {
    let mut storage = store_with(&operator());
    let invalid = Seed {
        api: Some(SeedField {
            value: login(""),
            fingerprint: SOURCE,
        }),
        ..Seed::default()
    };

    assert_eq!(boot(&mut storage, &INFO, Some(&invalid)), operator());
    assert_eq!(storage.writes, 0, "a rejected seed is not persisted");
}
