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

//! REST endpoints under `/api/system/*`, dispatched from
//! `RestApiService::handle`. The routes are the `Route` variants and
//! `Dashboard::Hardware`;
//! the surface is documented in the [crate documentation](crate).
//!
//! `route` reads every path of the service off `ROUTES`. It answers both
//! OTA endpoints with an `Upload` and the routes of the dashboard with a
//! `Dashboard`, and `rest.rs` serves those itself: an upload streams its
//! body straight from the connection, and a dashboard body has a buffer of
//! its own. A known path with the wrong method answers 405.
//!
//! A handler that reads the state of the board is a method of
//! `RestApiService`. A handler that only writes a response is a free
//! function, because its one receiver would be the `Connection` of
//! `edge-http`.
//!
//! The handlers of this module share one 2 KiB stack scratch buffer,
//! `SCRATCH_SIZE`. `/api/config` serializes into its own, larger buffer,
//! `CONFIG_RESPONSE_BUFFER_SIZE` in `rest.rs`, sized from a measured
//! worst-case body.
//!
//! # OTA upload
//!
//! `POST /api/system/OTA/chunk` takes the image one flash sector at a
//! time, and the client waits for the JSON answer of a chunk before it
//! sends the next one. Each request has three headers:
//!
//! - `Content-Length` is the byte count of the chunk, at most
//!   [`OTA_CHUNK_SIZE`].
//! - `X-OTA-Offset` is the decimal byte offset of the chunk in the
//!   image.
//! - `X-OTA-Final` is `1` on the last chunk only.
//!
//! The answer to a chunk is `{"ok":true,"next":<next_offset>}`. The
//! answer to the last chunk is `{"ok":true}`, and the board then resets,
//! so the connection drops.
//!
//! The protocol has one chunk for each answer because a flash write
//! pauses both cores, and the Ethernet controller cannot be drained
//! while they stand still. Its receive buffer holds about one sector, so
//! a client that sent faster would overflow it.
//!
//! `POST /api/system/OTA` takes the whole image as one body and writes
//! it sector by sector as the bytes arrive, for a client that wants one
//! request. It waits `OTA_DRAIN_DELAY_MS` after each write, for the
//! reason that constant states. A dropped connection starts mining
//! again, and the upload starts again from byte 0, because this endpoint
//! cannot resume. The client waits for no answer here, so a sender
//! that can wait for each answer uses the chunk endpoint.
//!
//! # Events
//!
//! `GET /api/system/events` and `GET /api/system/events/catalog` serve the
//! event ring. The crate documentation of [`ubos_events`] describes the
//! answer of each route, the `since` query and the width of each argument
//! in the catalog.

use core::fmt::Write as _;

use edge_http::io::Error as HttpError;
use edge_http::io::server::Connection;
use edge_nal::TcpSplit;
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::{Read, Write};
use heapless::String;
use ubos_config::Source;
use ubos_core::units::{FanPwm, Temperature};
use ubos_http::{Method, Status, start_response, write_json_response, write_message};
use ubos_logging::{info, warn};
use ubos_manager::Message as ManagerMessage;

use crate::ota::{OtaError, OtaTarget, ota_session};
use crate::rest::RestApiService;
use crate::schema::events::{EventDefJson, EventRecordJson};
use crate::schema::{
    API_VARIANT, SystemInfo, SystemNetwork, SystemPool, SystemScoreboardEntry, SystemStatistics,
    SystemTemperature, system_info::HashboardIds, system_info::HwInfo, system_statistics::LABELS,
};

#[cfg(test)]
#[path = "tests/system.rs"]
mod tests;

/// Serialization scratch buffer size in bytes.
///
/// The largest schema struct is `SystemInfo`. Its worst case has every
/// list full and every string field at its maximum: the string fields
/// of `hwInfo` (hardware ID, bootloader and fan-controller versions, PSU
/// model, three hashboard serials) each hold up to `TEXT_BYTES`
/// characters.
/// The build id is written through a JSON string escaper, so its worst
/// case is twice `crate::ota::MAX_BUILD_ID_LEN` rather than that bound
/// itself: the build environment can hand the id whole with a quote or a
/// backslash in it. The brand and product names
/// come from a board's stored identity and can be all control
/// characters, each escaped to six bytes. 2048
/// bytes covers all of it.
///
/// `worst_case_system_info_fits_the_scratch_buffer` in `tests/system.rs`
/// pins the length of that worst case, so a field added to this body
/// fails a test rather than silently growing the body.
///
/// Per-connection stack cost is `SCRATCH_SIZE` bytes; this multiplies by
/// `HttpPoolSizes::http` for concurrent connections. If you
/// increase this constant, audit task-stack sizing for all ubos-api
/// consumers.
const SCRATCH_SIZE: usize = 2048;

/// OTA upload chunk size: one flash sector, so the target flushes
/// aligned sectors without buffering. Public so each target can assert
/// it equals its erase size, which its per-chunk writer relies on.
pub const OTA_CHUNK_SIZE: usize = 4096;

/// Delay between sector writes in a streaming OTA upload. The flash write
/// pauses both cores, and the chip's RX buffer cannot be drained while
/// frozen, so one yield is not enough for the network task to empty it
/// and reopen the TCP window before the next read.
const OTA_DRAIN_DELAY_MS: u64 = 5;

/// Default largest image the OTA handlers accept: the RP ACTIVE slot the
/// image must swap into, which is smaller than the DFU slot that holds
/// it during upload. Must stay in sync with `OTA_MAX_DEFAULT` in
/// `ubos-webui/web/components/ConfigSystem.tsx` and the `slotMaxBytes`
/// guard in `flake.nix`.
pub(crate) const OTA_MAX_IMAGE_BYTES: u64 = 952 * 1024;

/// Smallest image the OTA handlers accept: a Cortex-M vector table alone
/// is this long.
const OTA_MIN_IMAGE_BYTES: u64 = 512;

/// How long an upload waits for the miner to confirm that it stopped. The
/// manager stops mining within one scheduler round-trip, so the bound only
/// stops a wedged miner from hanging the request.
const MINING_STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Largest image the registered target accepts, or [`OTA_MAX_IMAGE_BYTES`]
/// when none is registered, which only gates the pre-lock size check.
fn max_image_bytes() -> u64 {
    crate::ota::ota_info().map_or(OTA_MAX_IMAGE_BYTES, |info| info.max_image_bytes)
}

/// The dotted-quad IPv4 string, empty until DHCP assigns an address.
pub(crate) fn build_ip_string(net: ubos_net::net::Handle) -> String<16> {
    let mut result = String::new();
    if let Some(octets) = net
        .current()
        .and_then(|state| state.ipv4)
        .map(|ip| ip.octets())
    {
        let _ = core::write!(
            result,
            "{}.{}.{}.{}",
            octets[0],
            octets[1],
            octets[2],
            octets[3]
        );
    }
    result
}

