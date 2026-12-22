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

//! Tests for the version list and the steps between config versions.
//!
//! The rules run on a synthetic chain of two versions, so they hold
//! whatever the real list holds: version 1 holds the API login alone,
//! version 2 adds the hostname, and the live [`Config`] follows version 2.
//! The real list is tested on the records of its versions.

use core::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use ubos_core::units::{Efficiency, Power, Temperature};

use crate::network::HOSTNAME_MAX;
use crate::storage::LOAD_BUFFER_SIZE;
use crate::tests_fixture::{BOTH_THERMAL_BOUNDS, DEFAULTS, default_config};
use crate::versions::{
    MIN_SCHEMA_PREFIX_LEN, SchemaPrefix, Step, VERSIONS, Version, Versioned, downgrade_version,
    older_version,
};
use crate::{
    ApiConfig, Config, HashboardDefaults, NetworkConfig, PowerTarget, Source, StagedConfig,
    TemperatureDescriptor, Tuning, decode_blob,
};

/// Version 1 of the synthetic chain: the API login alone.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct V1 {
    api: ApiConfig,
}

/// Version 2 of the synthetic chain: the login and the hostname.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct V2 {
    api: ApiConfig,
    hostname: heapless::String<HOSTNAME_MAX>,
}

impl Versioned for V1 {
    const HASH: [u8; 8] = [1; 8];
}

impl Versioned for V2 {
    const HASH: [u8; 8] = [2; 8];
}

impl Step for V1 {
    type Next = V2;

    fn up(self, _defaults: &HashboardDefaults) -> V2 {
        V2 {
            api: self.api,
            hostname: heapless::String::new(),
        }
    }

    fn down(next: &V2, _defaults: &HashboardDefaults) -> Self {
        Self {
            api: next.api.clone(),
        }
    }
}

impl Step for V2 {
    type Next = Config;

    fn up(self, _defaults: &HashboardDefaults) -> Config {
        Config {
            api: self.api,
            network: NetworkConfig {
                hostname: self.hostname,
                ..NetworkConfig::default()
            },
            ..default_config()
        }
    }

    fn down(next: &Config, _defaults: &HashboardDefaults) -> Self {
        Self {
            api: next.api.clone(),
            hostname: next.network.hostname.clone(),
        }
    }
}

/// The synthetic version list, oldest first. Its newest entry stands for
/// the build's own version.
const CHAIN: &[Version] = &[Version::of::<V1>(1), Version::of::<V2>(2)];

/// A hash that no version in the chain has.
const UNKNOWN: [u8; 8] = [9; 8];

/// A config that differs from the defaults in every field of the chain
/// and in a field that no version of it holds.
fn edited() -> Config {
    let mut config = default_config();
    config.api.username = "operator".try_into().expect("BUG: username fits");
    config.network.hostname = "miner-1".try_into().expect("BUG: hostname fits");
    config.cooling.min_fan_pwm = 30;
    config
}

/// The number of the version older than the newest of `versions` whose
/// schema is `hash`, or `None` when there is none.
fn older(hash: [u8; 8], versions: &[Version]) -> Option<u16> {
    older_version(hash, versions).map(|version| version.number)
}

#[test]
fn own_version_is_no_older_version() {
    assert_eq!(older(V2::HASH, CHAIN), None);
}

#[test]
fn build_upgrades_an_older_version() {
    assert_eq!(older(V1::HASH, CHAIN), Some(1));
}

#[test]
fn newer_version_is_lost() {
    assert_eq!(older(V2::HASH, &CHAIN[..1]), None);
}

#[test]
fn unknown_hash_is_lost() {
    assert_eq!(older(UNKNOWN, CHAIN), None);
}

#[test]
fn empty_list_reads_no_older_version() {
    assert_eq!(older(V1::HASH, &[]), None);
}

/// A staged image that declares the whole of `hash`.
fn whole(hash: [u8; 8]) -> StagedConfig {
    StagedConfig::Schema(SchemaPrefix::new(hash))
}

