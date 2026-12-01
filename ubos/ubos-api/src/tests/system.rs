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

//! Tests for `system::route`, for the bodies the system routes
//! serialize, and for every exit of the two upload handlers, driven on
//! the board of the service tests.

// The crate is `#![no_std]`; explicitly opt back into std for the
// test harness so we can allocate buffers and use Vec.
extern crate std;

use core::pin::pin;
use core::task::{Context, Poll, Waker};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rusty_fork::rusty_fork_test;
use ubos_core::units::{FanPwm, FanRpm, Frequency, Hashrate, Shares, Voltage};
use ubos_manager::{PauseReason, PauseReasons};

use crate::board::{
    HEADER_BUFFER_SIZE, answer, connect, panic_message, pause_reasons, raw_request, service, settle,
};
use crate::mock_ota::{MockOtaTarget, register};
use crate::ota::OtaError;
use crate::system::{DispatchOutcome, OTA_CHUNK_SIZE, Route, route};
use ubos_http::mock::MockSocket;
use ubos_manager::{Message, run_manager};

// ---------------------------------------------------------------------------
// Test infrastructure
// ---------------------------------------------------------------------------

/// Drive `handle_ota_chunk` on the board and return the status code.
///
/// `body` travels under a `Content-Length` of `content_length_header`.
/// `handler_content_length` is separate, because the header must parse
/// for the connection while the argument is what the REST layer passed;
/// `None` drives the absent-header path.
fn run_chunk_handler(
    content_length_header: usize,
    body: &[u8],
    handler_content_length: Option<u64>,
    ota_offset: u64,
    ota_final: bool,
) -> u16 {
    let request = raw_request(
        "POST",
        "/api/system/OTA/chunk",
        content_length_header,
        &[],
        body,
    );
    let service = service();
    embassy_futures::block_on(async {
        let mut header_buffer = [0u8; HEADER_BUFFER_SIZE];
        let mut connection = connect(&mut header_buffer, &request).await;
        crate::system::handle_ota_chunk(
            &mut connection,
            handler_content_length,
            ota_offset,
            ota_final,
            service.manager,
            service.mining,
            service.config,
        )
        .await
        .expect("BUG: handle_ota_chunk returned Err on mock socket");
        answer(connection).0
    })
}

/// Drive `handle_ota_chunk` at offset 0 as [`run_chunk_handler`] does,
/// then let the manager of the board handle what the handler sent.
/// Returns the status and the pause mask, which says whether the handler
/// left mining stopped.
fn run_first_chunk_then_manager(
    content_length_header: usize,
    body: &[u8],
    handler_content_length: Option<u64>,
    ota_final: bool,
) -> (u16, PauseReasons) {
    let status = run_chunk_handler(
        content_length_header,
        body,
        handler_content_length,
        0,
        ota_final,
    );
    settle();
    (status, pause_reasons())
}

/// The `bytes_written` the registered OTA target reports.
fn registered_bytes_written() -> Option<usize> {
    embassy_futures::block_on(async {
        crate::ota::target_mutex()
            .lock()
            .await
            .as_deref()
            .and_then(crate::ota::OtaTarget::bytes_written)
    })
}

/// One whole sector, which every chunk but the last must be.
const SECTOR: [u8; OTA_CHUNK_SIZE] = [0; OTA_CHUNK_SIZE];

/// The length of [`SECTOR`] as the REST layer parses it.
const SECTOR_LENGTH: Option<u64> = Some(OTA_CHUNK_SIZE as u64);

/// The pause mask of a board that only an upload holds.
fn ota_pause() -> PauseReasons {
    PauseReasons::default().assert(PauseReason::OtaUpdate)
}

// ---------------------------------------------------------------------------
// Route tests (unchanged)
// ---------------------------------------------------------------------------

/// Each row covers the accepted method and the other-method rejection.
const ROUTES: &[(&str, &str, Route)] = &[
    ("GET", "/api/system/info", Route::SystemInfo),
    ("GET", "/api/system/asic", Route::SystemAsic),
    ("GET", "/api/system/thermal", Route::SystemThermal),
    ("GET", "/api/system/temperature", Route::SystemTemperature),
    ("GET", "/api/system/cooling", Route::SystemCooling),
    ("GET", "/api/system/statistics", Route::SystemStatistics),
    ("GET", "/api/system/scoreboard", Route::SystemScoreboard),
    ("GET", "/api/system/events", Route::SystemEvents),
    (
        "GET",
        "/api/system/events/catalog",
        Route::SystemEventsCatalog,
    ),
    ("GET", "/api/system/wifi/scan", Route::SystemWifiScan),
    ("POST", "/api/system/OTA", Route::SystemOta),
    ("POST", "/api/system/OTA/chunk", Route::SystemOtaChunk),
    ("POST", "/api/system/OTAWWW", Route::SystemOtaWww),
    ("POST", "/api/system/pause", Route::PauseAck),
    ("POST", "/api/system/resume", Route::ResumeAck),
    ("POST", "/api/system/thermal/clear", Route::ThermalClearAck),
    ("POST", "/api/system/restart", Route::RestartAck),
    ("POST", "/api/system/identify", Route::IdentifyAck),
    (
        "POST",
        "/api/system/blockFound/dismiss",
        Route::BlockFoundDismissAck,
    ),
    ("POST", "/api/system/factory_reset", Route::FactoryReset),
    ("PATCH", "/api/system", Route::PatchSystem),
    ("POST", "/api/system/network/confirm", Route::NetworkConfirm),
    ("POST", "/api/system/network/revert", Route::NetworkRevert),
];

#[test]
fn route_table_handles_matching_method_and_rejects_others() {
    // The alternative verb always differs from the row's, so it exercises
    // the 405 path.
    for (allowed, path, expected) in ROUTES {
        assert_eq!(
            route(allowed, path),
            DispatchOutcome::Handled(*expected),
            "{allowed} {path} should be Handled",
        );
        let wrong = match *allowed {
            "GET" => "POST",
            "POST" | "PATCH" => "GET",
            other => panic!("test table needs an alternative for method {other}"),
        };
        assert_eq!(
            route(wrong, path),
            DispatchOutcome::MethodNotAllowed { allowed },
            "{wrong} {path} should be MethodNotAllowed (allowed={allowed})",
        );
    }
}