/// The colon-separated lowercase hex MAC string, empty until the board
/// publishes its MAC.
pub(crate) fn build_mac_string(net: ubos_net::net::Handle) -> String<17> {
    let mut result = String::new();
    if let Some(mac) = net.current().and_then(|state| state.mac) {
        let _ = core::write!(
            result,
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            mac[0],
            mac[1],
            mac[2],
            mac[3],
            mac[4],
            mac[5]
        );
    }
    result
}

/// The `HH:MM:SS UTC` time string, empty until NTP synchronizes.
pub(crate) fn build_time_string(net: ubos_net::net::Handle) -> String<24> {
    let mut result = String::new();
    if let Some(unix_secs) = net.unix_secs() {
        let time = ubos_net::ntp::format_utc_time(unix_secs);
        let _ = result.push_str(time.as_str());
    }
    result
}

/// Write a 405 with the `Allow` header RFC 7231 requires on it.
pub(crate) async fn write_method_not_allowed<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    entry: &PathRoutes,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    let body = b"method not allowed";
    let allow = entry.allow();
    let content_length = ubos_http::format_content_length(body.len());

    let mut headers: heapless::Vec<(&str, &str), { ubos_http::MAX_RESPONSE_HEADERS }> =
        heapless::Vec::new();
    headers
        .push(("Allow", allow.as_str()))
        .expect("BUG: response header vec sized for max headers");
    headers
        .push(("Content-Type", "text/plain"))
        .expect("BUG: response header vec sized for max headers");
    headers
        .push(("Content-Length", content_length.as_str()))
        .expect("BUG: response header vec sized for max headers");

    ubos_http::write_response(connection, Status::METHOD_NOT_ALLOWED, &headers, body).await
}

/// Serialize `value` to `scratch`, then write a 200 JSON response, or a
/// 500 when serialization fails, which the plain serde derivations make
/// a firmware bug.
async fn serialize_and_respond<T, const N: usize, V: serde::Serialize>(
    connection: &mut Connection<'_, T, N>,
    scratch: &mut [u8],
    value: &V,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    if let Ok(length) = serde_json_core::to_slice(value, scratch) {
        write_json_response(connection, Status::OK, &scratch[..length]).await
    } else {
        // The body stays JSON so a machine client parses the failure with
        // the same decoder.
        write_message(
            connection,
            Status::INTERNAL_SERVER_ERROR.with_message("serialization error"),
        )
        .await
    }
}

/// Handle `GET /api/system/asic`.
async fn handle_asic<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    scratch: &mut [u8],
    mining_info: &'static ubos_config::MiningInfo,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    serialize_and_respond(connection, scratch, mining_info).await
}

/// Handle `GET /api/system/thermal`: the accepted ranges of the kinds
/// that the board reads, so the webui pulls its input bounds from the
/// source the firmware validates against.
async fn handle_thermal<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    scratch: &mut [u8],
    thermal_info: &'static ubos_config::ThermalInfo,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    serialize_and_respond(connection, scratch, thermal_info).await
}

/// Handle `GET /api/system/cooling`; see [`handle_thermal`].
async fn handle_cooling<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    scratch: &mut [u8],
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    serialize_and_respond(connection, scratch, &ubos_config::COOLING_INFO).await
}

/// Handle `GET /api/system/scoreboard`: an empty array.
async fn handle_scoreboard<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    scratch: &mut [u8],
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    let entries: &[SystemScoreboardEntry] = &[];
    if let Ok(length) = serde_json_core::to_slice(entries, scratch) {
        write_json_response(connection, Status::OK, &scratch[..length]).await
    } else {
        write_message(
            connection,
            Status::INTERNAL_SERVER_ERROR.with_message("serialization error"),
        )
        .await
    }
}

/// Handle a not-implemented endpoint with a 501 JSON response.
async fn handle_not_implemented<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    message: &'static str,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    write_message(connection, Status::NOT_IMPLEMENTED.with_message(message)).await
}

/// Write a 200 with `{"message":"ack"}`.
async fn write_ack_response<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    write_message(connection, Status::OK.with_message("ack")).await
}

/// Request body for `POST /api/system/network`.
///
/// Carries the network config fields beside `confirm_after_switch`,
/// which the caller always sends.
#[derive(serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub(crate) struct NetworkPostRequest {
    /// Network mode to apply (DHCP or static).
    mode: ubos_config::NetworkMode,
    /// Desired hostname for the device on the network.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = ubos_config::network::HOSTNAME_MAX)))]
    hostname: heapless::String<{ ubos_config::network::HOSTNAME_MAX }>,
    /// When `true`, arm the 120 s confirm-or-revert window. When `false`,
    /// apply the change live and persist it immediately with no revert.
    confirm_after_switch: bool,
}

/// Write a 503 when the bounded apply channel is full, so the operator
/// retries instead of seeing a success that never took effect.
async fn write_busy<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    write_message(
        connection,
        Status::SERVICE_UNAVAILABLE.with_message("busy, retry"),
    )
    .await
}

/// Handle a POST action endpoint that only logs and acks. Stop, start
/// and the overheat clear carry a `Manager` side effect and are
/// dispatched separately.
async fn handle_action<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    action: &str,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    info!("api action: {}", action);
    write_ack_response(connection).await
}

/// Handle `PATCH /api/system`: a stub that acks. The body is not logged,
/// since a client can send credentials in it.
async fn handle_patch_system<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    body_len: usize,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    info!("api patch /api/system ({} bytes)", body_len);
    write_ack_response(connection).await
}

/// A failed [`read_chunk`], carrying the bytes read before the failure.
enum ChunkReadError {
    Eof { read_so_far: usize },
    Io { read_so_far: usize },
}

/// Fills `buffer[..want]` from `connection`, looping over short reads.
/// Returns the failure instead of acting on it, so each caller keeps its
/// own wording. Free because `Connection` is `edge-http`'s type.
async fn read_chunk<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    buffer: &mut [u8],
    want: usize,
) -> Result<(), ChunkReadError>
where
    T: Read + Write + TcpSplit,
{
    let mut chunk_read = 0usize;
    while chunk_read < want {
        match embedded_io_async::Read::read(connection, &mut buffer[chunk_read..want]).await {
            Ok(0) => {
                return Err(ChunkReadError::Eof {
                    read_so_far: chunk_read,
                });
            }
            Ok(read) => chunk_read += read,
            Err(_) => {
                return Err(ChunkReadError::Io {
                    read_so_far: chunk_read,
                });
            }
        }
    }
    Ok(())
}

/// Begin a JSON response with no `Content-Length`, which edge-http sends
/// as chunked transfer encoding, so the caller writes the body in pieces.
async fn begin_streamed_json<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    let mut headers: heapless::Vec<(&str, &str), { ubos_http::MAX_RESPONSE_HEADERS }> =
        heapless::Vec::new();
    headers
        .push(("Content-Type", "application/json"))
        .expect("BUG: response header vec sized for max headers");
    headers
        .push(("Cache-Control", "no-store"))
        .expect("BUG: response header vec sized for max headers");
    start_response(connection, Status::OK, &headers).await
}

