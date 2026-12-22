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

//! Tests for the `/api/info` body and the `/api/info` and `/api/config`
//! body-buffer sizes.

// The crate is `#![no_std]`; explicitly opt back into std for the
// test harness so we can lock a mutex and allocate format strings.
extern crate std;

use core::fmt::Write as _;

use ubos_core::units::{
    Efficiency, FanPwm, FanRpm, Frequency, Hashrate, Power, Temperature, Voltage,
};

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::ConfigRejection;
use crate::board::{
    BASIC_ROOT, BOARD, LAN_PEER, MINING_INFO, THERMAL_INFO, Task, body, get, panic_message, poll,
    post, request, service, settle, stop_reasons,
};
use crate::mock_ota::{MockOtaTarget, register};
use crate::ota::{MAX_BUILD_ID_LEN, OtaPhase, OtaWritePhase, ResetReason};
use crate::rest::{API_INFO_BODY_BUFFER_SIZE, CONFIG_RESPONSE_BUFFER_SIZE};
use crate::schema::info::{ApiInfo, ApiInfoChain, ApiInfoOta};
use crate::schema::state::{ApiChainFailure, ApiChainState, ApiMiningState, ApiStopReason};
use rusty_fork::rusty_fork_test;
use ubos_events::Cause as _;
use ubos_http::Method;
use ubos_manager::{Message, StopReason, StopReasons};
use ubos_mining::MiningState;
use ubos_mining::stats::ChainPresence;

// --- N6: API_INFO_BODY_BUFFER_SIZE covers the worst-case body ---

/// Pinned exactly, so a field addition that still fits the buffer is
/// noticed here.
const WORST_CASE_INFO_BODY_LEN: usize = 2152;

/// A `&'static str` of `len` copies of `text`. [`ApiInfo`] takes
/// `&'static str`, and a leak in a test costs nothing.
fn leaked(text: &str, len: usize) -> &'static str {
    std::boxed::Box::leak(text.repeat(len).into_boxed_str())
}

#[test]
#[allow(clippy::too_many_lines)]
fn api_info_body_fits_in_buffer() {
    let chain_hottest_c = i32::MIN / 1000;
    let chains = (0..ubos_mining::stats::MAX_CHAINS)
        .map(|chain| ApiInfoChain {
            chain: u8::try_from(chain).expect("MAX_CHAINS fits a byte"),
            state: ApiChainState::Unknown,
            failure: Some(ApiChainFailure::ConfigRefused),
            chips: u16::MAX,
            frequency: Frequency::from_khz(u32::MAX),
            hashrate: Hashrate::from_hps(u64::MAX),
            hottest_chip_c: Some(chain_hottest_c),
            mean_chip_c: Some(chain_hottest_c),
            pool: None,
        })
        .collect();

    let info = ApiInfo {
        name: leaked("A", 42),
        hashrate: Hashrate::from_hps(u64::MAX),
        uptime: u64::MAX,
        fan_rpm: FanRpm::from_rpm(u32::MAX),
        fan_pwm: FanPwm::FULL,
        wall_power: Power::from_mw(u32::MAX),
        rail_power: Power::from_mw(u32::MAX),
        power_target: Some(Power::from_mw(u32::MAX)),
        psu_voltage_set: Voltage::from_mv(u32::MAX),
        psu_voltage_measured: Voltage::from_mv(u32::MAX),
        psu_fault: true,
        pools: u8::MAX,
        net_confirm_seconds: u64::MAX,
        running: true,
        mining_state: Some(ApiMiningState::WaitingForPool),
        stopped: true,
        stop_reason: Some(ApiStopReason::TemperatureUnreadable),
        chains,
        ip: "255.255.255.255".parse().expect("BUG: an IPv4 fits ip"),
        mac: "ff:ff:ff:ff:ff:ff".parse().expect("BUG: a MAC fits mac"),
        time: "23:59:59 UTC".parse().expect("BUG: a UTC time fits time"),
        build: leaked("\"", MAX_BUILD_ID_LEN),
        product_name: Some(
            leaked("\u{1}", ubos_machine::hardware::PRODUCT_NAME_BYTES)
                .parse()
                .expect("BUG: fills the product name exactly"),
        ),
        nominal_hashrate: Some(Hashrate::from_hps(u64::MAX)),
        ota: Some(ApiInfoOta {
            running_slot: "INACTIVE",
            has_previous_image: true,
            max_image_bytes: u64::MAX,
            phase: OtaPhase::Rebooting,
            bytes_written: u32::MAX,
            chunks: u32::MAX,
            last_error: u8::MAX,
            reset_reason: ResetReason::WatchdogTimeout,
            reset_ota_active: true,
            reset_ota_offset: u32::MAX,
            reset_write_phase: OtaWritePhase::FlashDone,
        }),
    };

    // The body the dashboard reads, spelled out by hand so that a renamed,
    // reordered or dropped key fails the comparison below and the contract
    // in `ubos-webui/web/lib/types.ts` holds.
    let board_name = "A".repeat(42);
    let build = "\\\"".repeat(MAX_BUILD_ID_LEN);
    let product_name = "\\u0001".repeat(ubos_machine::hardware::PRODUCT_NAME_BYTES);
    let max_u64 = u64::MAX;
    let max_u32 = u32::MAX;
    let max_u8 = u8::MAX;
    let mut expected = std::format!(
        "{{\"name\":\"{board_name}\",\
         \"hashrate\":{max_u64},\
         \"uptime\":{max_u64},\
         \"fan_rpm\":{max_u32},\
         \"fan_pwm\":100,\
         \"power_in_mw\":{max_u32},\
         \"power_out_mw\":{max_u32},\
         \"power_target_mw\":{max_u32},\
         \"psu_voltage_set_mv\":{max_u32},\
         \"psu_voltage_measured_mv\":{max_u32},\
         \"psu_fault\":true,\
         \"pools\":{max_u8},\
         \"net_confirm_seconds\":{max_u64},\
         \"running\":true,\
         \"mining_state\":\"waitingForPool\",\
         \"stopped\":true,\
         \"stop_reason\":\"temperatureUnreadable\",\
         \"chains\":["
    );
    for chain in 0..ubos_mining::stats::MAX_CHAINS {
        if chain > 0 {
            expected.push(',');
        }
        let _ = write!(
            expected,
            "{{\"chain\":{chain},\
             \"state\":\"unknown\",\
             \"failure\":\"configRefused\",\
             \"chips\":{},\
             \"frequency_khz\":{max_u32},\
             \"hashrate\":{max_u64},\
             \"hottest_chip_c\":{chain_hottest_c},\
             \"mean_chip_c\":{chain_hottest_c},\
             \"pool\":null}}",
            u16::MAX,
        );
    }
    let _ = write!(
        expected,
        "],\"ip\":\"255.255.255.255\",\
         \"mac\":\"ff:ff:ff:ff:ff:ff\",\
         \"time\":\"23:59:59 UTC\",\
         \"build\":\"{build}\",\
         \"product_name\":\"{product_name}\",\
         \"nominal_hashrate\":{max_u64},\
         \"ota\":{{\"runningSlot\":\"INACTIVE\",\
         \"hasPreviousImage\":true,\
         \"maxImageBytes\":{max_u64},\
         \"phase\":\"rebooting\",\
         \"bytesWritten\":{max_u32},\
         \"chunks\":{max_u32},\
         \"lastError\":{max_u8},\
         \"resetReason\":\"watchdogTimeout\",\
         \"resetOtaActive\":true,\
         \"resetOtaOffset\":{max_u32},\
         \"resetWritePhase\":\"flashDone\"}}}}"
    );

    let mut buffer = std::vec![0u8; API_INFO_BODY_BUFFER_SIZE * 2];
    let len = serde_json_core::to_slice(&info, &mut buffer).expect("worst case fits the probe");
    let body = std::str::from_utf8(&buffer[..len]).expect("serde_json_core emits UTF-8");
    assert_eq!(
        body, expected,
        "the /api/info body moved; the dashboard reads it by the keys in \
         ubos-webui/web/lib/types.ts"
    );
    assert_eq!(
        len, WORST_CASE_INFO_BODY_LEN,
        "worst-case /api/info body moved; update WORST_CASE_INFO_BODY_LEN"
    );
    assert!(
        len <= API_INFO_BODY_BUFFER_SIZE,
        "worst-case /api/info body is {len} bytes, which overflows \
         API_INFO_BODY_BUFFER_SIZE ({API_INFO_BODY_BUFFER_SIZE})"
    );
}