#[test]
fn route_network_dispatches_both_methods() {
    // Two accepted methods, so it cannot live in the single-method table.
    assert_eq!(
        route("GET", "/api/system/network"),
        DispatchOutcome::Handled(Route::NetworkGet),
    );
    assert_eq!(
        route("POST", "/api/system/network"),
        DispatchOutcome::Handled(Route::NetworkPost),
    );
    assert_eq!(
        route("PATCH", "/api/system/network"),
        DispatchOutcome::MethodNotAllowed {
            allowed: "GET, POST",
        },
    );
}

#[test]
fn route_unknown_system_subpath_not_found() {
    assert_eq!(
        route("GET", "/api/system/unknown"),
        DispatchOutcome::NotFound
    );
}

#[test]
fn route_api_system_trailing_slash_not_found() {
    assert_eq!(route("GET", "/api/system/"), DispatchOutcome::NotFound);
}

#[test]
fn route_root_not_found() {
    assert_eq!(route("GET", "/"), DispatchOutcome::NotFound);
}

#[test]
fn route_api_info_not_found() {
    assert_eq!(route("GET", "/api/info"), DispatchOutcome::NotFound);
}

#[test]
fn route_query_string_stripped_before_matching() {
    assert_eq!(
        route("GET", "/api/system/events?since=5"),
        DispatchOutcome::Handled(Route::SystemEvents),
        "query string must be stripped before matching the events route",
    );
}

#[test]
fn parse_since_absent_query_is_zero() {
    assert_eq!(crate::system::parse_since("/api/system/events"), 0);
}

#[test]
fn parse_since_missing_key_is_zero() {
    assert_eq!(crate::system::parse_since("/api/system/events?foo=1"), 0);
}

#[test]
fn parse_since_reads_decimal_value() {
    assert_eq!(
        crate::system::parse_since("/api/system/events?since=42"),
        42
    );
}

#[test]
fn parse_since_among_other_params() {
    assert_eq!(
        crate::system::parse_since("/api/system/events?foo=1&since=7&bar=2"),
        7,
    );
}

#[test]
fn parse_since_non_decimal_is_zero() {
    assert_eq!(
        crate::system::parse_since("/api/system/events?since=abc"),
        0
    );
}

#[test]
fn parse_since_overflow_is_max() {
    assert_eq!(
        crate::system::parse_since("/api/system/events?since=4294967296"),
        u32::MAX,
    );
}

// ---------------------------------------------------------------------------
// OTA chunk tests
// ---------------------------------------------------------------------------