/// The `?since=<u32>` query value, or zero when absent or unparseable. An
/// overflow clamps to `u32::MAX`, so an oversized cursor returns no
/// records rather than the whole ring.
fn parse_since(path: &str) -> u32 {
    let Some((_, query)) = path.split_once('?') else {
        return 0;
    };
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("since=") {
            return match value.parse::<u32>() {
                Ok(seq) => seq,
                Err(error) if *error.kind() == core::num::IntErrorKind::PosOverflow => u32::MAX,
                Err(_) => 0,
            };
        }
    }
    0
}

/// Handle `GET /api/system/events`: the ring as `{"events":[...]}`,
/// oldest first, after `?since=<seq>`. The ring is read in batches by a
/// `seq` cursor, so no buffer scales with its capacity, and the read is
/// bounded to the records present when it began. A ring that wrapped past
/// `since` resumes at the oldest live record, and the `seq` jump is how
/// the browser sees the gap.
async fn handle_events<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
    path: &str,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    let latest_seq = ubos_events::latest_seq();
    let mut cursor = parse_since(path);

    begin_streamed_json(connection).await?;
    embedded_io_async::Write::write_all(connection, EVENTS_OPEN).await?;

    let mut first_emitted = true;
    let mut batch = [ubos_events::EventRecord::EMPTY; EVENT_BATCH];
    while cursor < latest_seq {
        let count = ubos_events::snapshot_after(&mut batch, cursor);
        if count == 0 {
            break;
        }
        for record in &batch[..count] {
            cursor = record.seq;
            let mut buffer = [0u8; EVENT_JSON_MAX];
            let Ok(written) =
                serde_json_core::to_slice(&EventRecordJson::from(record), &mut buffer)
            else {
                warn!(
                    "events: record seq {} exceeds {}B buffer; skipped",
                    record.seq, EVENT_JSON_MAX
                );
                continue;
            };
            if !first_emitted {
                embedded_io_async::Write::write_all(connection, b",").await?;
            }
            embedded_io_async::Write::write_all(connection, &buffer[..written]).await?;
            first_emitted = false;
        }
    }

    embedded_io_async::Write::write_all(connection, EVENTS_CLOSE).await?;
    Ok(())
}

/// Handle `GET /api/system/events/catalog`: the definition of every event
/// of the image.
async fn handle_events_catalog<T, const N: usize>(
    connection: &mut Connection<'_, T, N>,
) -> Result<(), HttpError<T::Error>>
where
    T: Read + Write + TcpSplit,
{
    begin_streamed_json(connection).await?;
    embedded_io_async::Write::write_all(connection, b"[").await?;

    let mut first_def = true;
    for def in ubos_events::catalog() {
        let mut buffer = [0u8; DEF_JSON_MAX];
        let Ok(written) = serde_json_core::to_slice(&EventDefJson::from(def), &mut buffer) else {
            warn!(
                "events: catalog def code {} exceeds {}B buffer; skipped",
                def.code, DEF_JSON_MAX
            );
            continue;
        };
        if !first_def {
            embedded_io_async::Write::write_all(connection, b",").await?;
        }
        embedded_io_async::Write::write_all(connection, &buffer[..written]).await?;
        first_def = false;
    }

    embedded_io_async::Write::write_all(connection, b"]").await?;
    Ok(())
}

/// The framing the events handler streams around its records: the
/// opening of [`crate::schema::events::EventsResponse`] and its close.
/// A test holds them to that struct's serialization.
pub(crate) const EVENTS_OPEN: &[u8] = b"{\"events\":[";
pub(crate) const EVENTS_CLOSE: &[u8] = b"]}";

/// Records copied from the ring per batch, so the events endpoint costs
/// no RAM that scales with the ring capacity.
const EVENT_BATCH: usize = 16;

/// Longest serialised event record, with its leading comma, plus headroom.
const EVENT_JSON_MAX: usize = 128;

/// Longest serialised event definition: a full-width code, a severity, a
/// format string of about 169 bytes, six quoted arg widths, and the words
/// of the causes an event may carry.
const DEF_JSON_MAX: usize = 256 + ubos_events::MAX_CAUSE_JSON;

impl RestApiService {
    /// Assert the OTA stop and wait for the miner to stop, which an upload does
    /// before it touches flash. Returns `false` if the miner does not stop in
    /// [`MINING_STOP_TIMEOUT`].
    async fn quiesce_mining(&self) -> bool {
        self.manager.send(ManagerMessage::OtaBegin).await;
        self.mining.wait_stopped(MINING_STOP_TIMEOUT).await
    }

    /// Downgrade the config for the image that `ota` staged, and wait until
    /// the config task has stored the record that the image reads.
    ///
    /// Called after `finish` accepted the image and before the reboot, so
    /// the image boots on a record it reads. A target that cannot tell what
    /// the image reads downgrades nothing.
    async fn downgrade_config(&self, ota: &dyn crate::ota::OtaTarget) {
        let Some(staged) = ota.staged_config() else {
            info!(
                "OTA: the config that the image reads is not known, rebooting without the config downgrade"
            );
            return;
        };
        if !self.config.downgrade(staged).await {
            warn!("OTA: the config task did not answer, rebooting without the config downgrade");
        }
    }

    /// Handle `GET /api/system/info`.
    async fn handle_info<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        scratch: &mut [u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let Self {
            board_name, build, ..
        } = *self;
        let mining_info = self.config.mining_info();
        let uptime_seconds = Instant::now().as_secs();
        let chain_stats = self.mining.chains();
        let hashrate_hps = chain_stats.machine_hashrate();
        let fan = self.cooling.current();
        let fan_speeds = fan.as_ref().map_or(&[][..], |f| f.rpms.as_slice());
        let fan_pwm = fan.map_or_else(FanPwm::default, |f| f.pwm);
        let pools_bitmap = self.stratum.pool_alive_bitmap();
        let shares_accepted = self.stratum.shares_accepted();
        let shares_rejected = self.stratum.shares_rejected();
        let shares_total = chain_stats.machine_valid_share_count();
        // The `Config` snapshot is dropped before the await, so only the
        // hostname rides the response future.
        let configured_hostname = self.config.current().await.network.hostname;
        let hostname = if configured_hostname.is_empty() {
            board_name
        } else {
            configured_hostname.as_str()
        };

        let ota_info = crate::ota::ota_info();

        let mining_state = self.mining.state();
        let (stopped, stop_reason) = crate::rest::stop_state(
            self.thermal.is_dangerous(),
            mining_state,
            self.manager.stop_reasons(),
        );

        let hw_info = HwInfo {
            brand_name: self.identity.brand_name.clone(),
            product_name: self.identity.product_name.clone(),
            nominal_hashrate: self.identity.nominal_hashrate,
            hardware_id: self.identity.hardware_id.clone(),
            bootloader_version: self.identity.bootloader_version.clone(),
            fan_controller_version: self.identity.fan_controller_version.clone(),
            psu_model: self.psu.model(),
            hashboard_ids: hashboard_ids(self.identity),
            chains_present: chain_stats.present_chain_count(),
        };

        let info = SystemInfo {
            api_variant: API_VARIANT,
            board_name,
            build,
            hostname,
            hashrate: hashrate_hps,
            uptime_seconds,
            fan_speeds,
            fan_pwm,
            pools_bitmap,
            ip: build_ip_string(self.net),
            time: build_time_string(self.net),
            asic_count: mining_info.asic_count,
            asic_model: mining_info.asic_model,
            default_frequency: mining_info.default_frequency,
            default_voltage: mining_info.default_voltage,
            shares_accepted,
            shares_rejected,
            shares_total,
            best_nonce_diff: 0,
            best_session_nonce_diff: 0,
            ota: ota_info,
            mining_state: mining_state.map(crate::schema::state::ApiMiningState::from),
            stopped,
            stop_reason,
            hw_info,
        };

        serialize_and_respond(connection, scratch, &info).await
    }