#[test]
fn api_info_without_ota_leaves_the_key_out() {
    let info = ApiInfo {
        name: "board",
        hashrate: Hashrate::default(),
        uptime: 0,
        fan_rpm: FanRpm::default(),
        fan_pwm: FanPwm::default(),
        wall_power: Power::default(),
        rail_power: Power::default(),
        power_target: None,
        psu_voltage_set: Voltage::default(),
        psu_voltage_measured: Voltage::default(),
        psu_fault: false,
        pools: 0,
        net_confirm_seconds: 0,
        running: false,
        mining_state: None,
        stopped: false,
        stop_reason: None,
        chains: heapless::Vec::new(),
        ip: heapless::String::new(),
        mac: heapless::String::new(),
        time: heapless::String::new(),
        build: "",
        product_name: None,
        nominal_hashrate: None,
        ota: None,
    };
    let mut buffer = [0u8; API_INFO_BODY_BUFFER_SIZE];
    let len = serde_json_core::to_slice(&info, &mut buffer).expect("an empty body fits");
    let body = std::str::from_utf8(&buffer[..len]).expect("serde_json_core emits UTF-8");
    assert!(
        body.ends_with(",\"build\":\"\",\"product_name\":null,\"nominal_hashrate\":null}"),
        "expected the body to end at nominal_hashrate with no ota key: {body}"
    );
}

// --- CONFIG_RESPONSE_BUFFER_SIZE covers the worst-case body ---

/// A `heapless::String` filled to the capacity of the field it is
/// assigned to, so widening a field in `ubos-config` widens this body.
fn filled<const N: usize>() -> heapless::String<N> {
    let mut string = heapless::String::new();
    for _ in 0..N {
        string.push('a').expect("BUG: fill exceeds capacity");
    }
    string
}

/// Pinned exactly, so a field addition that still fits the buffer is
/// noticed here. The probe carries the `fee` entry whatever the build's
/// switch, so the pin holds in both states.
const WORST_CASE_BODY_LEN: usize = 2594;

#[test]
fn config_response_body_fits_in_buffer() {
    // The two variants' maxima are close enough that a capacity change
    // could invert which is wider.
    let widest_protocol = ubos_config::ProtocolKind::Sv1 {
        password: Some(filled()),
    };
    let mut probe = [0u8; 256];
    let sv1 =
        serde_json_core::to_slice(&widest_protocol, &mut probe).expect("a protocol fits the probe");
    let sv2 = serde_json_core::to_slice(
        &ubos_config::ProtocolKind::Sv2 {
            pool_pubkey: Some([u8::MAX; 32]),
        },
        &mut probe,
    )
    .expect("a protocol fits the probe");
    assert!(
        sv1 > sv2,
        "SV2 now serializes at least as wide as SV1 ({sv2} vs {sv1}); the \
         worst-case body no longer uses the widest protocol variant"
    );

    let pool_entry = ubos_config::PoolEntry {
        host: filled(),
        port: u16::MAX,
        user: filled(),
        protocol: widest_protocol,
        weight: u32::MAX,
    };
    let mut pool = heapless::Vec::new();
    for _ in 0..pool.capacity() {
        pool.push(pool_entry.clone())
            .expect("BUG: pool exceeds capacity");
    }

    let mut dns = heapless::Vec::new();
    for _ in 0..dns.capacity() {
        dns.push([255, 255, 255, 255])
            .expect("BUG: dns exceeds capacity");
    }

    let update = ubos_config::ConfigUpdate {
        pool: Some(pool),
        fee: Some(pool_entry),
        fee_permille: Some(ubos_config::MAX_FEE_PERMILLE),
        thermal: Some(ubos_config::ThermalConfig {
            dangerous: ubos_config::TemperatureDescriptor {
                chip: Some(Temperature::from_millicelsius(i32::MIN)),
                hashboard: Some(Temperature::from_millicelsius(i32::MIN)),
            },
            cooldown_temp: Temperature::from_millicelsius(i32::MIN),
        }),
        cooling: Some(ubos_config::CoolingUpdate {
            mode: Some(ubos_config::FanMode::Fixed),
            target: Some(ubos_config::ControlTarget {
                source: ubos_config::Source::Hashboard,
                temp: Temperature::from_millicelsius(i32::MIN),
            }),
            fixed_fan_pwm: Some(u8::MAX),
            min_fan_pwm: Some(u8::MAX),
        }),
        miner: Some(ubos_config::MinerConfig {
            tuning: ubos_config::Tuning::Power(ubos_config::PowerTarget {
                wall_power: Power::from_mw(u32::MAX),
                efficiency: Efficiency::from_mj_per_th(core::num::NonZeroU32::MAX),
            }),
            // The longer of the two words.
            allow_failed_chains: false,
        }),
        api: Some(ubos_config::ApiConfig {
            username: filled(),
            password: filled(),
        }),
        network: Some(ubos_config::NetworkConfig {
            mode: ubos_config::NetworkMode::Static {
                address: [255, 255, 255, 255],
                prefix_len: u8::MAX,
                gateway: [255, 255, 255, 255],
                dns,
            },
            hostname: filled(),
        }),
    };

    let mut buffer = std::vec![0u8; CONFIG_RESPONSE_BUFFER_SIZE * 2];
    let len = serde_json_core::to_slice(&update, &mut buffer).expect("worst case fits the probe");
    assert_eq!(
        len, WORST_CASE_BODY_LEN,
        "worst-case GET /api/config body changed; update WORST_CASE_BODY_LEN \
         and the figure quoted at CONFIG_RESPONSE_BUFFER_SIZE"
    );
    assert!(
        len <= CONFIG_RESPONSE_BUFFER_SIZE,
        "worst-case GET /api/config body is {len} bytes, which overflows \
         CONFIG_RESPONSE_BUFFER_SIZE ({CONFIG_RESPONSE_BUFFER_SIZE})"
    );
}

#[test]
fn api_info_chain_renders_each_chain() {
    let table = [
        ubos_mining::stats::ChainStats::new(),
        ubos_mining::stats::ChainStats::new(),
    ];
    table[0].set_presence(ubos_mining::stats::ChainPresence::Present { chips: 105 });
    table[0].set_frequency(ubos_core::units::Frequency::from_mhz(650));
    table[1].set_presence(ubos_mining::stats::ChainPresence::Faulted { found: 3 });
    table[1].set_failure(ubos_mining::stats::ChainFailure::ChipCount {
        found: 3,
        expected: 105,
    });
    let snapshots = table
        .each_ref()
        .map(ubos_mining::stats::ChainStats::snapshot);

    let chains: heapless::Vec<ApiInfoChain, 2> = snapshots
        .iter()
        .enumerate()
        .zip(
            [(58, 72, 65), (50, 60, 55)].map(|(coolest, hottest, mean)| {
                let celsius = ubos_core::units::Temperature::from_celsius;
                ubos_thermal::TempStats {
                    min: celsius(coolest),
                    max: celsius(hottest),
                    mean: celsius(mean),
                }
            }),
        )
        .map(|((chain, stats), dies)| ApiInfoChain::new(chain, stats, Some(dies)))
        .collect();
    let mut buffer = [0u8; 512];
    let len = serde_json_core::to_slice(&chains, &mut buffer).expect("two chains fit the probe");
    let json = std::str::from_utf8(&buffer[..len]).expect("serde_json_core emits UTF-8");

    assert!(
        json.contains(
            "{\"chain\":0,\"state\":\"present\",\"failure\":null,\"chips\":105,\"frequency_khz\":650000"
        ),
        "chain 0 fields missing or wrong: {json}"
    );
    assert!(
        json.contains("\"hottest_chip_c\":72,\"mean_chip_c\":65,\"pool\":null}"),
        "chain 0 temperatures or pool missing or wrong: {json}"
    );
    assert!(
        json.contains("{\"chain\":1,\"state\":\"faulted\",\"failure\":\"chipCount\",\"chips\":0"),
        "chain 1 fields missing or wrong: {json}"
    );
    assert!(
        json.contains("\"hottest_chip_c\":null,\"mean_chip_c\":null,\"pool\":null}"),
        "chain 1 is faulted and must not show a temperature: {json}"
    );
}

// The `/api/info` schema carries the `ota` block and lists the phase
// strings, so a client generated from it reads the live body.
#[cfg(feature = "schema")]
#[test]
fn api_info_schema_names_the_ota_block() {
    let schema = schemars::schema_for!(ApiInfo);
    let value = serde_json::to_value(&schema).expect("schema is JSON");
    let properties = value["properties"].as_object().expect("root is an object");
    assert!(properties.contains_key("ota"));
    assert_eq!(
        enum_values(&value["$defs"]["OtaPhase"]),
        ["idle", "uploading", "error", "rebooting"]
    );
}