/// The version a downgrade stores, or `None` when it stores nothing.
fn downgrade(staged: StagedConfig, versions: &[Version]) -> Option<u16> {
    downgrade_version(staged, versions).map(|version| version.number)
}

#[test]
fn downgrade_to_an_older_version_stores_its_record() {
    assert_eq!(downgrade(whole(V1::HASH), CHAIN), Some(1));
}

#[test]
fn downgrade_to_the_own_or_an_unknown_schema_stores_nothing() {
    assert_eq!(downgrade(whole(V2::HASH), CHAIN), None);
    assert_eq!(downgrade(whole(UNKNOWN), CHAIN), None);
}

// An unrecognized image takes the record of the oldest version, so a
// ubos image installed after it upgrades from that record, and nothing
// when the oldest version is the build's own.
#[test]
fn downgrade_to_an_unrecognized_image_stores_the_oldest_version() {
    assert_eq!(downgrade(StagedConfig::Unrecognized, CHAIN), Some(1));
    assert_eq!(downgrade(StagedConfig::Unrecognized, &CHAIN[..1]), None);
    assert_eq!(downgrade(StagedConfig::Unrecognized, &[]), None);
}

/// A staged image that declares the first `N` bytes of `hash`.
fn prefix<const N: usize>(hash: [u8; 8]) -> StagedConfig {
    StagedConfig::Schema(SchemaPrefix::new::<N>(
        *hash.first_chunk().expect("BUG: a hash holds the prefix"),
    ))
}

// A prefix of any length the header format chooses takes the older
// version whose hash starts with it, and nothing for the build's own
// schema or for one the build does not know.
#[test]
fn downgrade_to_a_prefix_stores_the_version_it_starts() {
    assert_eq!(
        downgrade(prefix::<MIN_SCHEMA_PREFIX_LEN>(V1::HASH), CHAIN),
        Some(1)
    );
    assert_eq!(downgrade(prefix::<5>(V1::HASH), CHAIN), Some(1));
    assert_eq!(downgrade(prefix::<5>(V2::HASH), CHAIN), None);
    assert_eq!(downgrade(prefix::<5>(UNKNOWN), CHAIN), None);
}

// No two versions in the real list share their first
// [`MIN_SCHEMA_PREFIX_LEN`] bytes, so a prefix of any allowed length
// names one version.
#[test]
fn versions_have_distinct_prefixes() {
    for (index, version) in VERSIONS.iter().enumerate() {
        assert!(
            VERSIONS[..index]
                .iter()
                .all(|older| older.hash[..MIN_SCHEMA_PREFIX_LEN]
                    != version.hash[..MIN_SCHEMA_PREFIX_LEN]),
            "version {} shares its schema hash prefix with an older version",
            version.number
        );
    }
}

// A record of version 1 goes up both steps to the live config, and the
// fields version 1 lacks take their defaults.
#[test]
fn oldest_record_upgrades_to_the_live_config() {
    let login = edited().api;
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let payload =
        postcard::to_slice(&V1 { api: login.clone() }, &mut buffer).expect("BUG: V1 encodes");
    let expected = Config {
        api: login,
        ..default_config()
    };
    assert_eq!((CHAIN[0].upgrade)(payload, &DEFAULTS), Some(expected));
}

#[test]
fn damaged_payload_does_not_upgrade() {
    assert_eq!((CHAIN[1].upgrade)(&[0xFF], &DEFAULTS), None);
}