    /// Handle `GET /api/system/temperature`.
    ///
    /// Returns the temperatures of the newest tick that the thermal loop
    /// holds, the ambient reading and the kind the fan control follows.
    async fn handle_temperature<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        scratch: &mut [u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let temps = self.thermal.filtered();
        let stats = |source| temps.and_then(|temps| temps.temp_stats(source));
        let chip = stats(Source::Chip);
        let hashboard = stats(Source::Hashboard);
        let body = SystemTemperature {
            chip_max: chip.map(|stats| stats.max.celsius_i32()),
            chip_min: chip.map(|stats| stats.min.celsius_i32()),
            chip_mean: chip.map(|stats| stats.mean.celsius_i32()),
            hashboard_max: hashboard.map(|stats| stats.max.celsius_i32()),
            hashboard_min: hashboard.map(|stats| stats.min.celsius_i32()),
            hashboard_mean: hashboard.map(|stats| stats.mean.celsius_i32()),
            ambient: self.thermal.ambient().map(Temperature::celsius_i32),
            control_source: self.cooling.current().and_then(|fan| fan.control_source),
        };
        serialize_and_respond(connection, scratch, &body).await
    }

    /// Handle `GET /api/system/pools`: the share counters of each pool
    /// slot, in the order of the slots.
    async fn handle_pools<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        scratch: &mut [u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let pools: [SystemPool; ubos_config::POOL_SLOTS] = core::array::from_fn(|slot| {
            SystemPool::from(self.stratum.slot(slot).unwrap_or_default())
        });
        serialize_and_respond(connection, scratch, &pools).await
    }

    /// Handle `GET /api/system/statistics`: the fixed label set with no rows.
    async fn handle_statistics<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        scratch: &mut [u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let current_timestamp = self
            .net
            .unix_secs()
            .map_or(0, |unix_secs| unix_secs.saturating_mul(1_000));

        let statistics = SystemStatistics {
            current_timestamp,
            labels: LABELS,
            statistics: &[],
        };

        serialize_and_respond(connection, scratch, &statistics).await
    }

    /// Handle `GET /api/system/network`.
    async fn handle_network_get<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        scratch: &mut [u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let seconds_remaining = self.config.pending_seconds_remaining();
        // While a change is pending the live address already reflects the
        // preview, so the previewed mode is reported with it.
        let mode = match self.config.pending_mode_is_static() {
            Some(true) => "static",
            Some(false) => "dhcp",
            None => match self.config.current().await.network.mode {
                ubos_config::NetworkMode::Dhcp => "dhcp",
                ubos_config::NetworkMode::Static { .. } => "static",
            },
        };
        let live = self.stack.config_v4();
        let address = live.as_ref().map(|c| c.address.address().octets());
        let prefix_len = live.as_ref().map(|c| c.address.prefix_len());
        let gateway = live.as_ref().and_then(|c| c.gateway.map(|gw| gw.octets()));
        let mut dns = heapless::Vec::new();
        if let Some(ref config) = live {
            for server in &config.dns_servers {
                // Same capacity as `dns_servers`, so the push cannot fail.
                let _ = dns.push(server.octets());
            }
        }
        let status = SystemNetwork {
            mode,
            pending: seconds_remaining > 0,
            seconds_remaining,
            address,
            prefix_len,
            gateway,
            dns,
        };
        serialize_and_respond(connection, scratch, &status).await
    }

    /// Handle `POST /api/system/network`: validate the body and forward it as
    /// [`ubos_config::Message::ApplyNetwork`].
    async fn handle_network_post<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        body: &[u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        let Ok((request, _)) = serde_json_core::de::from_slice::<NetworkPostRequest>(body) else {
            return write_message(connection, Status::BAD_REQUEST.with_message("invalid JSON"))
                .await;
        };
        let network = ubos_config::NetworkConfig {
            mode: request.mode,
            hostname: request.hostname,
        };
        if let Err(message) = network.validate() {
            return write_message(connection, Status::BAD_REQUEST.with_message(message)).await;
        }
        // A static change without the confirm window persists an address a
        // reboot cannot recover from. DHCP self-heals, so it can opt out.
        if matches!(network.mode, ubos_config::NetworkMode::Static { .. })
            && !request.confirm_after_switch
        {
            return write_message(
                connection,
                Status::BAD_REQUEST
                    .with_message("static address changes require the confirm window"),
            )
            .await;
        }
        if !self.config.try_send(ubos_config::Message::ApplyNetwork {
            network,
            confirm: request.confirm_after_switch,
        }) {
            return write_busy(connection).await;
        }
        write_json_response(connection, Status::OK, b"{\"ok\":true}").await
    }