rusty_fork_test! {
    #[test]
    fn ota_chunk_oversize_returns_413() {
        let oversize = OTA_CHUNK_SIZE as u64 + 1;
        let status = run_chunk_handler(1, &[0u8], Some(oversize), 0, false);
        assert_eq!(status, 413, "oversize chunk must be rejected with 413");
    }

    #[test]
    fn ota_chunk_exceeds_image_max_returns_413() {
        let status = run_chunk_handler(1, &[0u8], Some(1), super::OTA_MAX_IMAGE_BYTES, false);
        assert_eq!(
            status, 413,
            "chunk that would push image past slot cap must be rejected with 413"
        );
    }

    // A continuation chunk whose offset is not the number of bytes already
    // written returns 409, and the session ends with that error, so the
    // idle watcher does not abort it a second time.
    #[test]
    fn ota_chunk_offset_mismatch_returns_409() {
        register(MockOtaTarget::with_bytes_written(OTA_CHUNK_SIZE));
        let status = run_chunk_handler(512, &[0u8; 512], Some(512), 512, false);
        assert_eq!(
            status, 409,
            "chunk with mismatched offset must be rejected with 409"
        );
        let session = crate::ota::ota_session().snapshot();
        assert_eq!(session.phase, crate::ota::OtaPhase::Error);
        assert_eq!(session.last_error, OtaError::OffsetMismatch as u8);
    }

    #[test]
    fn ota_chunk_replayed_offset_returns_409() {
        // Offset 0 would restart the session, so the replay uses a later one.
        register(MockOtaTarget::with_bytes_written(1024));
        let status = run_chunk_handler(256, &[0u8; 256], Some(256), 256, false);
        assert_eq!(
            status, 409,
            "replayed (already-acked) chunk must be rejected with 409"
        );
    }

    #[test]
    fn ota_chunk_final_image_too_small_returns_400() {
        register(MockOtaTarget::succeeds());
        let status = run_chunk_handler(128, &[0u8; 128], Some(128), 0, true);
        assert_eq!(
            status, 400,
            "final chunk that would produce a sub-512-byte image must be rejected with 400"
        );
    }

    // `write_chunk` takes each chunk but the last as one whole sector, so a
    // short one is rejected with 400 and ends the session. The guard runs
    // after the offset check, so the offset matches the open session.
    #[test]
    fn ota_chunk_non_final_short_returns_400() {
        register(MockOtaTarget::with_bytes_written(OTA_CHUNK_SIZE));
        let status =
            run_chunk_handler(512, &[0u8; 512], Some(512), OTA_CHUNK_SIZE as u64, false);
        assert_eq!(
            status, 400,
            "non-final chunk smaller than one sector must be rejected with 400"
        );
        let session = crate::ota::ota_session().snapshot();
        assert_eq!(session.phase, crate::ota::OtaPhase::Error);
        assert_eq!(session.last_error, OtaError::ShortChunk as u8);
    }

    // A first chunk that the target refuses as an image for other hardware
    // is answered with 400, and the session records that error. A client
    // then tells the wrong file apart from a fault of the board.
    #[test]
    fn ota_chunk_wrong_hardware_returns_400() {
        register(MockOtaTarget::fails_writes(OtaError::WrongHardware));
        let status = run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, false);
        assert_eq!(status, 400, "an image for other hardware must be rejected with 400");
        assert_eq!(
            crate::ota::ota_session().snapshot().last_error,
            OtaError::WrongHardware as u8,
        );
    }

    // A chunk that the target refuses because the image overflows its slot
    // is answered with 413, because the client sent a file that the board
    // cannot hold.
    #[test]
    fn ota_chunk_slot_overflow_returns_413() {
        register(MockOtaTarget::fails_writes(OtaError::SlotOverflow));
        let status = run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, false);
        assert_eq!(status, 413, "an image too big for the slot must be rejected with 413");
    }

    // A chunk the REST layer found no `Content-Length` for is refused with
    // 411 before the target is touched.
    #[test]
    fn ota_chunk_without_content_length_returns_411() {
        let status = run_chunk_handler(1, &[0u8], None, 0, false);
        assert_eq!(status, 411);
    }

    // An empty chunk would write nothing and advance nothing, so it is
    // refused with 400.
    #[test]
    fn ota_chunk_empty_returns_400() {
        let status = run_chunk_handler(0, &[], Some(0), 0, false);
        assert_eq!(status, 400);
    }

    // A board that registered no OTA target answers 501.
    #[test]
    fn ota_chunk_without_a_target_returns_501() {
        let status = run_chunk_handler(1, &[0u8], Some(1), 0, false);
        assert_eq!(status, 501);
    }

    // A second upload that finds the target locked is refused with 409
    // rather than queued behind a write that ends in a reboot.
    #[test]
    fn ota_chunk_while_another_upload_holds_the_target_returns_409() {
        register(MockOtaTarget::succeeds());
        let _held = embassy_futures::block_on(crate::ota::target_mutex().lock());
        let (status, reasons) = run_first_chunk_then_manager(1, &[0u8], Some(1), false);
        assert_eq!(status, 409);
        assert_eq!(
            reasons,
            PauseReasons::default(),
            "a refused upload leaves mining alone"
        );
    }

    // The first sector at offset 0 stops mining, begins the session, writes
    // the sector, and leaves mining stopped for the next chunk.
    #[test]
    fn ota_chunk_at_offset_zero_begins_a_session_and_keeps_mining_stopped() {
        register(MockOtaTarget::succeeds());
        let (status, reasons) =
            run_first_chunk_then_manager(SECTOR.len(), &SECTOR, SECTOR_LENGTH, false);
        assert_eq!(status, 200);
        assert_eq!(registered_bytes_written(), Some(OTA_CHUNK_SIZE));
        assert_eq!(reasons, ota_pause());
    }

    // Offset 0 on a live session restarts it: the old session is aborted
    // before the slot writer is armed again.
    #[test]
    fn ota_chunk_at_offset_zero_aborts_a_live_session_first() {
        let mock = MockOtaTarget::with_bytes_written(2 * OTA_CHUNK_SIZE);
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        let status = run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, false);
        assert_eq!(status, 200);
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
        assert_eq!(registered_bytes_written(), Some(OTA_CHUNK_SIZE));
    }

    // A board without the OTA partition layout refuses with 409, and mining
    // resumes.
    #[test]
    fn ota_chunk_on_an_unprovisioned_board_returns_409_and_resumes_mining() {
        register(MockOtaTarget::fails_begin(OtaError::NoPartitionTable));
        assert_eq!(
            run_first_chunk_then_manager(1, &[0u8], Some(1), true),
            (409, PauseReasons::default())
        );
    }

    // Any other `begin` failure answers 500, and mining resumes.
    #[test]
    fn ota_chunk_begin_failure_returns_500_and_resumes_mining() {
        register(MockOtaTarget::fails_begin(OtaError::Flash));
        assert_eq!(
            run_first_chunk_then_manager(1, &[0u8], Some(1), true),
            (500, PauseReasons::default())
        );
    }

    // A body that ends before its `Content-Length` aborts the session with
    // 400, and mining resumes.
    #[test]
    fn ota_chunk_truncated_body_aborts_the_session() {
        let mock = MockOtaTarget::succeeds();
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        assert_eq!(
            run_first_chunk_then_manager(SECTOR.len(), &[0u8; 100], SECTOR_LENGTH, false),
            (400, PauseReasons::default())
        );
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // A flash error from `write_chunk` aborts the session with 500, because
    // it is a fault of the board and not of the image.
    #[test]
    fn ota_chunk_write_failure_aborts_the_session() {
        let mock = MockOtaTarget::fails_writes(OtaError::Flash);
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        let status = run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, false);
        assert_eq!(status, 500);
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // A final chunk whose `finish` fails aborts the session with 500 and
    // does not reboot.
    #[test]
    fn ota_chunk_finish_failure_aborts_without_rebooting() {
        let mock = MockOtaTarget::fails_finish(OtaError::Flash);
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        let status = run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, true);
        assert_eq!(status, 500);
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // A final chunk that finishes the image reboots into it. The mock's
    // reboot panics, which is how the test sees the handler reach it. The
    // test catches the panic itself, because the process that runs it
    // reports a panic to its parent as a plain failure.
    #[test]
    fn ota_chunk_final_success_reboots_into_the_new_image() {
        register(MockOtaTarget::succeeds());
        let reached = std::panic::catch_unwind(|| {
            run_chunk_handler(SECTOR.len(), &SECTOR, SECTOR_LENGTH, 0, true)
        });
        let panic = reached.expect_err("the handler returned without a reboot");
        let message = panic_message(&*panic);
        assert!(message.contains("reboot_into_new reached"), "{message}");
    }
}

// ---------------------------------------------------------------------------
// SystemInfo paused / pause_reason serialization
// ---------------------------------------------------------------------------