// The live config goes down both steps to a record of version 1, framed
// by the hash of version 1.
#[test]
fn live_config_downgrades_to_the_oldest_record() {
    let config = edited();
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (CHAIN[0].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    let (hash, payload) = buffer[..length]
        .split_first_chunk::<8>()
        .expect("BUG: the record has a hash");
    assert_eq!(*hash, V1::HASH);
    assert_eq!(
        postcard::from_bytes::<V1>(payload).expect("BUG: V1 decodes"),
        V1 { api: config.api }
    );
}

#[test]
fn down_then_up_keeps_what_the_version_holds() {
    let config = edited();
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];

    let length =
        (CHAIN[1].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    let expected = Config {
        api: config.api.clone(),
        network: config.network.clone(),
        ..default_config()
    };
    assert_eq!(
        (CHAIN[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );

    let length =
        (CHAIN[0].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    let expected = Config {
        api: config.api,
        ..default_config()
    };
    assert_eq!(
        (CHAIN[0].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );
}

/// A record of version 1: the BMM101 factory defaults.
const VERSION_1_RECORD: &[u8] = &[
    22, 94, 167, 65, 122, 95, 186, 108, // schema hash of version 1
    1,   // pool: length 1
    19, 115, 116, 114, 97, 116, 117, 109, 46, 98, 114, 97, 105, 105, 110, 115, 46, 99, 111,
    109, // pool[0].host = "stratum.braiins.com"
    133, 26, // pool[0].port = 3333
    0,  // pool[0].user = ""
    1,  // pool[0].protocol = Sv2
    1,  // pool[0].protocol.pool_pubkey = Some
    41, 149, 76, 151, 69, 107, 89, 156, 131, 111, 112, 245, 8, 214, 25, 211, 40, 82, 123, 184, 114,
    41, 215, 215, 210, 230, 126, 109, 205, 24, 235, 207, // the default pool key
    0,   // pool[0].weight = 0
    232, 7, // thermal.sample_interval_ms = 1000
    1, 240, 144, 10, // thermal.dangerous_hashboard_temp = Some(83000)
    0,  // thermal.dangerous_chip_temp = None
    144, 191, 5, // thermal.cooldown_temp = 45000
    0, // cooling.mode = Auto
    0, // cooling.target.source = Hashboard
    0, // cooling.target.statistic = Max
    192, 169, 7,  // cooling.target.temp = 60000
    50, // cooling.fixed_fan_pwm = 50
    20, // cooling.pid.min_fan_pwm = 20
    0, 0, 0, 0, 0, 0, 20, 192, // cooling.pid.p_gain = -5.0
    51, 51, 51, 51, 51, 51, 195, 191, // cooling.pid.i_gain = -0.15
    0, 0, 0, 0, 0, 0, 89, 192, // cooling.pid.d_gain = -100.0
    10,  // cooling.pid.smoother_half_decay_secs = 10 (varint)
    0,   // cooling.pid.input_smoother_half_decay_secs = 0
    0,   // miner.tuning = Fixed
    200, 133, 32, // miner.tuning.Fixed.frequency_khz = 525000
    248, 10, // miner.tuning.Fixed.voltage_mv = 1400
    4, 114, 111, 111, 116, // api.username = "root"
    4, 114, 111, 111, 116, // api.password = "root"
    0,   // network.mode = Dhcp
    0,   // network.hostname = ""
];

/// A record of version 2: the same config without the sample interval.
const VERSION_2_RECORD: &[u8] = &[
    106, 216, 242, 114, 108, 37, 39, 57, // schema hash of version 2
    1,  // pool: length 1
    19, 115, 116, 114, 97, 116, 117, 109, 46, 98, 114, 97, 105, 105, 110, 115, 46, 99, 111,
    109, // pool[0].host = "stratum.braiins.com"
    133, 26, // pool[0].port = 3333
    0,  // pool[0].user = ""
    1,  // pool[0].protocol = Sv2
    1,  // pool[0].protocol.pool_pubkey = Some
    41, 149, 76, 151, 69, 107, 89, 156, 131, 111, 112, 245, 8, 214, 25, 211, 40, 82, 123, 184, 114,
    41, 215, 215, 210, 230, 126, 109, 205, 24, 235, 207, // the default pool key
    0,   // pool[0].weight = 0
    1, 240, 144, 10, // thermal.dangerous_hashboard_temp = Some(83000)
    0,  // thermal.dangerous_chip_temp = None
    144, 191, 5, // thermal.cooldown_temp = 45000
    0, // cooling.mode = Auto
    0, // cooling.target.source = Hashboard
    0, // cooling.target.statistic = Max
    192, 169, 7,  // cooling.target.temp = 60000
    50, // cooling.fixed_fan_pwm = 50
    20, // cooling.pid.min_fan_pwm = 20
    0, 0, 0, 0, 0, 0, 20, 192, // cooling.pid.p_gain = -5.0
    51, 51, 51, 51, 51, 51, 195, 191, // cooling.pid.i_gain = -0.15
    0, 0, 0, 0, 0, 0, 89, 192, // cooling.pid.d_gain = -100.0
    10,  // cooling.pid.smoother_half_decay_secs = 10 (varint)
    0,   // cooling.pid.input_smoother_half_decay_secs = 0
    0,   // miner.tuning = Fixed
    200, 133, 32, // miner.tuning.Fixed.frequency_khz = 525000
    248, 10, // miner.tuning.Fixed.voltage_mv = 1400
    4, 114, 111, 111, 116, // api.username = "root"
    4, 114, 111, 111, 116, // api.password = "root"
    0,   // network.mode = Dhcp
    0,   // network.hostname = ""
];

/// A record of version 3: the same config without the unread PID fields,
/// and with the switch for a failed chain, which is off.
const VERSION_3_RECORD: &[u8] = &[
    66, 200, 42, 92, 108, 101, 11, 228, // schema hash of version 3
    1,   // pool: length 1
    19, 115, 116, 114, 97, 116, 117, 109, 46, 98, 114, 97, 105, 105, 110, 115, 46, 99, 111,
    109, // pool[0].host = "stratum.braiins.com"
    133, 26, // pool[0].port = 3333
    0,  // pool[0].user = ""
    1,  // pool[0].protocol = Sv2
    1,  // pool[0].protocol.pool_pubkey = Some
    41, 149, 76, 151, 69, 107, 89, 156, 131, 111, 112, 245, 8, 214, 25, 211, 40, 82, 123, 184, 114,
    41, 215, 215, 210, 230, 126, 109, 205, 24, 235, 207, // the default pool key
    0,   // pool[0].weight = 0
    1, 240, 144, 10, // thermal.dangerous_hashboard_temp = Some(83000)
    0,  // thermal.dangerous_chip_temp = None
    144, 191, 5, // thermal.cooldown_temp = 45000
    0, // cooling.mode = Auto
    0, // cooling.target.source = Hashboard
    0, // cooling.target.statistic = Max
    192, 169, 7,  // cooling.target.temp = 60000
    50, // cooling.fixed_fan_pwm = 50
    20, // cooling.min_fan_pwm = 20
    0,  // miner.tuning = Fixed
    200, 133, 32, // miner.tuning.Fixed.frequency_khz = 525000
    248, 10, // miner.tuning.Fixed.voltage_mv = 1400
    0,  // miner.allow_failed_chains = false
    4, 114, 111, 111, 116, // api.username = "root"
    4, 114, 111, 111, 116, // api.password = "root"
    0,   // network.mode = Dhcp
    0,   // network.hostname = ""
];

/// A record of version 4: the same config without the statistic of the
/// target.
const VERSION_4_RECORD: &[u8] = &[
    128, 13, 191, 151, 40, 77, 253, 79, // schema hash of version 4
    1,  // pool: length 1
    19, 115, 116, 114, 97, 116, 117, 109, 46, 98, 114, 97, 105, 105, 110, 115, 46, 99, 111,
    109, // pool[0].host = "stratum.braiins.com"
    133, 26, // pool[0].port = 3333
    0,  // pool[0].user = ""
    1,  // pool[0].protocol = Sv2
    1,  // pool[0].protocol.pool_pubkey = Some
    41, 149, 76, 151, 69, 107, 89, 156, 131, 111, 112, 245, 8, 214, 25, 211, 40, 82, 123, 184, 114,
    41, 215, 215, 210, 230, 126, 109, 205, 24, 235, 207, // the default pool key
    0,   // pool[0].weight = 0
    1, 240, 144, 10, // thermal.dangerous_hashboard_temp = Some(83000)
    0,  // thermal.dangerous_chip_temp = None
    144, 191, 5, // thermal.cooldown_temp = 45000
    0, // cooling.mode = Auto
    0, // cooling.target.source = Hashboard
    192, 169, 7,  // cooling.target.temp = 60000
    50, // cooling.fixed_fan_pwm = 50
    20, // cooling.min_fan_pwm = 20
    0,  // miner.tuning = Fixed
    200, 133, 32, // miner.tuning.Fixed.frequency_khz = 525000
    248, 10, // miner.tuning.Fixed.voltage_mv = 1400
    0,  // miner.allow_failed_chains = false
    4, 114, 111, 111, 116, // api.username = "root"
    4, 114, 111, 111, 116, // api.password = "root"
    0,   // network.mode = Dhcp
    0,   // network.hostname = ""
];

/// The sample interval of the record of version 1, 1000 ms, which is
/// where a record of 5000 ms differs from it.
const VERSION_1_INTERVAL: [u8; 2] = [232, 7];

/// `record` with its first `from` bytes replaced by `to`, which has the
/// same length.
fn replaced<const N: usize>(record: &[u8], from: [u8; N], to: [u8; N]) -> std::vec::Vec<u8> {
    let at = record
        .windows(N)
        .position(|window| window == from)
        .expect("BUG: the record holds the bytes");
    let mut record = record.to_vec();
    record[at..at + N].copy_from_slice(&to);
    record
}

/// `VERSION_1_RECORD` with a sample interval of 5000 ms.
fn version_1_record_at_5000_ms() -> std::vec::Vec<u8> {
    replaced(VERSION_1_RECORD, VERSION_1_INTERVAL, [136, 39])
}

/// The cooldown of the records of version 1 and 2, 45000, and the same
/// length of bytes for 50000.
const COOLDOWN_45000: [u8; 3] = [144, 191, 5];
const COOLDOWN_50000: [u8; 3] = [160, 141, 6];
/// The `p_gain` of those records, -5.0, and 1.0.
const P_GAIN_MINUS_5: [u8; 8] = [0, 0, 0, 0, 0, 0, 20, 192];
const P_GAIN_1: [u8; 8] = [0, 0, 0, 0, 0, 0, 240, 63];

/// `VERSION_2_RECORD` with a cooldown and a gain that are not the
/// defaults.
fn version_2_record_with_other_values() -> std::vec::Vec<u8> {
    let record = replaced(VERSION_2_RECORD, COOLDOWN_45000, COOLDOWN_50000);
    replaced(&record, P_GAIN_MINUS_5, P_GAIN_1)
}

/// What the records above hold, as the live config.
fn fixture_config() -> Config {
    assert!(
        option_env!("POOL_HOST").is_none()
            && option_env!("POOL_PORT").is_none()
            && option_env!("POOL_USER").is_none(),
        "POOL_* env vars override the default pool; unset them to run this test",
    );
    default_config()
}

// The record of version 1 upgrades to the live config, so an edit to
// the schema or the hash of version 1 fails here.
#[test]
fn version_1_record_upgrades_to_the_live_config() {
    assert_eq!(VERSIONS[0].hash, VERSION_1_RECORD[..8]);
    assert_eq!(
        (VERSIONS[0].upgrade)(&VERSION_1_RECORD[8..], &DEFAULTS),
        Some(fixture_config())
    );
}

// A sample interval that the record stored is not kept.
#[test]
fn version_1_record_of_5000_ms_upgrades_without_an_interval() {
    let record = version_1_record_at_5000_ms();
    assert_eq!(
        (VERSIONS[0].upgrade)(&record[8..], &DEFAULTS),
        Some(fixture_config())
    );
}

// The record of version 2 upgrades to the live config, so an edit to
// the schema or the hash of version 2 fails here.
#[test]
fn version_2_record_upgrades_to_the_live_config() {
    assert_eq!(VERSIONS[1].hash, VERSION_2_RECORD[..8]);
    assert_eq!(
        (VERSIONS[1].upgrade)(&VERSION_2_RECORD[8..], &DEFAULTS),
        Some(fixture_config())
    );
}

// A cooldown that the record stores is kept, and a gain is not.
#[test]
fn version_2_record_upgrades_with_its_cooldown_and_without_its_gain() {
    let record = version_2_record_with_other_values();
    let mut expected = fixture_config();
    expected.thermal.cooldown_temp = Temperature::from_celsius(50);
    assert_eq!(
        (VERSIONS[1].upgrade)(&record[8..], &DEFAULTS),
        Some(expected)
    );
}

/// The mode, the source, the statistic and the setpoint of the records of
/// version 1, 2 and 3, and the same bytes with the mean statistic.
const TARGET_ON_THE_MAX: [u8; 6] = [0, 0, 0, 192, 169, 7];
const TARGET_ON_THE_MEAN: [u8; 6] = [0, 0, 1, 192, 169, 7];

// The record of version 3 upgrades to the live config, so an edit to
// the schema or the hash of version 3 fails here.
#[test]
fn version_3_record_upgrades_to_the_live_config() {
    assert_eq!(VERSIONS[2].hash, VERSION_3_RECORD[..8]);
    assert_eq!(
        (VERSIONS[2].upgrade)(&VERSION_3_RECORD[8..], &DEFAULTS),
        Some(fixture_config())
    );
}

// Version 4 holds no statistic, so a record that follows the mean comes
// up with its source and its setpoint.
#[test]
fn version_3_record_on_the_mean_upgrades_to_the_same_source_and_setpoint() {
    let record = replaced(VERSION_3_RECORD, TARGET_ON_THE_MAX, TARGET_ON_THE_MEAN);
    assert_eq!(
        (VERSIONS[2].upgrade)(&record[8..], &DEFAULTS),
        Some(fixture_config())
    );
}

// The record of version 4 loads as the live config, so an edit to the
// schema or the hash of version 4 fails here.
#[test]
fn version_4_record_loads_as_the_live_config() {
    assert_eq!(
        decode_blob::<()>(VERSION_4_RECORD).ok(),
        Some(fixture_config())
    );
}

// A record of version 3 that the live config goes down to holds the
// statistic of the hottest reading, and it upgrades to the original.
#[test]
fn live_config_converts_down_to_version_3_and_up_again() {
    let config = fixture_config();
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[2].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    assert_eq!(buffer[..length], *VERSION_3_RECORD);
    assert_eq!(
        (VERSIONS[2].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(config)
    );
}

// Version 3 stores the power target under its old name, so a power
// tuning goes down to version 3 and comes up with the same values.
#[test]
fn power_tuning_converts_down_to_version_3_and_up_again() {
    let mut config = fixture_config();
    config.miner.tuning = Tuning::Power(PowerTarget {
        wall_power: Power::from_mw(44_000),
        efficiency: Efficiency::from_mj_per_th(
            NonZeroU32::new(40_000).expect("BUG: efficiency is zero"),
        ),
    });
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[2].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    assert_eq!(
        (VERSIONS[2].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(config)
    );
}

// A record of version 2 that the live config goes down to holds the
// defaults for the values that version 3 lacks, and it upgrades to the
// original.
#[test]
fn live_config_converts_down_to_version_2_and_up_again() {
    let config = fixture_config();
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    assert_eq!(buffer[..length], *VERSION_2_RECORD);
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(config)
    );
}

// Version 2 holds no switch for a failed chain, so a switch that is on
// goes down as the same record and comes up off.
#[test]
fn switch_for_a_failed_chain_converts_down_to_version_2_and_up_off() {
    let mut config = fixture_config();
    config.miner.allow_failed_chains = true;
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    assert_eq!(buffer[..length], *VERSION_2_RECORD);
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(fixture_config())
    );
}

/// The defaults of a board that reads both kinds of temperature.
const BOTH_KINDS: HashboardDefaults = HashboardDefaults {
    dangerous: TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(70)),
        hashboard: Some(Temperature::from_celsius(75)),
    },
    ..DEFAULTS
};

// Version 2 reads an absent limit as a kind that the machine does not
// read, so a limit that is off goes down as the limit of the board.
#[test]
fn a_limit_that_is_off_goes_down_as_the_limit_of_the_board() {
    let mut config = default_config();
    config.thermal.dangerous = TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(100)),
        hashboard: None,
    };
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &BOTH_KINDS, &mut buffer).expect("BUG: the record fits");
    let mut expected = config.clone();
    expected.thermal.dangerous.hashboard = BOTH_KINDS.dangerous.hashboard;
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );
}