    /// Handle `POST /api/system/network/confirm`.
    async fn handle_network_confirm<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        if !self.config.try_send(ubos_config::Message::ConfirmNetwork) {
            return write_busy(connection).await;
        }
        write_ack_response(connection).await
    }

    /// Handle `POST /api/system/network/revert`.
    async fn handle_network_revert<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        if !self.config.try_send(ubos_config::Message::RevertNetwork) {
            return write_busy(connection).await;
        }
        write_ack_response(connection).await
    }

    /// Handle `POST /api/system/start`. `Start` lifts only the operator's
    /// own stop, so a start while the dangerous temperature flag is set, or
    /// while mining holds the rail off for a missing temperature, answers 409
    /// rather than acking a stop that stands; see "The overheat stop" in
    /// `docs/MINING.md` and "The missing temperature stop" in
    /// [`ubos_mining::miner`]. A stop for a failed chain gets its start,
    /// because a start is what ends it; see "The failed chain stop" there.
    async fn handle_start<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        if self.thermal.is_dangerous() {
            return write_message(
                connection,
                Status::CONFLICT.with_message("an overheat stop stands; clear it to start"),
            )
            .await;
        }
        if self.mining.state() == Some(ubos_mining::MiningState::NoTemperature) {
            return write_message(
                connection,
                Status::CONFLICT.with_message(
                    "The board has no temperature reading. Clear the stop to start mining.",
                ),
            )
            .await;
        }
        crate::events::user_requested_start();
        self.manager.send(ManagerMessage::Start).await;
        handle_action(connection, "start").await
    }

    /// Handle `POST /api/system/thermal/clear`, which clears the stop and
    /// starts mining. It logs the start as `handle_start` does, because on
    /// either route the operator asked for mining to start.
    async fn handle_thermal_clear<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        crate::events::user_cleared_thermal_halt();
        crate::events::user_requested_start();
        self.thermal.acknowledge();
        self.manager.send(ManagerMessage::Start).await;
        handle_action(connection, "thermal/clear").await
    }

    /// Handle `POST /api/system/factory_reset`. The config task wipes the
    /// config and only then requests the reboot, so the erase completes
    /// before the reset. Sessions are cleared up front so the cookie cannot
    /// authenticate in the window before the reset fires.
    async fn handle_factory_reset<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        ubos_auth::session::clear_all_sessions();
        self.config.send(ubos_config::Message::FactoryReset).await;
        write_ack_response(connection).await
    }

    /// Ends an upload that failed partway with `error`. It records the error,
    /// aborts the write of the target, starts mining so the board keeps
    /// hashing, and answers the client, which is what every failure after
    /// `begin` does.
    async fn fail_upload<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        ota: &mut dyn OtaTarget,
        error: OtaError,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        ota_session().fail(ota, error);
        self.manager.send(ManagerMessage::OtaEnd).await;
        write_message(connection, error.into()).await
    }

    /// Handle `POST /api/system/OTA` — streaming firmware upload.
    ///
    /// Streams the request body directly from the TCP connection into the
    /// inactive OTA slot via `ota.write_chunk()`. The read loop consumes
    /// exactly `content_length` bytes in [`OTA_CHUNK_SIZE`]-byte chunks; a
    /// short [`OTA_DRAIN_DELAY_MS`] delay between sector writes lets the
    /// network task drain the chip buffer and feed the watchdog. On success
    /// the handler writes a 200 ack and then calls `ota.reboot_into_new()`,
    /// which never returns.
    ///
    /// Error responses:
    /// - 501 — no `OtaTarget` supplied (board not capable).
    /// - 411 — no `Content-Length` header.
    /// - 413 — image larger than the target's max image size.
    /// - 400 — image smaller than [`OTA_MIN_IMAGE_BYTES`].
    /// - 503 — mining failed to stop within the timeout.
    /// - the [`ubos_http::StatusMessage`] of the [`OtaError`] when `begin`, a read of the
    ///   body, `write_chunk` or `finish` fails.
    #[allow(clippy::too_many_lines)]
    pub(crate) async fn handle_ota<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        content_length: Option<u64>,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        // Rejected on headers before the mutex, so a bad request never holds
        // the upload lock.
        let Some(image_bytes) = content_length else {
            return write_message(
                connection,
                Status::LENGTH_REQUIRED.with_message("Content-Length required for OTA upload"),
            )
            .await;
        };

        if image_bytes > max_image_bytes() {
            return write_message(
                connection,
                Status::PAYLOAD_TOO_LARGE.with_message("image exceeds maximum slot size"),
            )
            .await;
        }

        if image_bytes < OTA_MIN_IMAGE_BYTES {
            // No session has started, so the phase stays Idle rather than
            // reporting a client mistake as a device error.
            return write_message(
                connection,
                Status::BAD_REQUEST.with_message("image too small"),
            )
            .await;
        }

        // `try_lock`, so a second upload is rejected rather than queued behind
        // a write that ends in a reboot.
        let Ok(mut guard) = crate::ota::target_mutex().try_lock() else {
            return write_message(
                connection,
                Status::CONFLICT.with_message("an update is already in progress"),
            )
            .await;
        };
        let Some(ota) = guard.as_deref_mut() else {
            return write_message(
                connection,
                Status::NOT_IMPLEMENTED.with_message("OTA not available on this board"),
            )
            .await;
        };

        #[allow(clippy::cast_possible_truncation)]
        let total_bytes = image_bytes as usize;

        // Mining stops before any flash access: an in-flight UART DMA transfer
        // on core 1 can race a flash write.
        if !self.quiesce_mining().await {
            warn!("OTA: mining did not stop within timeout; aborting");
            self.manager.send(ManagerMessage::OtaEnd).await;
            return write_message(
                connection,
                Status::SERVICE_UNAVAILABLE.with_message("mining did not stop in time; retry"),
            )
            .await;
        }

        match ota.begin() {
            Ok(()) => {
                ota_session().begin();
            }
            Err(OtaError::NoPartitionTable) => {
                self.manager.send(ManagerMessage::OtaEnd).await;
                return write_message(connection, OtaError::NoPartitionTable.into()).await;
            }
            Err(error) => {
                warn!("OTA begin failed: {:?}", error);
                ota_session().begin_failed(error);
                self.manager.send(ManagerMessage::OtaEnd).await;
                return write_message(connection, error.into()).await;
            }
        }

        let mut chunk_buffer = [0u8; OTA_CHUNK_SIZE];
        let mut bytes_written = 0usize;

        while bytes_written < total_bytes {
            let want = (total_bytes - bytes_written).min(OTA_CHUNK_SIZE);

            match read_chunk(connection, &mut chunk_buffer, want).await {
                Ok(()) => {}
                Err(ChunkReadError::Eof { read_so_far }) => {
                    warn!(
                        "OTA: premature EOF at {}/{} bytes",
                        bytes_written + read_so_far,
                        total_bytes,
                    );
                    return self
                        .fail_upload(connection, ota, OtaError::ShortUpload)
                        .await;
                }
                Err(ChunkReadError::Io { .. }) => {
                    warn!("OTA: read error after {} bytes", bytes_written);
                    return self
                        .fail_upload(connection, ota, OtaError::Connection)
                        .await;
                }
            }

            if let Err(error) = ota.write_chunk(&chunk_buffer[..want]) {
                warn!("OTA write_chunk failed: {:?}", error);
                return self.fail_upload(connection, ota, error).await;
            }
            bytes_written += want;
            #[allow(clippy::cast_possible_truncation)]
            ota_session().chunk_written(bytes_written as u32);
            // See `OTA_DRAIN_DELAY_MS` for why this is a delay and not a yield.
            Timer::after(Duration::from_millis(OTA_DRAIN_DELAY_MS)).await;
        }

        if let Err(error) = ota.finish() {
            warn!("OTA finish failed: {:?}", error);
            return self.fail_upload(connection, ota, error).await;
        }

        self.downgrade_config(ota).await;
        info!(
            "OTA upload complete ({} bytes); rebooting into new slot",
            total_bytes
        );
        ota_session().rebooting();
        // `finish()` marked the swap, so the reboot happens whether or not the
        // ack reaches the client; skipping it would leave mining stopped and
        // the swap pending.
        let _ = write_json_response(connection, Status::OK, b"{\"ok\":true}").await;

        ota.reboot_into_new()
    }

    /// Handle `POST /api/system/OTA/chunk` — single-chunk firmware upload.
    ///
    /// Receives one sector-sized body (at most [`OTA_CHUNK_SIZE`] bytes) and
    /// writes it to the inactive slot. The client sends chunks one at a time,
    /// waiting for the 200 ack before sending the next, so no bytes are
    /// in-flight during the flash write and the W6100's 4 KiB RX buffer
    /// cannot overflow.
    ///
    /// Required headers:
    /// - `X-OTA-Offset` — decimal byte offset where this chunk begins.
    /// - `X-OTA-Final` — present and equal to `"1"` on the last chunk only.
    /// - `Content-Length` — body byte count (required, max [`OTA_CHUNK_SIZE`]).
    ///
    /// Session management:
    /// - `X-OTA-Offset: 0` starts a new session: mining is stopped and
    ///   `begin()` is called. Any in-progress session is implicitly abandoned
    ///   (the target's `begin()` re-arms at offset 0).
    /// - Any other offset continues an existing session. The offset must equal
    ///   the number of bytes already written; a mismatch returns 409.
    ///
    /// Mining stays stopped between chunks and is started only on an error or
    /// via the reboot triggered by the final chunk.
    ///
    /// Error responses:
    /// - 501 — no `OtaTarget` supplied (board not capable).
    /// - 409 — target locked by a concurrent upload, or offset mismatch.
    /// - 411 — `Content-Length` absent.
    /// - 413 — chunk larger than [`OTA_CHUNK_SIZE`].
    /// - 503 — mining did not stop within the timeout (offset-0 only).
    /// - 400 — non-final chunk shorter than one sector.
    /// - the [`ubos_http::StatusMessage`] of the [`OtaError`] when `begin`, a read of the
    ///   chunk, `write_chunk` or `finish` fails, or when the final chunk ends
    ///   an image smaller than [`OTA_MIN_IMAGE_BYTES`].
    ///
    /// Success responses:
    /// - Mid-stream: 200 `{"ok":true,"next":<offset+n>}`.
    /// - Final chunk: 200 `{"ok":true}` then the board reboots.
    ///
    /// `ota_offset` is the parsed value of `X-OTA-Offset`.
    /// `ota_final` is `true` when `X-OTA-Final` equals `"1"`.
    #[allow(clippy::too_many_lines)]
    pub(crate) async fn handle_ota_chunk<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        content_length: Option<u64>,
        ota_offset: u64,
        ota_final: bool,
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        // Rejected on headers before the mutex, so a bad request never holds
        // the upload lock.
        let Some(chunk_bytes) = content_length else {
            return write_message(
                connection,
                Status::LENGTH_REQUIRED.with_message("Content-Length required for OTA chunk"),
            )
            .await;
        };

        if chunk_bytes > OTA_CHUNK_SIZE as u64 {
            return write_message(
                connection,
                Status::PAYLOAD_TOO_LARGE.with_message("chunk exceeds maximum sector size"),
            )
            .await;
        }

        if chunk_bytes == 0 {
            return write_message(connection, Status::BAD_REQUEST.with_message("empty chunk"))
                .await;
        }

        if ota_offset.saturating_add(chunk_bytes) > max_image_bytes() {
            return write_message(
                connection,
                Status::PAYLOAD_TOO_LARGE.with_message("image exceeds maximum slot size"),
            )
            .await;
        }

        // `try_lock`, so a second upload is rejected rather than queued behind
        // a write that ends in a reboot.
        let Ok(mut guard) = crate::ota::target_mutex().try_lock() else {
            return write_message(
                connection,
                Status::CONFLICT.with_message("an update is already in progress"),
            )
            .await;
        };
        let Some(ota) = guard.as_deref_mut() else {
            return write_message(
                connection,
                Status::NOT_IMPLEMENTED.with_message("OTA not available on this board"),
            )
            .await;
        };

        #[allow(clippy::cast_possible_truncation)]
        let chunk_size = chunk_bytes as usize;

        if ota_offset == 0 {
            // A prior session still active is aborted first, so its core park,
            // breadcrumb and write offset are reset before the slot re-arms.
            if ota.bytes_written().is_some() {
                warn!("OTA chunk: offset 0 with active session; aborting prior session");
                ota.abort();
            }
            if !self.quiesce_mining().await {
                warn!("OTA chunk: mining did not stop within timeout; aborting");
                self.manager.send(ManagerMessage::OtaEnd).await;
                return write_message(
                    connection,
                    Status::SERVICE_UNAVAILABLE.with_message("mining did not stop in time; retry"),
                )
                .await;
            }

            match ota.begin() {
                Ok(()) => {
                    ota_session().begin();
                }
                Err(OtaError::NoPartitionTable) => {
                    self.manager.send(ManagerMessage::OtaEnd).await;
                    return write_message(connection, OtaError::NoPartitionTable.into()).await;
                }
                Err(error) => {
                    warn!("OTA chunk begin failed: {:?}", error);
                    ota_session().begin_failed(error);
                    self.manager.send(ManagerMessage::OtaEnd).await;
                    return write_message(connection, error.into()).await;
                }
            }
        } else {
            // A mismatch is an out-of-order or replayed request.
            let expected = ota.bytes_written().unwrap_or(0);
            #[allow(clippy::cast_possible_truncation)]
            let ota_offset_usize = ota_offset as usize;
            if ota_offset_usize != expected {
                warn!(
                    "OTA chunk: offset mismatch: got {} expected {}",
                    ota_offset_usize, expected,
                );
                return self
                    .fail_upload(connection, ota, OtaError::OffsetMismatch)
                    .await;
            }
        }

        // Every chunk but the last must cover exactly one erase sector.
        // write_chunk rebuilds a fresh updater per call and assumes one chunk
        // maps to one sector; a short non-final chunk would leave write_offset
        // off a sector boundary and let the next chunk re-erase a written sector.
        // The session is armed by this point, so the rejection ends it.
        if !ota_final && chunk_size != OTA_CHUNK_SIZE {
            warn!(
                "OTA chunk: non-final chunk is {} bytes, not a full sector",
                chunk_size,
            );
            return self
                .fail_upload(connection, ota, OtaError::ShortChunk)
                .await;
        }

        let mut chunk_buffer = [0u8; OTA_CHUNK_SIZE];

        match read_chunk(connection, &mut chunk_buffer, chunk_size).await {
            Ok(()) => {}
            Err(ChunkReadError::Eof { read_so_far }) => {
                warn!(
                    "OTA chunk: premature EOF at {}/{} bytes",
                    read_so_far, chunk_size,
                );
                return self
                    .fail_upload(connection, ota, OtaError::ShortUpload)
                    .await;
            }
            Err(ChunkReadError::Io { read_so_far }) => {
                warn!("OTA chunk: read error after {} bytes", read_so_far);
                return self
                    .fail_upload(connection, ota, OtaError::Connection)
                    .await;
            }
        }

        if let Err(error) = ota.write_chunk(&chunk_buffer[..chunk_size]) {
            warn!("OTA chunk write_chunk failed: {:?}", error);
            return self.fail_upload(connection, ota, error).await;
        }

        // Both terms are bounded by the target's max image size.
        #[allow(clippy::cast_possible_truncation)]
        ota_session().chunk_written((ota_offset as u32).saturating_add(chunk_size as u32));

        if ota_final {
            let total_image_bytes = ota_offset.saturating_add(chunk_size as u64);
            if total_image_bytes < OTA_MIN_IMAGE_BYTES {
                return self
                    .fail_upload(connection, ota, OtaError::ShortUpload)
                    .await;
            }

            if let Err(error) = ota.finish() {
                warn!("OTA chunk finish failed: {:?}", error);
                return self.fail_upload(connection, ota, error).await;
            }

            self.downgrade_config(ota).await;
            #[allow(clippy::cast_possible_truncation)]
            let total_bytes = ota_offset as usize + chunk_size;
            info!(
                "OTA chunk upload complete ({} bytes); rebooting into new slot",
                total_bytes,
            );
            ota_session().rebooting();
            // `finish()` marked the swap, so the reboot happens whether or not
            // the ack reaches the client; see `handle_ota`.
            let _ = write_json_response(connection, Status::OK, b"{\"ok\":true}").await;
            ota.reboot_into_new()
        }
        #[allow(clippy::cast_possible_truncation)]
        let next_offset = ota_offset as usize + chunk_size;
        let mut ack_buf = [0u8; 40];
        let mut writer = ubos_http::BufferWriter::new(&mut ack_buf);
        // Plain integer args, so `write!` cannot fail.
        let _ = core::write!(writer, "{{\"ok\":true,\"next\":{next_offset}}}");
        let ack_len = writer.len();
        write_json_response(connection, Status::OK, &ack_buf[..ack_len]).await
    }

    /// Serve the `/api/system/*` request that `route` classified as `route`.
    /// Crate-private because the auth and CSRF gates live in
    /// `RestApiService::handle`.
    pub(crate) async fn dispatch<T, const N: usize>(
        &self,
        connection: &mut Connection<'_, T, N>,
        route: Route,
        path: &str,
        body: &[u8],
    ) -> Result<(), HttpError<T::Error>>
    where
        T: Read + Write + TcpSplit,
    {
        // One scratch per dispatch: the handlers are mutually exclusive.
        let mut scratch = [0u8; SCRATCH_SIZE];
        let scratch = &mut scratch[..];

        match route {
            Route::SystemInfo => self.handle_info(connection, scratch).await,
            Route::SystemAsic => handle_asic(connection, scratch, self.config.mining_info()).await,
            Route::SystemThermal => handle_thermal(connection, scratch, self.thermal_info).await,
            Route::SystemTemperature => self.handle_temperature(connection, scratch).await,
            Route::SystemCooling => handle_cooling(connection, scratch).await,
            Route::SystemPools => self.handle_pools(connection, scratch).await,
            Route::SystemStatistics => self.handle_statistics(connection, scratch).await,
            Route::SystemScoreboard => handle_scoreboard(connection, scratch).await,
            Route::SystemEvents => handle_events(connection, path).await,
            Route::SystemEventsCatalog => handle_events_catalog(connection).await,
            Route::SystemWifiScan | Route::SystemOtaWww => {
                handle_not_implemented(connection, "unsupported on this platform").await
            }
            Route::StopAck => {
                crate::events::user_paused();
                self.manager.send(ManagerMessage::Stop).await;
                handle_action(connection, "stop").await
            }
            Route::StartAck => self.handle_start(connection).await,
            Route::ThermalClearAck => self.handle_thermal_clear(connection).await,
            Route::RestartAck => {
                crate::events::user_restart();
                handle_action(connection, "restart").await?;
                ubos_core::reboot::request_reboot();
                Ok(())
            }
            Route::IdentifyAck => handle_action(connection, "identify").await,
            Route::BlockFoundDismissAck => handle_action(connection, "blockFound/dismiss").await,
            Route::PatchSystem => handle_patch_system(connection, body.len()).await,
            Route::FactoryReset => self.handle_factory_reset(connection).await,
            Route::NetworkGet => self.handle_network_get(connection, scratch).await,
            Route::NetworkPost => self.handle_network_post(connection, body).await,
            Route::NetworkConfirm => self.handle_network_confirm(connection).await,
            Route::NetworkRevert => self.handle_network_revert(connection).await,
        }
    }
}