/// Build a default `HwInfo` for tests that do not exercise hardware
/// version fields: no PSU model and no published brand or product name,
/// nominal hashrate, versions or hashboard serials.
fn default_hw_info() -> crate::schema::system_info::HwInfo {
    crate::schema::system_info::HwInfo {
        brand_name: None,
        product_name: None,
        nominal_hashrate: None,
        bootloader_version: None,
        fan_controller_version: None,
        psu_model: None,
        hashboard_ids: None,
        chains_present: 0,
    }
}

/// A minimal `SystemInfo`, serialized.
fn serialize_system_info(
    paused: bool,
    pause_reason: Option<crate::schema::state::ApiPauseReason>,
    hw_info: crate::schema::system_info::HwInfo,
) -> std::string::String {
    serialize_system_info_with_ota(paused, pause_reason, hw_info, "test", None)
}

fn serialize_system_info_with_ota(
    paused: bool,
    pause_reason: Option<crate::schema::state::ApiPauseReason>,
    hw_info: crate::schema::system_info::HwInfo,
    build: &'static str,
    ota: Option<crate::schema::system_info::OtaInfo>,
) -> std::string::String {
    let info = crate::schema::SystemInfo {
        api_variant: crate::schema::API_VARIANT,
        board_name: "test",
        build,
        hostname: "test",
        hashrate: Hashrate::default(),
        uptime_seconds: 0,
        fan_speed: FanRpm::from_rpm(u32::MAX),
        fan_pwm: FanPwm::FULL,
        pools_bitmap: 0,
        ip: heapless::String::new(),
        time: heapless::String::new(),
        asic_count: 0,
        asic_model: "BM1362",
        default_frequency: Frequency::from_khz(u32::MAX),
        default_voltage: Voltage::from_mv(u32::MAX),
        shares_accepted: 0,
        shares_rejected: 0,
        shares_total: Shares::default(),
        best_nonce_diff: 0,
        best_session_nonce_diff: 0,
        ota,
        // The widest state string, so the worst-case measurement below
        // covers it.
        mining_state: Some(crate::schema::state::ApiMiningState::WaitingForPool),
        paused,
        pause_reason,
        hw_info,
    };
    let mut buf = [0u8; super::SCRATCH_SIZE];
    let len = serde_json_core::to_slice(&info, &mut buf).expect("BUG: SystemInfo serialize failed");
    std::string::String::from_utf8(buf[..len].to_vec())
        .expect("BUG: SystemInfo output is not UTF-8")
}

#[test]
fn system_info_running_serializes_paused_false_and_null_reason() {
    let json = serialize_system_info(false, None, default_hw_info());
    assert!(
        json.contains("\"paused\":false"),
        "expected paused:false in {json}"
    );
    assert!(
        json.contains("\"pauseReason\":null"),
        "expected pauseReason:null in {json}"
    );
}

#[test]
fn system_info_units_serialize_as_integers_under_their_names() {
    let json = serialize_system_info(false, None, default_hw_info());
    for expected in [
        "\"fanSpeedRpm\":4294967295",
        "\"fanPwmPercent\":100",
        "\"defaultFrequencyKhz\":4294967295",
        "\"defaultVoltageMv\":4294967295",
    ] {
        assert!(json.contains(expected), "expected {expected} in {json}");
    }
}

#[test]
fn system_info_user_request_serializes_paused_true_and_reason() {
    let json = serialize_system_info(
        true,
        Some(crate::schema::state::ApiPauseReason::UserRequest),
        default_hw_info(),
    );
    assert!(
        json.contains("\"paused\":true"),
        "expected paused:true in {json}"
    );
    assert!(
        json.contains("\"pauseReason\":\"userRequest\""),
        "expected pauseReason:\"userRequest\" in {json}"
    );
}

// ---------------------------------------------------------------------------
// SystemInfo hwInfo serialization
// ---------------------------------------------------------------------------

#[test]
fn system_info_hw_info_serializes_published_versions() {
    let mut hashboard_ids: crate::hw_info::HashboardIds = heapless::Vec::new();
    hashboard_ids
        .push(Some("SERIAL0".parse().expect("BUG: fits in HwString")))
        .expect("BUG: fits in HashboardIds");
    hashboard_ids.push(None).expect("BUG: fits in HashboardIds");
    hashboard_ids
        .push(Some("SERIAL2".parse().expect("BUG: fits in HwString")))
        .expect("BUG: fits in HashboardIds");

    let hw_info = crate::schema::system_info::HwInfo {
        brand_name: Some("Example Brand".parse().expect("BUG: fits in HwString")),
        product_name: Some("Example Miner 1".parse().expect("BUG: fits in HwString")),
        nominal_hashrate: Some(Hashrate::from_hps(175_000_000_000_000)),
        bootloader_version: Some("deadbeef".parse().expect("BUG: fits in HwString")),
        fan_controller_version: Some("12.34.56 build 777".parse().expect("BUG: fits in HwString")),
        psu_model: Some("PSU3300 rev a".parse().expect("BUG: fits in HwString")),
        hashboard_ids: Some(hashboard_ids),
        chains_present: 2,
    };
    let json = serialize_system_info(false, None, hw_info);
    assert!(
        json.contains(
            "\"hwInfo\":{\"brandName\":\"Example Brand\",\"productName\":\"Example Miner 1\",\
             \"nominalHashrate\":175000000000000,\"bootloaderVersion\":\"deadbeef\",\
             \"fanControllerVersion\":\"12.34.56 build 777\",\"psuModel\":\"PSU3300 rev a\",\
             \"hashboardIds\":[\"SERIAL0\",null,\"SERIAL2\"],\"chainsPresent\":2}"
        ),
        "expected populated hwInfo object in {json}"
    );
}

/// Pinned exactly, so a field addition that still fits the buffer is
/// noticed here; the `const` block keeps it under `SCRATCH_SIZE`.
const WORST_CASE_SYSTEM_INFO_LEN: usize = 1619;
const _: () = assert!(WORST_CASE_SYSTEM_INFO_LEN <= super::SCRATCH_SIZE);