// Version 2 has no limit that is off, so a limit that its record lacks
// for a kind that the board now reads comes up as the limit of the board.
#[test]
fn version_2_record_without_a_limit_upgrades_with_the_limit_of_the_board() {
    let mut expected = fixture_config();
    expected.thermal.dangerous.chip = BOTH_KINDS.dangerous.chip;
    assert_eq!(
        (VERSIONS[1].upgrade)(&VERSION_2_RECORD[8..], &BOTH_KINDS),
        Some(expected)
    );
}

// Version 2 refuses a hashboard limit above the chip limit, so the
// config goes down with the hashboard limit at the chip limit.
#[test]
fn a_hashboard_limit_above_the_chip_limit_goes_down_at_the_chip_limit() {
    let mut config = default_config();
    config.thermal.dangerous.chip = Some(Temperature::from_celsius(90));
    config.thermal.dangerous.hashboard = Some(Temperature::from_celsius(100));
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    let mut expected = config.clone();
    expected.thermal.dangerous.hashboard = Some(Temperature::from_celsius(90));
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );
}

// Version 2 refuses a cooldown that is not below its highest limit, so
// a cooldown that the lowered hashboard limit leaves too high goes down
// below that limit.
#[test]
fn a_cooldown_above_the_lowered_limits_goes_down_below_them() {
    let mut config = default_config();
    config.thermal.dangerous.chip = Some(Temperature::from_celsius(60));
    config.thermal.dangerous.hashboard = Some(Temperature::from_celsius(100));
    config.thermal.cooldown_temp = Temperature::from_celsius(80);
    config.cooling.target.temp = Temperature::from_celsius(50);
    assert_eq!(config.thermal.validate(&BOTH_THERMAL_BOUNDS), Ok(()));
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    let mut expected = config.clone();
    expected.thermal.dangerous.hashboard = Some(Temperature::from_celsius(60));
    expected.thermal.cooldown_temp = Temperature::from_celsius(59);
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );
}