/// A known route on the `/api/system/*` surface whose body, if it has
/// one, fits the buffer `RestApiService::handle` reads it into.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum Route {
    /// `GET /api/system/info`
    SystemInfo,
    /// `GET /api/system/asic`
    SystemAsic,
    /// `GET /api/system/thermal`
    SystemThermal,
    /// `GET /api/system/temperature`
    SystemTemperature,
    /// `GET /api/system/cooling`
    SystemCooling,
    /// `GET /api/system/pools`
    SystemPools,
    /// `GET /api/system/statistics`
    SystemStatistics,
    /// `GET /api/system/scoreboard`
    SystemScoreboard,
    /// `GET /api/system/events`
    SystemEvents,
    /// `GET /api/system/events/catalog`
    SystemEventsCatalog,
    /// `GET /api/system/wifi/scan`
    SystemWifiScan,
    /// `POST /api/system/OTAWWW`
    SystemOtaWww,
    /// `POST /api/system/stop`
    StopAck,
    /// `POST /api/system/start`
    StartAck,
    /// `POST /api/system/thermal/clear`
    ThermalClearAck,
    /// `POST /api/system/restart`
    RestartAck,
    /// `POST /api/system/identify`
    IdentifyAck,
    /// `POST /api/system/blockFound/dismiss`
    BlockFoundDismissAck,
    /// `PATCH /api/system`
    PatchSystem,
    /// `POST /api/system/factory_reset`
    FactoryReset,
    /// `GET /api/system/network`
    NetworkGet,
    /// `POST /api/system/network`
    NetworkPost,
    /// `POST /api/system/network/confirm`
    NetworkConfirm,
    /// `POST /api/system/network/revert`
    NetworkRevert,
}