/// The string values a schema admits, whether it lists them as `enum`
/// or, when the variants carry descriptions, as `oneOf` constants.
#[cfg(feature = "schema")]
pub(crate) fn enum_values(schema: &serde_json::Value) -> std::vec::Vec<std::string::String> {
    extern crate std;
    use std::string::ToString;
    let values = schema["enum"]
        .as_array()
        .cloned()
        .or_else(|| {
            schema["oneOf"]
                .as_array()
                .map(|variants| variants.iter().map(|v| v["const"].clone()).collect())
        })
        .unwrap_or_else(|| panic!("no enum or oneOf in {schema}"));
    values
        .iter()
        .map(|v| v.as_str().expect("string value").to_string())
        .collect()
}

// The chain state serializes to the strings the dashboard reads,
// one per presence, so the enum changes nothing on the wire.
#[test]
fn chain_state_serializes_as_before() {
    let mut buf = [0u8; 16];
    for (presence, expected) in [
        (ChainPresence::Unknown, "\"unknown\""),
        (ChainPresence::Present { chips: 1 }, "\"present\""),
        (ChainPresence::Absent, "\"absent\""),
        (ChainPresence::Faulted { found: 0 }, "\"faulted\""),
    ] {
        let n = serde_json_core::to_slice(&ApiChainState::from(presence), &mut buf).expect("fits");
        assert_eq!(core::str::from_utf8(&buf[..n]).expect("utf8"), expected);
    }
}

// The mining state serializes to the string `as_api_str` gives, which
// the metrics label still uses, so the wire enum and the label agree.
#[test]
fn mining_state_serializes_as_api_str() {
    let mut buf = [0u8; 24];
    for state in [
        MiningState::WaitingForPool,
        MiningState::Starting,
        MiningState::Running,
        MiningState::Stopped,
        MiningState::NoTemperature,
        MiningState::ChainFailed,
    ] {
        let n = serde_json_core::to_slice(&ApiMiningState::from(state), &mut buf).expect("fits");
        let mut expected: heapless::String<24> = heapless::String::new();
        write!(expected, "\"{}\"", state.as_api_str()).expect("fits");
        assert_eq!(
            core::str::from_utf8(&buf[..n]).expect("utf8"),
            expected.as_str()
        );
    }
}

// The stop reason serializes to the strings the dashboard treats as
// an enum, spelled here as literals so the test outlives their source.
#[test]
fn stop_reason_serializes_as_before() {
    let mut buf = [0u8; 32];
    for (reason, expected) in [
        (StopReason::UserRequest, "\"userRequest\""),
        (StopReason::OtaUpdate, "\"otaUpdate\""),
    ] {
        let n = serde_json_core::to_slice(&ApiStopReason::from(reason), &mut buf).expect("fits");
        assert_eq!(core::str::from_utf8(&buf[..n]).expect("utf8"), expected);
    }
}

// The chain and pool indexes in `/api/info` carry a fixed width in
// the schema, so a generated client types them as small integers.
#[cfg(feature = "schema")]
#[test]
fn api_info_chain_schema_uses_uint8() {
    let schema = schemars::schema_for!(ApiInfoChain);
    let value = serde_json::to_value(&schema).expect("schema is JSON");
    assert_eq!(value["properties"]["chain"]["format"], "uint8");
    assert_eq!(value["properties"]["pool"]["format"], "uint8");
}

// --- the ack struct is the literal the handlers write ---

#[test]
fn ack_matches_the_literal_body() {
    let mut buffer = [0u8; 16];
    let len =
        serde_json_core::to_slice(&crate::schema::Ack { ok: true }, &mut buffer).expect("ack fits");
    assert_eq!(&buffer[..len], super::CONFIG_ACK_BODY);
}

#[test]
fn ota_chunk_ack_matches_the_literal_body() {
    let mut buffer = [0u8; 40];
    let ack = crate::schema::OtaChunkAck {
        ok: true,
        next: Some(8192),
    };
    let len = serde_json_core::to_slice(&ack, &mut buffer).expect("ack fits");
    assert_eq!(&buffer[..len], b"{\"ok\":true,\"next\":8192}");
}

#[test]
fn ota_chunk_ack_without_next_matches_the_final_literal() {
    let mut buffer = [0u8; 40];
    let ack = crate::schema::OtaChunkAck {
        ok: true,
        next: None,
    };
    let len = serde_json_core::to_slice(&ack, &mut buffer).expect("ack fits");
    assert_eq!(&buffer[..len], super::CONFIG_ACK_BODY);
}

// The chunk ack schema leaves `next` optional, since the final chunk
// answers without it, and types it as the byte offset's width.
#[cfg(feature = "schema")]
#[test]
fn ota_chunk_ack_schema_marks_next_optional() {
    let schema = schemars::schema_for!(crate::schema::OtaChunkAck);
    let value = serde_json::to_value(&schema).expect("schema is JSON");
    assert_eq!(value["required"], serde_json::json!(["ok"]));
    assert_eq!(value["properties"]["next"]["format"], "uint32");
}

#[test]
fn the_temperature_reasons_lead_the_stop_state_of_both_info_bodies() {
    let held = ubos_manager::StopReasons::default().assert(ubos_manager::StopReason::UserRequest);
    assert_eq!(
        crate::rest::stop_state(true, Some(MiningState::NoTemperature), held),
        (true, Some(ApiStopReason::DangerousTemperature))
    );
    assert_eq!(
        crate::rest::stop_state(false, Some(MiningState::NoTemperature), held),
        (true, Some(ApiStopReason::TemperatureUnreadable))
    );
}

#[test]
fn a_failed_chain_leads_the_stop_of_the_operator() {
    let held = ubos_manager::StopReasons::default().assert(ubos_manager::StopReason::UserRequest);
    assert_eq!(
        crate::rest::stop_state(false, Some(MiningState::ChainFailed), held),
        (true, Some(ApiStopReason::ChainFailed))
    );
    assert_eq!(
        crate::rest::stop_state(
            false,
            Some(MiningState::ChainFailed),
            ubos_manager::StopReasons::default()
        ),
        (true, Some(ApiStopReason::ChainFailed))
    );
}

// A start does not end a firmware update, so the update is the reason
// and the web UI offers no start.
#[test]
fn a_firmware_update_leads_a_failed_chain() {
    let updating = ubos_manager::StopReasons::default()
        .assert(ubos_manager::StopReason::UserRequest)
        .assert(ubos_manager::StopReason::OtaUpdate);
    assert_eq!(
        crate::rest::stop_state(false, Some(MiningState::ChainFailed), updating),
        (true, Some(ApiStopReason::OtaUpdate))
    );
}

#[test]
fn no_temperature_reason_leaves_the_stop_state_to_the_manager() {
    let none = ubos_manager::StopReasons::default();
    assert_eq!(
        crate::rest::stop_state(false, Some(MiningState::Running), none),
        (false, None)
    );
    let held = none.assert(ubos_manager::StopReason::UserRequest);
    assert_eq!(
        crate::rest::stop_state(false, Some(MiningState::Stopped), held),
        (true, Some(ApiStopReason::UserRequest))
    );
}

// ---------------------------------------------------------------------------
// The gates of `RestApiService::handle`
// ---------------------------------------------------------------------------

/// A session with a fresh CSRF token, as the cookie and token headers.
fn session_headers() -> (std::string::String, std::string::String) {
    // Seeded once, with a key no other module seeds with, so every test
    // draws tokens of its own. A seed per call would restart the stream,
    // and two tests running at once could draw the same session.
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(|| ubos_auth::csprng::seed_csprng([0x5au8; 32]));
    let token = ubos_auth::csprng::random_token();
    ubos_auth::session::create_session(token.clone());
    let csrf = ubos_auth::csrf::issue_csrf_token(&token);
    (
        std::format!("Cookie: session={token}"),
        std::format!("X-CSRF-Token: {csrf}"),
    )
}