// The scratch buffer `system.rs` serializes into must hold the largest
// `SystemInfo` the board can produce, and the helper above would panic
// before this test's assertion if it did not; what this test adds is
// the exact length.
//
// Every string field stands at its maximum, and the build id is
// `MAX_BUILD_ID_LEN` double quotes, the widest character a build id
// can carry: the build environment can hand the id whole with a quote
// or a backslash in it. The brand and product
// names are `HW_STRING_LEN` control characters, which serialize to six
// bytes each, and the nominal hashrate is `u64::MAX`.
//
// Without this, nothing measures the body and the comment on
// `SCRATCH_SIZE` is the only thing holding its size.
#[test]
fn worst_case_system_info_fits_the_scratch_buffer() {
    use crate::hw_info::HW_STRING_LEN;
    use crate::ota::MAX_BUILD_ID_LEN;

    /// Leaked, since the schema takes `&'static str`.
    fn leaked(byte: u8, len: usize) -> &'static str {
        let text = std::string::String::from_utf8(std::vec![byte; len])
            .expect("BUG: ASCII fill is not UTF-8");
        std::boxed::Box::leak(text.into_boxed_str())
    }

    let max_string: crate::hw_info::HwString = leaked(b'x', HW_STRING_LEN)
        .parse()
        .expect("BUG: fills HwString exactly");
    let mut hashboard_ids = crate::hw_info::HashboardIds::new();
    while hashboard_ids.push(Some(max_string.clone())).is_ok() {}

    let hw_info = crate::schema::system_info::HwInfo {
        brand_name: Some(
            leaked(0x01, HW_STRING_LEN)
                .parse()
                .expect("BUG: fills HwString exactly"),
        ),
        product_name: Some(
            leaked(0x01, HW_STRING_LEN)
                .parse()
                .expect("BUG: fills HwString exactly"),
        ),
        nominal_hashrate: Some(Hashrate::from_hps(u64::MAX)),
        bootloader_version: Some(max_string.clone()),
        fan_controller_version: Some(max_string.clone()),
        psu_model: Some(max_string),
        hashboard_ids: Some(hashboard_ids),
        chains_present: u8::MAX,
    };

    let ota = crate::schema::system_info::OtaInfo {
        running_slot: "INACTIVE",
        running_version: u32::MAX,
        has_previous_image: true,
        previous_version: Some(u32::MAX),
        max_image_bytes: u64::MAX,
    };

    let json = serialize_system_info_with_ota(
        true,
        Some(crate::schema::state::ApiPauseReason::TemperatureUnreadable),
        hw_info,
        leaked(b'"', MAX_BUILD_ID_LEN),
        Some(ota),
    );
    assert_eq!(
        json.len(),
        WORST_CASE_SYSTEM_INFO_LEN,
        "the worst-case SystemInfo moved; check the comment on SCRATCH_SIZE"
    );
}

// The temperature body names its fields in camelCase, writes a reading
// the sample did not take as `null`, and at its widest, every value at
// `i32::MIN`, fits the scratch buffer.
#[test]
fn system_temperature_body_at_its_widest() {
    let body = crate::schema::SystemTemperature {
        chip_max: Some(i32::MIN),
        chip_mean: Some(i32::MIN),
        hashboard_max: Some(i32::MIN),
        hashboard_mean: None,
        ambient: Some(i32::MIN),
        pid_source: Some(ubos_config::Source::Hashboard),
    };
    let mut buf = [0u8; super::SCRATCH_SIZE];
    let len = serde_json_core::to_slice(&body, &mut buf)
        .expect("BUG: SystemTemperature serialize failed");
    assert_eq!(
        core::str::from_utf8(&buf[..len]),
        Ok("{\"chipMax\":-2147483648,\"chipMean\":-2147483648,\
            \"hashboardMax\":-2147483648,\"hashboardMean\":null,\
            \"ambient\":-2147483648,\"pidSource\":\"hashboard\"}")
    );
}

#[test]
fn system_info_hw_info_serializes_unpublished_versions_as_null() {
    let json = serialize_system_info(false, None, default_hw_info());
    assert!(
        json.contains(
            "\"productName\":null,\"nominalHashrate\":null,\"bootloaderVersion\":null,\
             \"fanControllerVersion\":null,\"psuModel\":null,\"hashboardIds\":null,\
             \"chainsPresent\":0"
        ),
        "expected null productName, nominalHashrate, bootloaderVersion, fanControllerVersion, \
         and hashboardIds in {json}"
    );
}

// ---------------------------------------------------------------------------
// One-request OTA upload tests
// ---------------------------------------------------------------------------

/// An image of two whole sectors and a part of a third, so an upload
/// passes the sector loop more than once and ends on a short read.
const IMAGE: [u8; 2 * OTA_CHUNK_SIZE + 100] = [0; 2 * OTA_CHUNK_SIZE + 100];

/// The length of [`IMAGE`] as the REST layer parses it.
const IMAGE_LENGTH: Option<u64> = Some(IMAGE.len() as u64);

/// Drive `handle_ota` on the board with `body` under a `Content-Length`
/// of `content_length_header`, then let the manager of the board handle
/// what the handler sent. Returns the status and the pause mask.
///
/// `handler_content_length` is the length the REST layer parsed, apart from
/// the header for the reason [`run_chunk_handler`] gives.
fn run_ota_handler(
    content_length_header: usize,
    body: &[u8],
    handler_content_length: Option<u64>,
) -> (u16, PauseReasons) {
    let request = raw_request("POST", "/api/system/OTA", content_length_header, &[], body);
    let service = service();
    let mut handler = pin!(async {
        let mut header_buffer = [0u8; HEADER_BUFFER_SIZE];
        let mut connection = connect(&mut header_buffer, &request).await;
        crate::system::handle_ota(
            &mut connection,
            handler_content_length,
            service.manager,
            service.mining,
            service.config,
        )
        .await
        .expect("BUG: handle_ota returned Err on mock socket");
        answer(connection).0
    });
    // The mock socket is always ready, so the handler is pending only in
    // its wait after a sector, and the clock moves past that wait.
    let mut cx = Context::from_waker(Waker::noop());
    let status = loop {
        if let Poll::Ready(status) = handler.as_mut().poll(&mut cx) {
            break status;
        }
        embassy_time::MockDriver::get().advance(embassy_time::Duration::from_millis(
            super::OTA_DRAIN_DELAY_MS,
        ));
    };
    settle();
    (status, pause_reasons())
}