// Version 2 refuses a setpoint that is not below the limit of its kind,
// which the live config accepts while that limit is off. The hashboard
// limit goes down with it, to the chip limit of the board.
#[test]
fn a_setpoint_above_a_limit_that_is_off_goes_down_below_the_limit() {
    let mut config = default_config();
    config.cooling.target.source = Source::Chip;
    config.cooling.target.temp = Temperature::from_celsius(75);
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[1].downgrade)(&config, &BOTH_KINDS, &mut buffer).expect("BUG: the record fits");
    let mut expected = config.clone();
    expected.thermal.dangerous = TemperatureDescriptor {
        chip: Some(Temperature::from_celsius(70)),
        hashboard: Some(Temperature::from_celsius(70)),
    };
    expected.cooling.target.temp = Temperature::from_celsius(69);
    assert_eq!(
        (VERSIONS[1].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(expected)
    );
}

// A record that the live config goes down to holds 1000 ms, and it
// upgrades to the original.
#[test]
fn live_config_converts_down_to_1000_ms_and_up_again() {
    let config = fixture_config();
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    let length =
        (VERSIONS[0].downgrade)(&config, &DEFAULTS, &mut buffer).expect("BUG: the record fits");
    assert_eq!(buffer[..length], *VERSION_1_RECORD);
    assert_eq!(
        (VERSIONS[0].upgrade)(&buffer[8..length], &DEFAULTS),
        Some(config)
    );
}