rusty_fork_test! {
    #[test]
    fn a_peer_outside_the_allow_list_is_refused_before_its_credentials() {
        let wan = core::net::IpAddr::V4(core::net::Ipv4Addr::new(8, 8, 8, 8));
        let (status, response) = request(wan, Method::Get, "/api/info", &[BASIC_ROOT], &[]);
        assert_eq!(status, 401);
        assert!(
            response.contains("not in allowed network range"),
            "{response}"
        );
    }

    #[test]
    fn a_request_without_credentials_is_challenged() {
        let (status, response) = request(LAN_PEER, Method::Get, "/api/info", &[], &[]);
        assert_eq!(status, 401);
        assert!(response.contains("WWW-Authenticate: Basic"), "{response}");
    }

    #[test]
    fn basic_auth_reaches_the_routes() {
        let (status, _) = request(LAN_PEER, Method::Get, "/api/system/none", &[BASIC_ROOT], &[]);
        assert_eq!(status, 404);
    }

    #[test]
    fn a_basic_auth_change_needs_no_csrf_token() {
        let (status, _) = request(LAN_PEER, Method::Post, "/api/system/identify", &[BASIC_ROOT], &[]);
        assert_eq!(status, 200);
    }

    #[test]
    fn a_session_change_without_a_csrf_token_is_forbidden() {
        let (cookie, _) = session_headers();
        let (status, _) = request(LAN_PEER, Method::Post, "/api/system/identify", &[&cookie], &[]);
        assert_eq!(status, 403);
    }

    #[test]
    fn a_session_change_with_its_csrf_token_passes_once() {
        let (cookie, csrf) = session_headers();
        let headers = [cookie.as_str(), csrf.as_str()];
        let (first, _) = request(LAN_PEER, Method::Post, "/api/system/identify", &headers, &[]);
        let (replay, _) = request(LAN_PEER, Method::Post, "/api/system/identify", &headers, &[]);
        assert_eq!(first, 200);
        assert_eq!(replay, 403, "a CSRF token is good for one change");
    }

    // An oversized body is refused before the CSRF check, so it does not
    // use up the session's token.
    #[test]
    fn an_oversized_body_is_refused_without_using_the_csrf_token() {
        let (cookie, csrf) = session_headers();
        let headers = [cookie.as_str(), csrf.as_str()];
        let oversized = std::vec![b'x'; CONFIG_RESPONSE_BUFFER_SIZE + 1];
        let (refused, _) = request(
            LAN_PEER,
            Method::Post,
            "/api/system/identify",
            &headers,
            &oversized,
        );
        let (after, _) = request(LAN_PEER, Method::Post, "/api/system/identify", &headers, &[]);
        assert_eq!(refused, 413);
        assert_eq!(after, 200, "the token survives the refused request");
    }

    // A session starts an upload only with a CSRF token, and continues it
    // without one. The empty chunk reaches the chunk handler's own 400.
    #[test]
    fn only_the_first_ota_chunk_of_a_session_needs_a_csrf_token() {
        let (cookie, _) = session_headers();
        let path = "/api/system/OTA/chunk";
        let (start, _) = request(LAN_PEER, Method::Post, path, &[&cookie, "X-OTA-Offset: 0"], &[]);
        let (continuation, response) = request(
            LAN_PEER,
            Method::Post,
            path,
            &[&cookie, "X-OTA-Offset: 4096"],
            &[],
        );
        assert_eq!(start, 403);
        assert_eq!(continuation, 400);
        assert!(response.contains("empty chunk"), "{response}");
    }

    #[test]
    fn an_ota_chunk_without_a_valid_offset_is_refused() {
        let path = "/api/system/OTA/chunk";
        let (status, response) = request(
            LAN_PEER,
            Method::Post,
            path,
            &[BASIC_ROOT, "X-OTA-Offset: x"],
            &[1],
        );
        assert_eq!(status, 400);
        assert!(
            response.contains("X-OTA-Offset header missing or invalid"),
            "{response}"
        );
    }

    // The router drops a query string, and the handler takes the route from
    // the router. A chunk with a query string therefore reaches the chunk
    // handler and is not read into the body buffer, which it would overflow.
    #[test]
    fn an_ota_chunk_path_with_a_query_string_is_still_a_chunk_upload() {
        let (status, response) = request(
            LAN_PEER,
            Method::Post,
            "/api/system/OTA/chunk?attempt=2",
            &[BASIC_ROOT, "X-OTA-Offset: x"],
            &[1],
        );
        assert_eq!(status, 400);
        assert!(
            response.contains("X-OTA-Offset header missing or invalid"),
            "{response}"
        );
    }

    // Before a board installs its ring there is nothing to report, and
    // the body is still the whole envelope.
    #[test]
    fn events_without_a_ring_are_an_empty_list() {
        let (status, response) = request(LAN_PEER, Method::Get, "/api/system/events", &[BASIC_ROOT], &[]);
        assert_eq!(status, 200);
        assert_eq!(event_seqs(&response), std::vec::Vec::<u32>::new());
        assert!(response.contains("{\"events\":["), "{response}");
        assert!(response.contains("]}"), "{response}");
    }

    // The handler reads the ring in batches. More records than one batch
    // holds come out once each, oldest first.
    #[test]
    fn events_stream_every_record_across_batches() {
        record_events(RECORDED_EVENTS);
        let (status, response) = request(LAN_PEER, Method::Get, "/api/system/events", &[BASIC_ROOT], &[]);
        assert_eq!(status, 200);
        assert_eq!(
            event_seqs(&response),
            (1..=RECORDED_EVENTS).collect::<std::vec::Vec<u32>>()
        );
    }

    // `since` is the last record the client holds, so the answer starts
    // after it, and a client that holds everything gets an empty list.
    #[test]
    fn events_since_a_sequence_number_start_after_it() {
        record_events(RECORDED_EVENTS);
        let since = RECORDED_EVENTS - 2;
        let (_, newer) = request(
            LAN_PEER,
            Method::Get,
            &std::format!("/api/system/events?since={since}"),
            &[BASIC_ROOT],
            &[],
        );
        let (_, none) = request(
            LAN_PEER,
            Method::Get,
            &std::format!("/api/system/events?since={RECORDED_EVENTS}"),
            &[BASIC_ROOT],
            &[],
        );
        assert_eq!(event_seqs(&newer), [RECORDED_EVENTS - 1, RECORDED_EVENTS]);
        assert_eq!(event_seqs(&none), std::vec::Vec::<u32>::new());
    }
}

/// More records than the handler reads in one batch, and fewer than the
/// ring of [`record_events`] holds.
const RECORDED_EVENTS: u32 = 20;

/// Installs a ring and records `count` events in it. The caller runs in a
/// process of its own, because the ring is installed once.
fn record_events(count: u32) {
    let ring = std::boxed::Box::leak(std::boxed::Box::new(ubos_events::RetainedRing::<32>::new()));
    ubos_events::init(ring, || 0);
    for code in 0..count {
        ubos_events::record(code, ubos_events::Severity::Info, &[]);
    }
}