/// Upload the whole [`IMAGE`] and return the status and the pause mask.
fn upload_image() -> (u16, PauseReasons) {
    run_ota_handler(IMAGE.len(), &IMAGE, IMAGE_LENGTH)
}

rusty_fork_test! {
    // The three checks of the length run before the target is taken, so
    // they answer on a board with no target and leave mining alone.
    #[test]
    fn ota_without_content_length_returns_411() {
        assert_eq!(run_ota_handler(1, &[0u8], None), (411, PauseReasons::default()));
    }

    #[test]
    fn ota_image_over_the_slot_size_returns_413() {
        let oversize = super::OTA_MAX_IMAGE_BYTES + 1;
        assert_eq!(
            run_ota_handler(1, &[0u8], Some(oversize)),
            (413, PauseReasons::default())
        );
    }

    #[test]
    fn ota_image_under_the_minimum_returns_400() {
        let undersize = super::OTA_MIN_IMAGE_BYTES - 1;
        assert_eq!(
            run_ota_handler(1, &[0u8], Some(undersize)),
            (400, PauseReasons::default())
        );
    }

    #[test]
    fn ota_without_a_target_returns_501() {
        assert_eq!(upload_image(), (501, PauseReasons::default()));
    }

    // A second upload that finds the target locked is refused with 409
    // and leaves mining alone, because the first upload owns the pause.
    #[test]
    fn ota_while_another_upload_holds_the_target_returns_409() {
        register(MockOtaTarget::succeeds());
        let _held = embassy_futures::block_on(crate::ota::target_mutex().lock());
        assert_eq!(upload_image(), (409, PauseReasons::default()));
    }

    // A board without the OTA partition layout refuses with 409, and
    // mining resumes.
    #[test]
    fn ota_on_an_unprovisioned_board_returns_409_and_resumes_mining() {
        register(MockOtaTarget::fails_begin(OtaError::NoPartitionTable));
        assert_eq!(upload_image(), (409, PauseReasons::default()));
    }

    // Any other `begin` failure answers 500, and mining resumes.
    #[test]
    fn ota_begin_failure_returns_500_and_resumes_mining() {
        register(MockOtaTarget::fails_begin(OtaError::Flash));
        assert_eq!(upload_image(), (500, PauseReasons::default()));
    }

    // A body that ends before its `Content-Length` aborts the session with
    // 400 after the sectors that did arrive, and mining resumes.
    #[test]
    fn ota_truncated_body_aborts_the_session_and_resumes_mining() {
        let mock = MockOtaTarget::succeeds();
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        assert_eq!(
            run_ota_handler(IMAGE.len(), &IMAGE[..=OTA_CHUNK_SIZE], IMAGE_LENGTH),
            (400, PauseReasons::default())
        );
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // A failed flash write aborts the session with 500, and mining resumes.
    #[test]
    fn ota_write_failure_aborts_the_session_and_resumes_mining() {
        let mock = MockOtaTarget::fails_writes(OtaError::Flash);
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        assert_eq!(upload_image(), (500, PauseReasons::default()));
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // An image whose `finish` fails aborts the session with 500, does not
    // reboot, and mining resumes on the image that still runs.
    #[test]
    fn ota_finish_failure_aborts_without_rebooting_and_resumes_mining() {
        let mock = MockOtaTarget::fails_finish(OtaError::Flash);
        let aborts = Arc::clone(&mock.aborts);
        register(mock);
        assert_eq!(upload_image(), (500, PauseReasons::default()));
        assert_eq!(aborts.load(Ordering::Relaxed), 1);
    }

    // A whole image that finishes reboots into the new slot. The mock's
    // reboot panics, and the test catches it for the reason the chunk
    // test of the same exit gives.
    #[test]
    fn ota_success_reboots_into_the_new_image() {
        register(MockOtaTarget::succeeds());
        let reached = std::panic::catch_unwind(upload_image);
        let panic = reached.expect_err("the handler returned without a reboot");
        let message = panic_message(&*panic);
        assert!(message.contains("reboot_into_new reached"), "{message}");
    }
}

// ---------------------------------------------------------------------------
// Resume tests
// ---------------------------------------------------------------------------

/// Run `body` against a manager that runs as the firmware runs it, after it
/// handled `prime`. `settle` lets the manager handle what the body sent.
fn with_manager<R>(
    prime: &[Message],
    body: impl FnOnce(ubos_manager::Handle, ubos_mining::Handle, &mut dyn FnMut()) -> R,
) -> R {
    let (mut runner, manager) = ubos_manager::Handle::take();
    let (_mining_runner, mining) = ubos_mining::Handle::take();
    let mut task = pin!(run_manager(&mut runner, mining));
    let mut settle = || {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..SETTLE_POLLS {
            let _ = task.as_mut().poll(&mut cx);
        }
    };
    embassy_futures::block_on(async {
        for message in prime {
            manager.send(*message).await;
        }
    });
    settle();
    body(manager, mining, &mut settle)
}

/// Polls that let the manager handle every message that waits for it.
const SETTLE_POLLS: usize = 16;

/// Drive `handle_resume` over a mock socket against `manager` and return
/// the HTTP status code from the response.
///
/// The caller gets `manager` from [`with_manager`], so the mask the handler
/// reads is the one the real manager published.
fn run_resume_handler(manager: ubos_manager::Handle, thermal: ubos_thermal::Handle) -> u16 {
    let io = MockSocket::new(b"POST /api/system/resume HTTP/1.1\r\nContent-Length: 0\r\n\r\n");

    embassy_futures::block_on(async {
        let mut header_buf = [0u8; 512];
        let mut connection = edge_http::io::server::Connection::<_, 16>::new(&mut header_buf, io)
            .await
            .expect("BUG: Connection::new failed on mock HTTP request");

        crate::system::handle_resume(&mut connection, manager, thermal)
            .await
            .expect("BUG: handle_resume returned Err on mock socket");

        connection
            .unbind()
            .expect("BUG: Connection::unbind after response")
            .response_status()
    })
}

rusty_fork_test! {
    #[test]
    fn resume_during_overheat_halt_is_refused() {
        let (thermal_runner, thermal) = ubos_thermal::Handle::take();
        thermal_runner.publish_dangerous(true);
        with_manager(&[Message::Stop], |manager, _mining, settle| {
            let before = manager.pause_reasons();
            let status = run_resume_handler(manager, thermal);
            settle();

            assert_eq!(status, 409);
            assert!(!before.is_empty());
            assert_eq!(
                manager.pause_reasons(),
                before,
                "a refused resume must change nothing in the manager"
            );
        });
    }

    #[test]
    fn resume_without_overheat_halt_starts() {
        let (thermal_runner, thermal) = ubos_thermal::Handle::take();
        thermal_runner.publish_dangerous(false);
        with_manager(&[Message::Stop], |manager, _mining, settle| {
            let status = run_resume_handler(manager, thermal);
            settle();

            assert_eq!(status, 200);
            assert!(
                manager.pause_reasons().is_empty(),
                "an accepted resume must clear the operator's pause"
            );
        });
    }
}

// ---------------------------------------------------------------------------
// Thermal-clear tests
// ---------------------------------------------------------------------------

/// Drive `handle_thermal_clear` over a mock socket against `manager` and
/// return the HTTP status code from the response.
///
/// Built the same way as `run_resume_handler`, and for the same reason.
fn run_thermal_clear_handler(manager: ubos_manager::Handle, thermal: ubos_thermal::Handle) -> u16 {
    let io =
        MockSocket::new(b"POST /api/system/thermal/clear HTTP/1.1\r\nContent-Length: 0\r\n\r\n");

    embassy_futures::block_on(async {
        let mut header_buf = [0u8; 512];
        let mut connection = edge_http::io::server::Connection::<_, 16>::new(&mut header_buf, io)
            .await
            .expect("BUG: Connection::new failed on mock HTTP request");

        crate::system::handle_thermal_clear(&mut connection, manager, thermal)
            .await
            .expect("BUG: handle_thermal_clear returned Err on mock socket");

        connection
            .unbind()
            .expect("BUG: Connection::unbind after response")
            .response_status()
    })
}

rusty_fork_test! {
    #[test]
    fn thermal_clear_starts_mining() {
        let (thermal_runner, thermal) = ubos_thermal::Handle::take();
        thermal_runner.publish_dangerous(true);
        with_manager(&[], |manager, _mining, settle| {
            let status = run_thermal_clear_handler(manager, thermal);
            settle();

            assert_eq!(status, 200);
            assert!(
                manager.pause_reasons().is_empty(),
                "the clear must leave nothing paused"
            );
        });
    }

    #[test]
    fn thermal_clear_acknowledges_the_flag() {
        let (thermal_runner, thermal) = ubos_thermal::Handle::take();
        thermal_runner.publish_dangerous(true);
        with_manager(&[], |manager, _mining, settle| {
            let status = run_thermal_clear_handler(manager, thermal);
            settle();

            assert_eq!(status, 200);
            assert!(
                thermal_runner.take_acknowledge(),
                "the clear must leave an acknowledge for the thermal task"
            );
        });
    }

    #[test]
    fn thermal_clear_starts_whether_or_not_the_operator_paused() {
        // The operator's own pause on top of the halt. Clearing is the same
        // acknowledge and start either way, which is what keeps one confirm
        // enough.
        let (thermal_runner, thermal) = ubos_thermal::Handle::take();
        thermal_runner.publish_dangerous(true);
        with_manager(&[Message::Stop], |manager, _mining, settle| {
            let status = run_thermal_clear_handler(manager, thermal);
            settle();

            assert_eq!(status, 200);
            assert!(
                manager.pause_reasons().is_empty(),
                "the clear must lift the operator's pause"
            );
        });
    }
}
// The system info schema carries the camelCase keys the device
// serializes, so a client generated from it reads the live body.
#[cfg(feature = "schema")]
#[test]
fn system_info_schema_uses_camel_case() {
    let schema = schemars::schema_for!(crate::schema::SystemInfo);
    let value = serde_json::to_value(&schema).expect("schema is JSON");
    let properties = value["properties"].as_object().expect("root is an object");
    for key in ["apiVariant", "hwInfo", "uptimeSeconds", "pauseReason"] {
        assert!(properties.contains_key(key), "missing key {key}");
    }
    let hw = &value["$defs"]["HwInfo"]["properties"]["hashboardIds"];
    assert_eq!(hw["type"], serde_json::json!(["array", "null"]));
}

// --- event bodies serialize from structs ---

#[test]
fn event_record_serializes_the_documented_bytes() {
    let record = ubos_events::EventRecord {
        seq: 7,
        ts: 99,
        code: 0xdead_beef,
        severity: 1,
        args: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
    };
    let json = crate::schema::events::EventRecordJson::from(&record);
    let mut buffer = [0u8; 128];
    let len = serde_json_core::to_slice(&json, &mut buffer).expect("record fits");
    assert_eq!(
        std::str::from_utf8(&buffer[..len]).expect("valid UTF-8"),
        "{\"seq\":7,\"ts\":99,\"sev\":\"warn\",\"code\":3735928559,\
         \"args\":\"000102030405060708090a\"}"
    );
}

#[test]
fn event_def_serializes_the_documented_bytes() {
    let def = ubos_events::EventDef {
        code: 5,
        severity: ubos_events::Severity::Error,
        fmt: "say \"hi\" \\ now",
        args: &[ubos_events::ArgWidth::U8, ubos_events::ArgWidth::I32],
    };
    let json = crate::schema::events::EventDefJson::from(&def);
    let mut buffer = [0u8; 256];
    let len = serde_json_core::to_slice(&json, &mut buffer).expect("def fits");
    assert_eq!(
        std::str::from_utf8(&buffer[..len]).expect("valid UTF-8"),
        "{\"code\":5,\"sev\":\"error\",\"fmt\":\"say \\\"hi\\\" \\\\ now\",\
         \"args\":[\"u8\",\"i32\"]}"
    );
}

#[test]
fn event_def_serializes_the_words_of_a_cause() {
    let def = ubos_events::EventDef {
        code: 6,
        severity: ubos_events::Severity::Warn,
        fmt: "failed: {}",
        args: &[ubos_events::ArgWidth::Cause(&["verify", "image"])],
    };
    let json = crate::schema::events::EventDefJson::from(&def);
    let mut buffer = [0u8; super::DEF_JSON_MAX];
    let len = serde_json_core::to_slice(&json, &mut buffer).expect("def fits");
    assert_eq!(
        std::str::from_utf8(&buffer[..len]).expect("valid UTF-8"),
        "{\"code\":6,\"sev\":\"warn\",\"fmt\":\"failed: {}\",\
         \"args\":[{\"cause\":[\"verify\",\"image\"]}]}"
    );
}

// The longest format string and the most words an event may carry
// still fit the buffer.
#[test]
fn the_longest_event_def_with_a_cause_fits_its_buffer() {
    let fmt: &'static str =
        std::boxed::Box::leak("x".repeat(ubos_events::MAX_FMT_LEN).into_boxed_str());
    // One word of `a`s that fills the cause budget: the frame and the
    // quotes and comma of the word take 15 bytes.
    let word: &'static str = std::boxed::Box::leak(
        "a".repeat(ubos_events::MAX_CAUSE_JSON - 15)
            .into_boxed_str(),
    );
    let words: &'static [&'static str] = std::boxed::Box::leak(std::boxed::Box::new([word]));
    let args: &'static [ubos_events::ArgWidth] =
        std::boxed::Box::leak(std::boxed::Box::new([ubos_events::ArgWidth::Cause(words)]));
    assert_eq!(
        ubos_events::cause_json_len(args),
        ubos_events::MAX_CAUSE_JSON
    );
    let def = ubos_events::EventDef {
        code: u32::MAX,
        severity: ubos_events::Severity::Warn,
        fmt,
        args,
    };
    let mut buffer = [0u8; super::DEF_JSON_MAX];
    assert!(
        serde_json_core::to_slice(
            &crate::schema::events::EventDefJson::from(&def),
            &mut buffer
        )
        .is_ok()
    );
}