/// A firmware upload on the `/api/system/*` surface.
///
/// Its handler reads the body from the connection itself, because an
/// image and one chunk of it are both larger than the buffer
/// `RestApiService::handle` reads a body into.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum Upload {
    /// `POST /api/system/OTA`
    Image,
    /// `POST /api/system/OTA/chunk`
    Chunk,
}

/// A route that `RestApiService::handle` serves itself, because each one
/// serializes into a buffer of its own size.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum Dashboard {
    /// `GET /api/info`
    Info,
    /// `GET /api/config`
    Config,
    /// `GET /api/system/hardware`
    Hardware,
    /// `POST /api/config`
    ConfigUpdate,
}

/// What a method of a path reaches, by who serves it.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum Endpoint {
    /// Served by [`RestApiService::dispatch`].
    System(Route),
    Upload(Upload),
    Dashboard(Dashboard),
}

/// Outcome of `route()`, kept apart from the response so the table is
/// testable without a `Connection`.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum DispatchOutcome {
    Found(Endpoint),
    /// Known path, wrong method; carries the entry of the path, which
    /// names the methods it answers.
    MethodNotAllowed(&'static PathRoutes),
    NotFound,
}

/// The longest `Allow` header value an entry of [`ROUTES`] gives. A test
/// builds the value of every entry, so a longer one fails there.
const ALLOW_LEN: usize = 16;