/// The `seq` of each record in a response, in the order the body lists
/// them. The body is chunked, so it is searched and not parsed.
fn event_seqs(response: &str) -> std::vec::Vec<u32> {
    response
        .split("\"seq\":")
        .skip(1)
        .map(|rest| {
            let digits = rest.split(',').next().expect("BUG: split yields one item");
            digits.parse().expect("BUG: seq is a decimal number")
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The routes behind the gates, each through the service
// ---------------------------------------------------------------------------

/// The body of every action route that only acknowledges.
const ACK: &str = "{\"message\":\"ack\"}";

/// The body of a route that accepted a change.
const OK: &str = "{\"ok\":true}";

/// Publishes the dangerous temperature flag as the thermal task of the
/// board does.
fn publish_dangerous(set: bool) {
    BOARD.with(|board| board.thermal.publish_dangerous(set));
}

/// Publish the missing control temperature flag as the thermal task of the
/// board does.
fn publish_missing_control(set: bool) {
    BOARD.with(|board| board.thermal.publish_missing_control(set));
}

/// Publish the lifecycle status of mining as the miner of the board does.
fn publish_mining_state(state: ubos_mining::MiningState) {
    BOARD.with(|board| ubos_mining::test_util::publish(&board.mining, state));
}

/// Whether the operator acknowledged the overheat stop since the last
/// call, as the thermal task of the board reads it.
fn overheat_acknowledged() -> bool {
    BOARD.with(|board| board.thermal.take_acknowledge())
}

/// The config the config task of the board committed.
fn committed() -> ubos_config::Config {
    embassy_futures::block_on(service().config.current())
}

/// Whether a reboot was requested since the last call. The reset task of
/// a board waits on the same call, which ends a flush delay after the
/// request, so the clock moves past that delay.
fn reboot_requested() -> bool {
    let mut wait = core::pin::pin!(ubos_core::reboot::wait_for_reboot_request());
    let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
    let _ = wait.as_mut().poll(&mut cx);
    embassy_time::MockDriver::get().advance(embassy_time::Duration::from_secs(1));
    wait.as_mut().poll(&mut cx).is_ready()
}

rusty_fork_test! {
    #[test]
    fn the_stop_route_stops_mining_on_the_request_of_the_operator() {
        let (status, response) = post("/api/system/stop", &[]);
        settle();
        assert_eq!((status, body(&response)), (200, ACK));
        assert_eq!(
            stop_reasons(),
            StopReasons::default().assert(StopReason::UserRequest)
        );
    }

    #[test]
    fn start_lifts_the_stop_of_the_operator() {
        post("/api/system/stop", &[]);
        settle();
        let (status, response) = post("/api/system/start", &[]);
        settle();
        assert_eq!((status, body(&response)), (200, ACK));
        assert!(stop_reasons().is_empty());
    }

    #[test]
    fn start_during_an_overheat_stop_is_refused_and_the_stop_stands() {
        publish_dangerous(true);
        post("/api/system/stop", &[]);
        settle();
        let (status, response) = post("/api/system/start", &[]);
        settle();
        assert_eq!(status, 409);
        assert!(response.contains("an overheat stop stands"), "{response}");
        assert_eq!(
            stop_reasons(),
            StopReasons::default().assert(StopReason::UserRequest)
        );
        assert!(!overheat_acknowledged());
    }

    #[test]
    fn start_during_the_missing_temperature_stop_is_refused_and_the_stop_stands() {
        post("/api/system/stop", &[]);
        settle();
        publish_mining_state(ubos_mining::MiningState::NoTemperature);
        let (status, response) = post("/api/system/start", &[]);
        settle();
        assert_eq!(status, 409);
        assert!(response.contains("no temperature reading"), "{response}");
        assert_eq!(
            stop_reasons(),
            StopReasons::default().assert(StopReason::UserRequest)
        );
    }

    #[test]
    fn start_starts_while_the_flag_of_thermal_is_set_on_a_stopped_board() {
        // The flag is also set on a good board with its rail off, so the
        // hold of mining decides and the flag does not.
        publish_missing_control(true);
        post("/api/system/stop", &[]);
        settle();
        publish_mining_state(ubos_mining::MiningState::Stopped);
        let (status, response) = post("/api/system/start", &[]);
        settle();
        assert_eq!((status, body(&response)), (200, ACK));
        assert!(stop_reasons().is_empty());
    }

    #[test]
    fn thermal_clear_acknowledges_the_overheat_stop_and_lifts_the_stop_of_the_operator() {
        publish_dangerous(true);
        post("/api/system/stop", &[]);
        settle();
        let (status, response) = post("/api/system/thermal/clear", &[]);
        settle();
        assert_eq!((status, body(&response)), (200, ACK));
        assert!(overheat_acknowledged());
        assert!(stop_reasons().is_empty());
    }

    // A cross-site link carries the session cookie on a `GET`, so a `GET`
    // on an action route must refuse and name the method the route takes.
    #[test]
    fn an_action_route_refuses_a_get_and_does_not_act() {
        let (stop, stop_response) = get("/api/system/stop");
        let (restart, _) = get("/api/system/restart");
        let (reset, _) = get("/api/system/factory_reset");
        settle();
        assert_eq!((stop, restart, reset), (405, 405, 405));
        assert!(stop_response.contains("Allow: POST\r\n"), "{stop_response}");
        assert!(stop_reasons().is_empty());
        assert!(!reboot_requested());
    }

    #[test]
    fn a_route_with_two_methods_names_both_when_it_refuses_a_third() {
        let (status, response) =
            request(LAN_PEER, Method::Delete, "/api/system/network", &[BASIC_ROOT], &[]);
        assert_eq!(status, 405);
        assert!(response.contains("Allow: GET, POST\r\n"), "{response}");
    }

    #[test]
    fn restart_acknowledges_and_requests_the_reboot() {
        let (status, response) = post("/api/system/restart", &[]);
        assert_eq!((status, body(&response)), (200, ACK));
        assert!(reboot_requested());
    }

    // The three stubs answer as the dashboard expects and must stay
    // without effect until they are implemented.
    #[test]
    fn the_stub_actions_acknowledge_and_change_nothing() {
        let before = committed();
        let (identify, identify_response) = post("/api/system/identify", &[]);
        let (dismiss, dismiss_response) = post("/api/system/blockFound/dismiss", &[]);
        let (patch, patch_response) = request(
            LAN_PEER,
            Method::Patch,
            "/api/system",
            &[BASIC_ROOT],
            b"{\"hostname\":\"rig\"}",
        );
        settle();
        assert_eq!((identify, body(&identify_response)), (200, ACK));
        assert_eq!((dismiss, body(&dismiss_response)), (200, ACK));
        assert_eq!((patch, body(&patch_response)), (200, ACK));
        assert!(stop_reasons().is_empty());
        assert!(!reboot_requested());
        assert_eq!(committed(), before);
    }

    // The reset drops the operator's settings, ends the session that asked
    // for it and reboots, in one request.
    #[test]
    fn factory_reset_restores_the_defaults_ends_every_session_and_reboots() {
        let defaults = committed();
        post("/api/system/network", &network_body(&ubos_config::NetworkMode::Dhcp, "rig", false));
        settle();
        assert_eq!(committed().network.hostname.as_str(), "rig");
        let (cookie, csrf) = session_headers();
        let (before, _) = request(LAN_PEER, Method::Get, "/api/info", &[&cookie], &[]);
        assert_eq!(before, 200);

        let (status, response) = request(
            LAN_PEER,
            Method::Post,
            "/api/system/factory_reset",
            &[&cookie, &csrf],
            &[],
        );
        settle();

        assert_eq!((status, body(&response)), (200, ACK));
        assert_eq!(committed(), defaults);
        assert!(reboot_requested());
        let (after, _) = request(LAN_PEER, Method::Get, "/api/info", &[&cookie], &[]);
        assert_eq!(after, 401, "the session outlived the reset");
    }
}

// --- the network routes ---

/// The body of a `POST /api/system/network` for `mode`.
fn network_body(
    mode: &ubos_config::NetworkMode,
    hostname: &str,
    confirm: bool,
) -> std::vec::Vec<u8> {
    let mut mode_json = [0u8; 128];
    let len = serde_json_core::to_slice(mode, &mut mode_json).expect("a mode fits the probe");
    let mode_json = std::str::from_utf8(&mode_json[..len]).expect("serde_json_core emits UTF-8");
    std::format!(
        "{{\"mode\":{mode_json},\"hostname\":\"{hostname}\",\"confirm_after_switch\":{confirm}}}"
    )
    .into_bytes()
}

/// A static address that passes the validation.
fn static_mode() -> ubos_config::NetworkMode {
    ubos_config::NetworkMode::Static {
        address: [10, 0, 0, 2],
        prefix_len: 24,
        gateway: [10, 0, 0, 1],
        dns: heapless::Vec::new(),
    }
}

/// Asks for a static address with the confirm window, and lets the config
/// task arm the preview.
fn preview_static() -> (u16, std::string::String) {
    let answer = post(
        "/api/system/network",
        &network_body(&static_mode(), "rig", true),
    );
    settle();
    answer
}

rusty_fork_test! {
    // A wrong static address strands the board, and a change with no
    // window is stored at once, so a reboot does not recover it.
    #[test]
    fn a_static_change_without_the_confirm_window_is_refused() {
        let before = committed();
        let (status, response) =
            post("/api/system/network", &network_body(&static_mode(), "rig", false));
        settle();
        assert_eq!(status, 400);
        assert_eq!(
            body(&response),
            "{\"message\":\"static address changes require the confirm window\"}"
        );
        assert_eq!(committed(), before);
        assert!(get("/api/system/network").1.contains("\"pending\":false"));
    }

    #[test]
    fn a_dhcp_change_without_the_confirm_window_is_committed_at_once() {
        let (status, response) = post(
            "/api/system/network",
            &network_body(&ubos_config::NetworkMode::Dhcp, "rig", false),
        );
        settle();
        assert_eq!((status, body(&response)), (200, OK));
        assert_eq!(committed().network.hostname.as_str(), "rig");
        assert!(get("/api/system/network").1.contains("\"mode\":\"dhcp\",\"pending\":false"));
    }

    // The status reports the previewed mode while the committed network
    // is still the old one, and the confirm commits the preview.
    #[test]
    fn a_static_change_is_a_preview_until_the_operator_confirms_it() {
        let (status, response) = preview_static();
        assert_eq!((status, body(&response)), (200, OK));
        let window = service().config.pending_seconds_remaining();
        assert!(window > 0);
        let (_, pending) = get("/api/system/network");
        assert!(
            pending.contains(&std::format!(
                "\"mode\":\"static\",\"pending\":true,\"seconds_remaining\":{window},"
            )),
            "{pending}"
        );
        assert!(
            get("/api/info").1.contains(&std::format!("\"net_confirm_seconds\":{window},")),
            "the dashboard reads the countdown from /api/info"
        );
        assert_eq!(committed().network.mode, ubos_config::NetworkMode::Dhcp);

        let (status, response) = post("/api/system/network/confirm", &[]);
        settle();

        assert_eq!((status, body(&response)), (200, ACK));
        assert_eq!(committed().network.mode, static_mode());
        assert_eq!(committed().network.hostname.as_str(), "rig");
        let (_, settled) = get("/api/system/network");
        assert!(
            settled.contains("\"mode\":\"static\",\"pending\":false,\"seconds_remaining\":0,"),
            "{settled}"
        );
    }

    #[test]
    fn a_reverted_preview_leaves_the_committed_network() {
        let before = committed();
        preview_static();
        let (status, response) = post("/api/system/network/revert", &[]);
        settle();
        assert_eq!((status, body(&response)), (200, ACK));
        assert_eq!(committed(), before);
        let (_, settled) = get("/api/system/network");
        assert!(settled.contains("\"mode\":\"dhcp\",\"pending\":false"), "{settled}");
    }

    #[test]
    fn a_preview_that_nobody_confirms_stops_being_reported_when_its_window_ends() {
        preview_static();
        let window = service().config.pending_seconds_remaining();
        embassy_time::MockDriver::get().advance(embassy_time::Duration::from_secs(window));
        settle();
        let (_, settled) = get("/api/system/network");
        assert!(settled.contains("\"mode\":\"dhcp\",\"pending\":false"), "{settled}");
        assert_eq!(committed().network.mode, ubos_config::NetworkMode::Dhcp);
    }

    #[test]
    fn a_network_change_that_does_not_parse_or_validate_is_refused() {
        let before = committed();
        let (unparsed, unparsed_response) = post("/api/system/network", b"{\"mode\":");
        let (invalid, invalid_response) = post(
            "/api/system/network",
            &network_body(&ubos_config::NetworkMode::Dhcp, "-rig", true),
        );
        settle();
        assert_eq!(unparsed, 400);
        assert_eq!(body(&unparsed_response), "{\"message\":\"invalid JSON\"}");
        assert_eq!(invalid, 400);
        assert_eq!(
            body(&invalid_response),
            "{\"message\":\"network.hostname must not start or end with a hyphen\"}"
        );
        assert_eq!(committed(), before);
        assert_eq!(service().config.pending_seconds_remaining(), 0);
    }

    // A command the config task has no room for must not answer as if it
    // took effect, so the operator retries.
    #[test]
    fn a_network_command_that_finds_the_queue_full_answers_busy() {
        while service().config.try_send(ubos_config::Message::RevertNetwork) {}
        let (apply, apply_response) = post(
            "/api/system/network",
            &network_body(&ubos_config::NetworkMode::Dhcp, "rig", false),
        );
        let (confirm, _) = post("/api/system/network/confirm", &[]);
        let (revert, _) = post("/api/system/network/revert", &[]);
        settle();
        assert_eq!((apply, confirm, revert), (503, 503, 503));
        assert_eq!(body(&apply_response), "{\"message\":\"busy, retry\"}");
        assert_eq!(committed().network.hostname.as_str(), "");
    }

    #[test]
    fn the_network_status_reports_the_address_the_stack_runs_on() {
        let (_, down) = get("/api/system/network");
        assert!(
            down.contains("\"address\":null,\"prefix_len\":null,\"gateway\":null,\"dns\":[]}"),
            "{down}"
        );
        let live = embassy_net::StaticConfigV4 {
            address: embassy_net::Ipv4Cidr::new(embassy_net::Ipv4Address::new(10, 0, 0, 2), 24),
            gateway: Some(embassy_net::Ipv4Address::new(10, 0, 0, 1)),
            dns_servers: core::iter::once(embassy_net::Ipv4Address::new(10, 0, 0, 53)).collect(),
        };
        service().stack.set_config_v4(embassy_net::ConfigV4::Static(live));
        let (_, up) = get("/api/system/network");
        assert!(
            up.contains(
                "\"address\":[10,0,0,2],\"prefix_len\":24,\"gateway\":[10,0,0,1],\"dns\":[[10,0,0,53]]}"
            ),
            "{up}"
        );
    }
}

// --- /api/config ---

/// `admin:secret` as a Basic authorization value.
const BASIC_ADMIN: &str = "Authorization: Basic YWRtaW46c2VjcmV0";

rusty_fork_test! {
    #[test]
    fn the_served_config_leaves_the_api_password_out() {
        assert!(!committed().api.password.is_empty());
        let (status, response) = get("/api/config");
        assert_eq!(status, 200);
        assert!(
            response.contains("\"api\":{\"username\":\"root\",\"password\":\"\"}"),
            "{response}"
        );
    }

    // The dashboard posts the body it was served, with the blank password,
    // and that must change nothing.
    #[test]
    fn the_served_config_is_accepted_back_and_changes_nothing() {
        let before = committed();
        let (_, served) = get("/api/config");
        let (status, response) = post("/api/config", body(&served).as_bytes());
        settle();
        assert_eq!((status, body(&response)), (200, OK));
        assert_eq!(committed(), before);
    }

    #[test]
    fn a_config_update_with_a_blank_password_keeps_the_stored_one() {
        let stored = committed().api.password;
        let (status, _) = post(
            "/api/config",
            b"{\"api\":{\"username\":\"admin\",\"password\":\"\"}}",
        );
        settle();
        assert_eq!(status, 200);
        assert_eq!(committed().api.username.as_str(), "admin");
        assert_eq!(committed().api.password, stored);
    }

    // The credential sync runs beside the config task, so the change
    // holds from the next request on and the old pair is locked out.
    #[test]
    fn a_credential_change_locks_out_the_old_credentials() {
        let (status, _) = post(
            "/api/config",
            b"{\"api\":{\"username\":\"admin\",\"password\":\"secret\"}}",
        );
        settle();
        assert_eq!(status, 200);
        assert_eq!(get("/api/info").0, 401);
        assert_eq!(request(LAN_PEER, Method::Get, "/api/info", &[BASIC_ADMIN], &[]).0, 200);
    }

    #[test]
    fn a_config_update_that_does_not_parse_or_validate_is_refused() {
        let before = committed();
        let (unparsed, unparsed_response) = post("/api/config", b"{\"api\":");
        let (invalid, invalid_response) = post(
            "/api/config",
            b"{\"api\":{\"username\":\"\",\"password\":\"\"}}",
        );
        settle();
        assert_eq!(unparsed, 400);
        assert_eq!(
            body(&unparsed_response),
            "{\"message\":\"invalid config update JSON\"}"
        );
        assert_eq!(invalid, 400);
        assert_eq!(
            body(&invalid_response),
            "{\"message\":\"api.username must not be empty\"}"
        );
        assert_eq!(committed(), before);
    }

    #[test]
    fn a_rejected_config_update_records_its_cause() {
        ubos_events::test_util::install();
        post("/api/config", b"{\"api\":");
        post("/api/config", b"{\"api\":{\"username\":\"\",\"password\":\"\"}}");
        post("/api/config", &std::vec![b'x'; CONFIG_RESPONSE_BUFFER_SIZE + 1]);
        settle();
        let causes: std::vec::Vec<u8> = ubos_events::test_util::records_after(0)
            .iter()
            .map(|record| record.args[0])
            .collect();
        assert_eq!(
            causes,
            [
                ConfigRejection::Json.code(),
                ConfigRejection::Value.code(),
                ConfigRejection::TooLarge.code(),
            ]
        );
    }

    #[test]
    fn a_wrong_method_is_405_and_an_unknown_path_is_404() {
        let (info, info_response) = request(LAN_PEER, Method::Put, "/api/info", &[BASIC_ROOT], &[]);
        let (config, config_response) =
            request(LAN_PEER, Method::Delete, "/api/config", &[BASIC_ROOT], &[]);
        let (unknown, _) = get("/api/pools");
        assert_eq!((info, config, unknown), (405, 405, 404));
        assert!(info_response.contains("Allow: GET\r\n"), "{info_response}");
        assert!(config_response.contains("Allow: GET, POST\r\n"), "{config_response}");
    }

    // The router drops a query string on every path, so the bare system
    // path and a dashboard path answer with one as they do without.
    #[test]
    fn a_query_string_does_not_change_the_route() {
        let (unknown, _) = get("/api/system/unknown?verbose=1");
        let (patch, patch_response) = request(
            LAN_PEER,
            Method::Patch,
            "/api/system?verbose=1",
            &[BASIC_ROOT],
            b"{}",
        );
        let (info, _) = get("/api/info?verbose=1");
        assert_eq!(unknown, 404);
        assert_eq!((patch, body(&patch_response)), (200, ACK));
        assert_eq!(info, 200);
    }
}

// --- the uploads and the session watchdog ---

/// One sector of an image, which is larger than the buffer the service
/// reads a body into.
const SECTOR: [u8; crate::system::OTA_CHUNK_SIZE] = [0; crate::system::OTA_CHUNK_SIZE];

/// Uploads the first chunk of an image through the service, and lets the
/// manager handle the stop.
fn upload_first_chunk(headers: &[&str]) -> (u16, std::string::String) {
    let mut all = std::vec![BASIC_ROOT, "X-OTA-Offset: 0"];
    all.extend_from_slice(headers);
    let answer = request(
        LAN_PEER,
        Method::Post,
        "/api/system/OTA/chunk",
        &all,
        &SECTOR,
    );
    settle();
    answer
}

/// The session watchdog as a board spawns it.
fn watchdog() -> Task {
    std::boxed::Box::pin(async {
        crate::rest::run_ota_session_watchdog(service().manager).await;
    })
}

/// Lets `watchdog` run its check at the end of one idle window.
fn idle_window(watchdog: &mut Task) {
    poll(watchdog);
    embassy_time::MockDriver::get().advance(super::OTA_SESSION_IDLE_TIMEOUT);
    poll(watchdog);
}

/// The phase of the upload session.
fn ota_phase() -> OtaPhase {
    crate::ota::ota_session().snapshot().phase
}

/// The stop mask of a board that only an upload holds.
fn ota_stop() -> StopReasons {
    StopReasons::default().assert(StopReason::OtaUpdate)
}

rusty_fork_test! {
    // Both upload routes read the connection themselves. A body the
    // service read first would be refused as too large for its buffer.
    #[test]
    fn a_body_larger_than_the_body_buffer_reaches_the_upload_handlers() {
        let (image, image_response) = post("/api/system/OTA", &SECTOR);
        let (chunk, chunk_response) = upload_first_chunk(&[]);
        assert_eq!(image, 501);
        assert!(image_response.contains("OTA not available on this board"), "{image_response}");
        assert_eq!(chunk, 501);
        assert!(chunk_response.contains("OTA not available on this board"), "{chunk_response}");
        assert!(stop_reasons().is_empty());
    }

    #[test]
    fn a_first_chunk_starts_the_session_and_keeps_mining_stopped() {
        register(MockOtaTarget::succeeds());
        let (status, response) = upload_first_chunk(&[]);
        assert_eq!(status, 200);
        assert_eq!(
            body(&response),
            std::format!("{{\"ok\":true,\"next\":{}}}", SECTOR.len())
        );
        assert_eq!(ota_phase(), OtaPhase::Uploading);
        assert_eq!(stop_reasons(), ota_stop());
    }

    // The mock's reboot panics, which is how the test sees that the
    // header reached the handler as the end of the image.
    #[test]
    fn a_chunk_with_the_final_header_reboots_into_the_image() {
        register(MockOtaTarget::succeeds());
        let reached = std::panic::catch_unwind(|| upload_first_chunk(&["X-OTA-Final: 1"]));
        let panic = reached.expect_err("the handler returned without a reboot");
        let message = panic_message(&*panic);
        assert!(message.contains("reboot_into_new reached"), "{message}");
        assert_eq!(ota_phase(), OtaPhase::Rebooting);
    }

    // A client that vanished mid-upload must not leave the board stopped.
    // The first window sees the chunk that arrived, and the second sees
    // no progress.
    #[test]
    fn the_watchdog_aborts_an_upload_that_stopped_and_starts_mining() {
        let mock = MockOtaTarget::succeeds();
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        upload_first_chunk(&[]);
        assert_eq!(stop_reasons(), ota_stop());
        let mut watchdog = watchdog();

        idle_window(&mut watchdog);
        assert_eq!(aborts.load(Ordering::Relaxed), 0);
        idle_window(&mut watchdog);
        settle();

        assert_eq!(aborts.load(Ordering::Relaxed), 1);
        assert_eq!(ota_phase(), OtaPhase::Idle);
        assert!(stop_reasons().is_empty());
    }

    #[test]
    fn the_watchdog_leaves_an_upload_that_still_gets_chunks() {
        let mock = MockOtaTarget::succeeds();
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        upload_first_chunk(&[]);
        let mut watchdog = watchdog();

        let sector = u32::try_from(SECTOR.len()).expect("a sector length fits u32");
        for chunk in 2..5 {
            idle_window(&mut watchdog);
            crate::ota::ota_session().chunk_written(chunk * sector);
        }
        settle();

        assert_eq!(aborts.load(Ordering::Relaxed), 0);
        assert_eq!(ota_phase(), OtaPhase::Uploading);
        assert_eq!(stop_reasons(), ota_stop());
    }

    // A handler that holds the target is writing a chunk and cleans up
    // after itself, so the watchdog waits for the window after it.
    #[test]
    fn the_watchdog_waits_while_a_handler_holds_the_target() {
        let mock = MockOtaTarget::succeeds();
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        upload_first_chunk(&[]);
        let mut watchdog = watchdog();
        idle_window(&mut watchdog);

        let held = embassy_futures::block_on(crate::ota::target_mutex().lock());
        idle_window(&mut watchdog);
        settle();
        assert_eq!(aborts.load(Ordering::Relaxed), 0);
        assert_eq!(stop_reasons(), ota_stop());
        drop(held);
        poll(&mut watchdog);
        assert_eq!(
            aborts.load(Ordering::Relaxed),
            0,
            "the watchdog acts at the end of a window and not when the target is free"
        );

        idle_window(&mut watchdog);
        settle();
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
        assert!(stop_reasons().is_empty());
    }

    // The one-request upload and a failed session hold the stop with no
    // chunk session open, and the watchdog must not end it for them.
    #[test]
    fn the_watchdog_ends_no_stop_while_no_chunk_session_is_open() {
        embassy_futures::block_on(service().manager.send(Message::OtaBegin));
        settle();
        let mut watchdog = watchdog();
        idle_window(&mut watchdog);
        idle_window(&mut watchdog);
        settle();
        assert_eq!(ota_phase(), OtaPhase::Idle);
        assert_eq!(stop_reasons(), ota_stop());
    }
}

// --- the routes that only read ---

/// `value` as the JSON a handler serializes it to.
fn json<V: serde::Serialize>(value: &V) -> std::string::String {
    let mut buffer = [0u8; 1024];
    let len = serde_json_core::to_slice(value, &mut buffer).expect("the value fits the probe");
    std::string::String::from(
        std::str::from_utf8(&buffer[..len]).expect("serde_json_core emits UTF-8"),
    )
}

/// A definition that takes every argument width. It stands in the link
/// section of the catalog, as the definitions of the `events!` macro do,
/// because the macro takes a unit by the name of its type.
#[used]
#[unsafe(link_section = "ubos_events")]
static EVERY_WIDTH: ubos_events::EventDef = ubos_events::EventDef {
    code: 7,
    severity: ubos_events::Severity::Warn,
    fmt: "every width {} {} {} {} {} {} {} {} {} {} {}",
    args: &[
        ubos_events::ArgWidth::U8,
        ubos_events::ArgWidth::U16,
        ubos_events::ArgWidth::U32,
        ubos_events::ArgWidth::I8,
        ubos_events::ArgWidth::I16,
        ubos_events::ArgWidth::I32,
        ubos_events::ArgWidth::Temperature,
        ubos_events::ArgWidth::Frequency,
        ubos_events::ArgWidth::Voltage,
        ubos_events::ArgWidth::Power,
        ubos_events::ArgWidth::Efficiency,
    ],
};

rusty_fork_test! {
    #[test]
    fn system_info_reports_the_board_as_it_stands() {
        let (status, idle) = get("/api/system/info");
        assert_eq!(status, 200);
        for field in [
            "\"boardName\":\"test\",\"build\":\"test\",\"hostname\":\"test\",",
            "\"ip\":\"\",\"time\":\"\",\"asicCount\":1,\"asicModel\":\"TEST\",",
            "\"ota\":null,\"miningState\":null,\"stopped\":false,\"stopReason\":null,",
        ] {
            assert!(idle.contains(field), "{field} is not in {idle}");
        }

        post("/api/system/stop", &[]);
        post("/api/system/network", &network_body(&ubos_config::NetworkMode::Dhcp, "rig", false));
        settle();
        BOARD.with(|board| {
            board.net.set_ipv4(embassy_net::Ipv4Address::new(10, 0, 0, 2));
            board.net.set_mac([2, 0, 0, 0, 0, 0xab]);
            board.net.set_ntp_offset(NTP_OFFSET);
        });

        let (_, stopped) = get("/api/system/info");
        for field in [
            "\"hostname\":\"rig\",",
            "\"ip\":\"10.0.0.2\",\"time\":\"01:01:01 UTC\",",
            "\"stopped\":true,\"stopReason\":\"userRequest\",",
        ] {
            assert!(stopped.contains(field), "{field} is not in {stopped}");
        }
        let (_, dashboard) = get("/api/info");
        for field in [
            "\"stopped\":true,\"stop_reason\":\"userRequest\",",
            "\"ip\":\"10.0.0.2\",\"mac\":\"02:00:00:00:00:ab\",\"time\":\"01:01:01 UTC\",",
        ] {
            assert!(dashboard.contains(field), "{field} is not in {dashboard}");
        }
        let (_, statistics) = get("/api/system/statistics");
        assert!(
            statistics.contains(&std::format!("{{\"currentTimestamp\":{},", NTP_OFFSET * 1000)),
            "{statistics}"
        );
    }

    #[test]
    fn system_info_lists_the_speed_of_each_fan_that_cooling_published() {
        let (_, idle) = get("/api/system/info");
        assert!(idle.contains("\"fanSpeedsRpm\":[],"), "{idle}");

        BOARD.with(|board| {
            board.cooling.publish_speeds(
                FanPwm::from_percent(70),
                &[FanRpm::from_rpm(1200), FanRpm::from_rpm(3400)],
            );
        });

        let (_, cooled) = get("/api/system/info");
        assert!(
            cooled.contains(
                "\"fanSpeedsRpm\":[1200,3400],\"fanPwmPercent\":70,"
            ),
            "{cooled}"
        );
        let (_, dashboard) = get("/api/info");
        assert!(dashboard.contains("\"fan_rpm\":3400,"), "{dashboard}");
    }

    // The dashboard shows an upload and what the last reset did to one
    // from this block, which is read without the lock an upload holds.
    #[test]
    fn the_dashboard_info_reports_the_image_the_upload_and_the_last_reset() {
        register(MockOtaTarget::succeeds());
        crate::ota::publish_reset_diag(
            ResetReason::WatchdogTimeout,
            true,
            8192,
            OtaWritePhase::None,
        );

        let (_, idle) = get("/api/info");
        let image = std::format!(
            "\"ota\":{{\"runningSlot\":\"MOCK\",\
             \"hasPreviousImage\":false,\"maxImageBytes\":{},",
            crate::system::OTA_MAX_IMAGE_BYTES
        );
        assert!(idle.contains(&image), "{idle}");
        assert!(
            idle.contains(
                "\"phase\":\"idle\",\"bytesWritten\":0,\"chunks\":0,\"lastError\":0,\
                 \"resetReason\":\"watchdogTimeout\",\"resetOtaActive\":true,\
                 \"resetOtaOffset\":8192,\"resetWritePhase\":\"none\"}"
            ),
            "{idle}"
        );
        assert!(get("/api/system/info").1.contains("\"ota\":{\"runningSlot\":\"MOCK\","));

        upload_first_chunk(&[]);
        let (_, uploading) = get("/api/info");
        assert!(
            uploading.contains(&std::format!(
                "\"phase\":\"uploading\",\"bytesWritten\":{},\"chunks\":1,",
                SECTOR.len()
            )),
            "{uploading}"
        );

        // The breadcrumb a boot reads back is a raw register value, and a
        // value no phase has reads as no write in progress.
        for (breadcrumb, phase) in [(1, "inFlash"), (2, "flashDone"), (3, "panic"), (4, "none")] {
            crate::ota::publish_reset_diag(
                ResetReason::WatchdogTimeout,
                true,
                8192,
                OtaWritePhase::from_u32(breadcrumb),
            );
            let (_, info) = get("/api/info");
            assert!(
                info.contains(&std::format!("\"resetWritePhase\":\"{phase}\"}}")),
                "breadcrumb {breadcrumb}: {info}"
            );
        }
    }

    // The dashboard takes the limits of its inputs from these routes, so
    // each serves the value the config validates against.
    #[test]
    fn the_bounds_routes_serve_the_bounds_the_config_validates_against() {
        let (_, asic) = get("/api/system/asic");
        let (_, thermal) = get("/api/system/thermal");
        let (_, cooling) = get("/api/system/cooling");
        assert_eq!(body(&asic), json(&MINING_INFO));
        assert_eq!(body(&thermal), json(&THERMAL_INFO));
        assert_eq!(body(&cooling), json(&ubos_config::COOLING_INFO));
    }

    #[test]
    fn the_routes_with_nothing_to_report_serve_their_empty_bodies() {
        let (_, temperature) = get("/api/system/temperature");
        let (_, statistics) = get("/api/system/statistics");
        let (_, scoreboard) = get("/api/system/scoreboard");
        assert_eq!(
            body(&temperature),
            "{\"chipMax\":null,\"chipMin\":null,\"chipMean\":null,\
             \"hashboardMax\":null,\"hashboardMin\":null,\"hashboardMean\":null,\
             \"ambient\":null,\"controlSource\":null}"
        );
        assert_eq!(
            body(&statistics),
            "{\"currentTimestamp\":0,\"labels\":[\"hashrate\",\"temperature\",\
             \"fan_rpm\",\"fan_pwm\",\"power_mw\"],\"statistics\":[]}"
        );
        assert_eq!(body(&scoreboard), "[]");
    }

    #[test]
    fn the_pools_route_serves_one_entry_for_each_pool_slot() {
        let (_, pools) = get("/api/system/pools");
        let entry = "{\"sharesAccepted\":0,\"sharesRejected\":0,\
                     \"workAccepted\":0,\"workRejected\":0}";
        let entries = [entry; ubos_config::POOL_SLOTS].join(",");
        assert_eq!(body(&pools), std::format!("[{entries}]"));
    }

    #[test]
    fn the_routes_this_platform_lacks_answer_501() {
        let (scan, scan_response) = get("/api/system/wifi/scan");
        let (www, www_response) = post("/api/system/OTAWWW", &[]);
        let unsupported = "{\"message\":\"unsupported on this platform\"}";
        assert_eq!((scan, body(&scan_response)), (501, unsupported));
        assert_eq!((www, body(&www_response)), (501, unsupported));
    }

    // No list names a crate, so the catalog holds the events of this crate
    // and of each crate it links without a call that installs them.
    #[test]
    fn the_event_catalog_holds_the_events_of_the_linked_crates() {
        let (status, response) = get("/api/system/events/catalog");
        assert_eq!(status, 200);
        let catalog = chunked_body(&response);
        assert!(catalog.starts_with("[{") && catalog.ends_with("}]"), "{catalog}");
        for fmt in ["User stopped mining", "Miner reset", "User logged in"] {
            assert_eq!(catalog.matches(fmt).count(), 1, "{fmt}");
        }
    }

    // The dashboard decodes each record by the widths its definition
    // lists, so every width must reach it under its own name.
    #[test]
    fn the_event_catalog_lists_a_definition_with_its_argument_widths() {
        let (status, response) = get("/api/system/events/catalog");
        assert_eq!(status, 200);
        assert!(
            chunked_body(&response).contains(
                "{\"code\":7,\"sev\":\"warn\",\
                 \"fmt\":\"every width {} {} {} {} {} {} {} {} {} {} {}\",\
                 \"args\":[\"u8\",\"u16\",\"u32\",\"i8\",\"i16\",\"i32\",\"temperature\",\
                 \"frequency\",\"voltage\",\"power\",\"efficiency\"]}"
            ),
            "{}",
            EVERY_WIDTH.fmt
        );
    }
}

/// The clock offset the info test publishes: one day, one hour, one
/// minute and one second after the epoch.
const NTP_OFFSET: u64 = 86_400 + 3_661;

/// The body of a chunked response, with the chunk framing taken out.
fn chunked_body(response: &str) -> std::string::String {
    let mut rest = body(response);
    let mut joined = std::string::String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size, 16).expect("BUG: a chunk states its size in hex");
        joined.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    joined
}