// A catalog entry wider than its buffer fails to serialize, which is
// the path that skips it and keeps the streamed array valid.
#[test]
fn oversized_event_def_does_not_fit_its_buffer() {
    // One escaped byte for each byte of the buffer cannot fit it.
    let fmt: &'static str =
        std::boxed::Box::leak("\"".repeat(super::DEF_JSON_MAX).into_boxed_str());
    let def = ubos_events::EventDef {
        code: 1,
        severity: ubos_events::Severity::Info,
        fmt,
        args: &[],
    };
    let mut buffer = [0u8; super::DEF_JSON_MAX];
    assert!(
        serde_json_core::to_slice(
            &crate::schema::events::EventDefJson::from(&def),
            &mut buffer
        )
        .is_err()
    );
}

#[test]
fn event_severity_serializes_lowercase() {
    let mut buf = [0u8; 8];
    for (severity, expected) in [
        (ubos_events::Severity::Info, "\"info\""),
        (ubos_events::Severity::Warn, "\"warn\""),
        (ubos_events::Severity::Error, "\"error\""),
    ] {
        let n = serde_json_core::to_slice(
            &crate::schema::events::ApiSeverity::from(severity),
            &mut buf,
        )
        .expect("fits");
        assert_eq!(core::str::from_utf8(&buf[..n]).expect("utf8"), expected);
    }
}