/// One path of the `/api/` surface and the methods it answers.
///
/// A path states its methods once, so the router and the `Allow` header
/// of its 405 read the same entry.
#[derive(PartialEq, Eq, Debug)]
pub(crate) struct PathRoutes {
    /// The path, without a query string.
    pub(crate) path: &'static str,
    /// Each method the path answers, with what it reaches.
    pub(crate) methods: &'static [(Method, Endpoint)],
}

impl PathRoutes {
    /// The `Allow` header value of a 405 on this path: its methods in
    /// their order, joined by a comma and a space.
    pub(crate) fn allow(&self) -> String<ALLOW_LEN> {
        let mut allow = String::new();
        for (index, (method, _)) in self.methods.iter().enumerate() {
            let separator = if index == 0 { "" } else { ", " };
            write!(allow, "{separator}{method}").expect("BUG: an Allow value exceeds ALLOW_LEN");
        }
        allow
    }
}

/// Every path of the `/api/` surface, each listed once.
///
/// Every `GET` entry must stay free of side effects: the session cookie
/// is `SameSite=Lax`, so a cross-site link carries it on a top-level
/// `GET`, and a `GET` that acted would act for the site that linked.
/// Nothing checks this.
pub(crate) const ROUTES: &[PathRoutes] = &[
    PathRoutes {
        path: "/api/info",
        methods: &[(Method::Get, Endpoint::Dashboard(Dashboard::Info))],
    },
    PathRoutes {
        path: "/api/config",
        methods: &[
            (Method::Get, Endpoint::Dashboard(Dashboard::Config)),
            (Method::Post, Endpoint::Dashboard(Dashboard::ConfigUpdate)),
        ],
    },
    PathRoutes {
        path: "/api/system/info",
        methods: &[(Method::Get, Endpoint::System(Route::SystemInfo))],
    },
    PathRoutes {
        path: "/api/system/hardware",
        methods: &[(Method::Get, Endpoint::Dashboard(Dashboard::Hardware))],
    },
    PathRoutes {
        path: "/api/system/asic",
        methods: &[(Method::Get, Endpoint::System(Route::SystemAsic))],
    },
    PathRoutes {
        path: "/api/system/thermal",
        methods: &[(Method::Get, Endpoint::System(Route::SystemThermal))],
    },
    PathRoutes {
        path: "/api/system/temperature",
        methods: &[(Method::Get, Endpoint::System(Route::SystemTemperature))],
    },
    PathRoutes {
        path: "/api/system/cooling",
        methods: &[(Method::Get, Endpoint::System(Route::SystemCooling))],
    },
    PathRoutes {
        path: "/api/system/pools",
        methods: &[(Method::Get, Endpoint::System(Route::SystemPools))],
    },
    PathRoutes {
        path: "/api/system/statistics",
        methods: &[(Method::Get, Endpoint::System(Route::SystemStatistics))],
    },
    PathRoutes {
        path: "/api/system/scoreboard",
        methods: &[(Method::Get, Endpoint::System(Route::SystemScoreboard))],
    },
    PathRoutes {
        path: "/api/system/events",
        methods: &[(Method::Get, Endpoint::System(Route::SystemEvents))],
    },
    PathRoutes {
        path: "/api/system/events/catalog",
        methods: &[(Method::Get, Endpoint::System(Route::SystemEventsCatalog))],
    },
    PathRoutes {
        path: "/api/system/wifi/scan",
        methods: &[(Method::Get, Endpoint::System(Route::SystemWifiScan))],
    },
    PathRoutes {
        path: "/api/system/OTA",
        methods: &[(Method::Post, Endpoint::Upload(Upload::Image))],
    },
    PathRoutes {
        path: "/api/system/OTA/chunk",
        methods: &[(Method::Post, Endpoint::Upload(Upload::Chunk))],
    },
    PathRoutes {
        path: "/api/system/OTAWWW",
        methods: &[(Method::Post, Endpoint::System(Route::SystemOtaWww))],
    },
    PathRoutes {
        path: "/api/system/stop",
        methods: &[(Method::Post, Endpoint::System(Route::StopAck))],
    },
    PathRoutes {
        path: "/api/system/start",
        methods: &[(Method::Post, Endpoint::System(Route::StartAck))],
    },
    PathRoutes {
        path: "/api/system/thermal/clear",
        methods: &[(Method::Post, Endpoint::System(Route::ThermalClearAck))],
    },
    PathRoutes {
        path: "/api/system/restart",
        methods: &[(Method::Post, Endpoint::System(Route::RestartAck))],
    },
    PathRoutes {
        path: "/api/system/identify",
        methods: &[(Method::Post, Endpoint::System(Route::IdentifyAck))],
    },
    PathRoutes {
        path: "/api/system/blockFound/dismiss",
        methods: &[(Method::Post, Endpoint::System(Route::BlockFoundDismissAck))],
    },
    PathRoutes {
        path: "/api/system",
        methods: &[(Method::Patch, Endpoint::System(Route::PatchSystem))],
    },
    PathRoutes {
        path: "/api/system/factory_reset",
        methods: &[(Method::Post, Endpoint::System(Route::FactoryReset))],
    },
    PathRoutes {
        path: "/api/system/network",
        methods: &[
            (Method::Get, Endpoint::System(Route::NetworkGet)),
            (Method::Post, Endpoint::System(Route::NetworkPost)),
        ],
    },
    PathRoutes {
        path: "/api/system/network/confirm",
        methods: &[(Method::Post, Endpoint::System(Route::NetworkConfirm))],
    },
    PathRoutes {
        path: "/api/system/network/revert",
        methods: &[(Method::Post, Endpoint::System(Route::NetworkRevert))],
    },
];

/// Classify a method and path against [`ROUTES`]. Pure, so host tests
/// call it.
pub(crate) fn route(method: Method, path: &str) -> DispatchOutcome {
    let path = path.split_once('?').map_or(path, |(prefix, _)| prefix);
    let Some(entry) = ROUTES.iter().find(|entry| entry.path == path) else {
        return DispatchOutcome::NotFound;
    };
    entry
        .methods
        .iter()
        .find(|(allowed, _)| *allowed == method)
        .map_or(DispatchOutcome::MethodNotAllowed(entry), |(_, endpoint)| {
            DispatchOutcome::Found(*endpoint)
        })
}

/// The serial of each chain that `identity` holds, or `None` for a board
/// that probes no hashboard EEPROM.
fn hashboard_ids(identity: &ubos_machine::hardware::Identity) -> Option<HashboardIds> {
    if identity.hashboards.is_empty() {
        return None;
    }
    Some(
        identity
            .hashboards
            .iter()
            .map(|hashboard| hashboard.as_ref().map(|hashboard| hashboard.serial.clone()))
            .collect(),
    )
}