// The streamed body is the envelope struct's serialization: the
// handler writes the opening, the comma and the closing as literals,
// and this holds them to the struct the document describes.
#[test]
fn streamed_events_body_matches_the_envelope_struct() {
    let record = ubos_events::EventRecord {
        seq: 1,
        ts: 2,
        code: 3,
        severity: 0,
        args: [0; 11],
    };
    let entries = [
        crate::schema::events::EventRecordJson::from(&record),
        crate::schema::events::EventRecordJson::from(&record),
    ];
    let mut whole = [0u8; 256];
    let whole_len = serde_json_core::to_slice(
        &crate::schema::events::EventsResponse { events: &entries },
        &mut whole,
    )
    .expect("fits");
    let mut one = [0u8; 128];
    let one_len = serde_json_core::to_slice(&entries[0], &mut one).expect("fits");
    let mut streamed = std::vec::Vec::new();
    streamed.extend_from_slice(super::EVENTS_OPEN);
    streamed.extend_from_slice(&one[..one_len]);
    streamed.extend_from_slice(b",");
    streamed.extend_from_slice(&one[..one_len]);
    streamed.extend_from_slice(super::EVENTS_CLOSE);
    assert_eq!(&whole[..whole_len], streamed.as_slice());
}

// --- Route names its own method and path ---

#[test]
fn every_route_round_trips() {
    for (i, r) in Route::ALL.iter().enumerate() {
        let (method, path) = r.endpoint();
        assert_eq!(
            route(method, path),
            DispatchOutcome::Handled(*r),
            "{method} {path} does not reach {r:?}"
        );
        assert!(
            !Route::ALL[..i].contains(r),
            "{r:?} is listed twice in Route::ALL"
        );
    }
}
