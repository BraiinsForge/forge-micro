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

//! REST API handler.
//!
//! Sibling of `dashboard` and serves only the `/api/*` surface behind the
//! router the two share. Same auth profile as the dashboard: Basic for
//! machine clients, session cookie for the SPA, CSRF for
//! session-authenticated mutating requests.
//!
//! # CSRF for an upload in chunks
//!
//! The chunk endpoint asks for a CSRF token by the position of the chunk
//! and by how the caller signed in:
//!
//! - A caller with a session cookie gives a token on the chunk of
//!   offset 0 only. That request starts the session: it stops mining,
//!   cuts the rail and begins the write.
//! - A chunk of a later offset needs no token, because it cannot start
//!   a session. The target mutex and the offset check bind it to the one
//!   upload in progress, and a wrong offset answers 409. A forged chunk
//!   can at most corrupt an upload that then fails the check of the
//!   image, so it installs nothing.
//! - A caller with Basic auth needs no token at all.
//!
//! The pages and the API answer on one port, so a chunk is a same-origin
//! request. The browser sends no preflight and the firmware sends no
//! CORS header, so a chunk costs one request.
//!
//! # `/api/config`
//!
//! `ConfigUpdate` (the `/api/config` GET response and POST body) uses
//! serde's default `snake_case` naming so the wire shape matches the
//! ubos-config field names; consumers of `/api/config` decode keys like
//! `cooldown_temp` and `fixed_fan_pwm`.
//!
//! The old top-level `tuning` and `miner.algorithm` fields no longer apply.
//! The configuration schema hash changes. No version in
//! `ubos/ubos-config/src/versions/` has the schema from before this change, so
//! the firmware cannot upgrade a configuration stored before it.
//! The firmware loads the defaults instead.
//!
//! The rustdoc of [`ubos_config`] holds the meaning and the rules of each
//! section of `/api/config`, and `openapi.json` carries the same text as
//! the description of each field. This table names the owner of each
//! section.
//!
//! | Section | Types | Rules |
//! |---------|-------|-------|
//! | `pool`, `fee`, `fee_permille` | `PoolEntry`, and the fields of `ConfigUpdate` | `PoolEntry::validate`, `MAX_POOL_WEIGHT` |
//! | `thermal` | `ThermalConfig`, `TemperatureDescriptor` | `ThermalConfig::validate`, `ConfigUpdate::validate` |
//! | `cooling` | `CoolingUpdate`, `ControlTarget`, `FanMode` | `CoolingConfig::validate_target` and the two duty validators |
//! | `miner` | `Tuning`, `PowerTarget`, `FrequencyVoltageTarget` | `Tuning::validate`, with the bounds of `/api/system/asic` |
//!
//! `miner.tuning` has the variant name as its one key. A fixed target is
//! `{"Fixed":{"frequency_khz":525000,"voltage_mv":1400}}`. A power target
//! is `{"Power":{"input_power_mw":44000,"efficiency_mj_per_th":40000}}`.
//!
//! `miner.allow_failed_chains` is a boolean, and a `miner` object must
//! hold it. If it is `true`, the machine mines without a chain that the
//! bring-up did not find present. If it is `false`, one failed chain
//! stops the machine. See "The failed chain stop" in
//! [`ubos_mining::miner`].
//!
//! `cooling.target` is one object:
//!
//! ```json
//! {"source": "chip", "temp": 80000}
//! ```
//!
//! Each temperature is an integer in millicelsius, so `67000` is 67 °C.
//!
//! A dangerous limit of `thermal` that is `null` is off, and it does not
//! stop mining. The operator turns a limit off with a `POST` of `null`,
//! and turns it on again with a `POST` of a temperature. The firmware does
//! not keep the temperature of a limit that is off. The firmware refuses a
//! `thermal` in which both limits are `null`, so one limit stays on. It
//! also refuses a temperature for a kind of reading that the board does
//! not measure. `GET /api/system/thermal` tells which kinds the board
//! measures: the dangerous range of each other kind is `null`.
//!
//! A firmware that reads an older config has no limit that is off. After
//! an OTA downgrade that keeps the config, each limit is on. A limit that
//! was off takes the factory value of the board. The downgrade lowers a
//! hashboard limit above the chip limit to the chip limit. It then lowers
//! a cooldown or a cooling target that is not below its limit. The older
//! firmware refuses a config without these changes. A machine that ran
//! above a limit that was off then stops, until the operator raises that
//! limit. This is intended: such a firmware stops at every limit of a
//! kind that the board measures.
//! `docs/OTA.md` tells which downgrade keeps the config.
//!
//! `cooling.target.source` must name a kind of reading that the board
//! measures. `cooling.target.temp` must be less than the dangerous limit
//! of that kind, while that limit is on. The limit of the other kind does
//! not bound it, and the two limits have no order between them.
//!
//! Nothing reads `thermal.cooldown_temp` yet: an overheat stop clears on
//! an acknowledge alone, however far the board cools. The config keeps the
//! value because the work that follows the limit switches needs it. The
//! firmware holds it in its range and below the highest dangerous limit
//! that is on.
//!
//! A change of a pool `weight` takes effect when the config watch restarts
//! the pool sessions. The metric `pool_work_shares{pool=...}` shows the
//! split that the scheduler delivers.
//!
//! The rustdoc of [`ubos_cooling`] says what the fan does with the cooling
//! values: under each mode, at a switch between the modes, while the fan
//! keeps its duty because the control temperature is missing, while the
//! dangerous temperature flag holds the fan at full, and while the rail is
//! off. The crate documentation of [`ubos_cooling`] names the item that
//! holds each rule.

use edge_http::io::Error as HttpError;
use edge_http::io::server::Connection;
use edge_nal::TcpSplit;
use embassy_futures::select::{Either, select};
use embassy_net::Stack;
use embassy_time::{Duration, Instant, Ticker, Timer};
use embedded_io_async::{Read, Write};
use ubos_core::index::HashboardIndex;
use ubos_core::units::{FanPwm, FanRpm, Power, Voltage};
use ubos_logging::{info, warn};
use ubos_manager::{Handle as ManagerHandle, Message as ManagerMessage};
use ubos_thermal::Handle as ThermalHandle;

use ubos_http::{
    Method, RequestParts, Service, Status, read_body, write_json_response, write_message,
    write_status_only,
};

use crate::schema::SystemHardware;
use crate::schema::info::{ApiInfo, ApiInfoChain, ApiInfoOta};
use crate::schema::state::{ApiMiningState, ApiStopReason};
use crate::system::{Dashboard, DispatchOutcome, Endpoint, Upload, route};

/// The path prefix every route in this crate lives under; the router and
/// the mDNS entry both read it.
pub const PATH_PREFIX: &str = "/api/";

ubos_mdns::declare_service!(
    /// The REST API, advertised as `_ubos` with [`PATH_PREFIX`] as its
    /// `path`.
    pub REST_API_SERVICE = ubos_mdns::ServiceEntry {
        service: "_ubos",
        port: ubos_http::consts::Http::PORT,
        txt_keys: &["path"],
        txt_values: &[PATH_PREFIX],
    }
);

/// Whether the board is stopped and the reason it gives, for both info
/// bodies. `dangerous` is the flag of thermal and `mining` is the state
/// of mining, which holds the rail off by itself while the temperature of
/// the control kind is missing and after a chain failed. The missing
/// temperature comes from mining and not from the flag of thermal,
/// because that flag is also set on a good board with its rail off. The
/// flag and the holds of mining lead every reason the manager holds,
/// because the manager holds none of them, and a board reads the same on
/// either route. A failed chain leads only the stop of the operator,
/// because a start ends both and ends no other reason of the manager.
pub(crate) fn stop_state(
    dangerous: bool,
    mining: Option<ubos_mining::MiningState>,
    reasons: ubos_manager::StopReasons,
) -> (bool, Option<ApiStopReason>) {
    if dangerous {
        return (true, Some(ApiStopReason::DangerousTemperature));
    }
    let start_ends_the_mask = reasons
        .clear(ubos_manager::StopReason::UserRequest)
        .is_empty();
    match mining.and_then(ApiStopReason::of_mining) {
        Some(ApiStopReason::ChainFailed) if !start_ends_the_mask => {}
        Some(reason) => return (true, Some(reason)),
        None => {}
    }
    (
        !reasons.is_empty(),
        reasons.dominant().map(ApiStopReason::from),
    )
}

#[cfg(test)]
#[path = "tests/rest.rs"]
mod tests;

/// Body buffer for `/api/info`. `api_info_body_fits_in_buffer` builds the
/// worst-case body, every numeric field at full width and the `chains`
/// array at `MAX_CHAINS`, and pins its length under this size, so a new
/// field that outgrows the buffer fails there instead of truncating the
/// tail.
const API_INFO_BODY_BUFFER_SIZE: usize = 2560;

/// Body buffer for `GET /api/system/hardware`.
/// `worst_case_system_hardware_fits_its_buffer` pins the length of the
/// widest body under this size. The branch that holds it is part of the
/// future of every connection, so each byte here costs each connection.
pub(crate) const HARDWARE_BUFFER_SIZE: usize = 4608;

const CONFIG_ACK_BODY: &[u8] = b"{\"ok\":true}";

/// Body buffer size for `GET /api/config` responses.
///
/// The widest [`ubos_config::ConfigUpdate`] snapshot the buffer has to
/// hold — the operator's three pool slots plus the fee entry and its
/// share the view carries beside them, each entry with 128-byte host
/// and user strings and an
/// SV1 password, a static `network` mode with three resolvers and a
/// 32-byte hostname, a 32-byte `api` username and password, and every
/// numeric field at its longest decimal form — serializes to 2594
/// bytes. The SV1 password is what makes a pool slot
/// widest: 128 bytes of string outruns the SV2 key, which travels as a
/// base58check string rather than as a JSON number array. That total
/// is an upper bound rather than a body this handler can produce:
/// [`ubos_config::ConfigUpdate::from_config`] blanks `api.password`, so
/// every served snapshot is shorter by that field. It blanks nothing
/// else — the pool entries, SV1 passwords included, are served as
/// stored. The figure is measured rather than estimated:
/// `config_response_body_fits_in_buffer` in `tests/rest.rs` builds the
/// snapshot and pins its length exactly, so the figure quoted here
/// cannot drift, and it fails outright if a field addition pushes the
/// body past this buffer. 3072 bytes covers it with margin while
/// keeping the stack budget predictable. A body that outgrows the
/// buffer is caught rather than truncated: `to_slice` returns `Err` and
/// the handler answers 500.
///
/// Per-connection stack cost is `CONFIG_RESPONSE_BUFFER_SIZE` bytes twice
/// over, since [`BODY_READ_BUFFER_SIZE`] tracks this constant; both
/// multiply by `HttpPoolSizes::http` for concurrent
/// connections. If you increase this constant, audit task-stack sizing for
/// all ubos-api consumers.
const CONFIG_RESPONSE_BUFFER_SIZE: usize = 3072;

/// Buffer for POST and PATCH bodies. Tracks [`CONFIG_RESPONSE_BUFFER_SIZE`]
/// so the widest body this API serves is one it accepts back. A larger
/// request answers 413.
const BODY_READ_BUFFER_SIZE: usize = CONFIG_RESPONSE_BUFFER_SIZE;

ubos_events::cause! {
    /// Why `POST /api/config` refused an update. The words only grow at the
    /// end, because a record stores the number of its word.
    #[cfg_attr(feature = "defmt", derive(defmt::Format))]
    pub enum ConfigRejection {
        /// The body is not a config update.
        Json = "invalid_json",
        /// The update does not pass validation.
        Value = "invalid_value",
        /// The body does not fit the read buffer.
        TooLarge = "too_large",
    }
}

/// Records the rejection of a body that does not fit the read buffer, for
/// the one endpoint whose rejections are events.
fn record_oversized_body(outcome: &DispatchOutcome) {
    if matches!(
        outcome,
        DispatchOutcome::Found(Endpoint::Dashboard(Dashboard::ConfigUpdate))
    ) {
        crate::events::config_update_rejected(ConfigRejection::TooLarge);
    }
}

/// The handler of every request under [`PATH_PREFIX`]. It holds the
/// handle of each service whose state the API reports or commands.
pub struct RestApiService {
    /// The control board's product name, e.g. `"W6100-EVB-Pico2"`.
    pub(crate) board_name: &'static str,
    /// The build id the board stamped, cut to
    /// [`crate::ota::MAX_BUILD_ID_LEN`] bytes.
    pub(crate) build: &'static str,
    pub(crate) bounds: &'static ubos_config::MiningBounds,
    pub(crate) thermal_info: &'static ubos_config::ThermalInfo,
    pub(crate) thermal: ThermalHandle,
    pub(crate) manager: ManagerHandle,
    pub(crate) psu: ubos_psu::Handle,
    pub(crate) cooling: ubos_cooling::Handle,
    pub(crate) mining: ubos_mining::Handle,
    pub(crate) net: ubos_net::net::Handle,
    pub(crate) config: ubos_config::Handle,
    pub(crate) stratum: stratum_client::PoolCountersHandle,
    pub(crate) stack: Stack<'static>,
    pub(crate) identity: &'static ubos_machine::hardware::Identity,
}

impl RestApiService {
    /// The value goes into a `StaticCell` and every worker task takes the
    /// `&'static` reference.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        board_name: &'static str,
        build: &'static str,
        bounds: &'static ubos_config::MiningBounds,
        thermal_info: &'static ubos_config::ThermalInfo,
        thermal: ThermalHandle,
        manager: ManagerHandle,
        psu: ubos_psu::Handle,
        cooling: ubos_cooling::Handle,
        mining: ubos_mining::Handle,
        net: ubos_net::net::Handle,
        config: ubos_config::Handle,
        stratum: stratum_client::PoolCountersHandle,
        stack: Stack<'static>,
        identity: &'static ubos_machine::hardware::Identity,
    ) -> Self {
        Self {
            board_name,
            build: crate::ota::truncate_build_id(build),
            bounds,
            thermal_info,
            thermal,
            manager,
            psu,
            cooling,
            mining,
            net,
            config,
            stratum,
            stack,
            identity,
        }
    }

    /// The `/api/info` snapshot, read from every subsystem the body
    /// reports. Each read is a lock-free snapshot, so an upload holding
    /// the OTA target mutex never blocks the dashboard's poll.
    fn info(&self) -> ApiInfo {
        let chains = self.mining.chains();
        let chain_readings = self.thermal.chains();
        let fan = self.cooling.current();
        let psu_reading = self.psu.current();
        let mining_state = self.mining.state();
        let (stopped, stop_reason) = stop_state(
            self.thermal.is_dangerous(),
            mining_state,
            self.manager.stop_reasons(),
        );
        let ota = crate::ota::ota_info().map(|info| {
            ApiInfoOta::new(
                info,
                crate::ota::ota_session().snapshot(),
                crate::ota::reset_diag(),
            )
        });
        ApiInfo {
            name: self.board_name,
            hashrate: chains.machine_hashrate(),
            uptime: Instant::now().as_secs(),
            fan_rpm: fan.map_or_else(FanRpm::default, |f| f.rpms.fastest()),
            fan_pwm: fan.map_or_else(FanPwm::default, |f| f.pwm),
            power_in: psu_reading.map_or_else(Power::default, |r| r.input_power),
            power_out: psu_reading.map_or_else(Power::default, |r| r.output_power),
            power_target: self.mining.power_target(),
            psu_voltage_set: psu_reading.map_or_else(Voltage::default, |r| r.output_voltage_set),
            psu_voltage_measured: psu_reading
                .map_or_else(Voltage::default, |r| r.output_voltage_measured),
            psu_fault: psu_reading.is_some_and(|r| r.sensor_fault),
            pools: self.stratum.pool_alive_bitmap(),
            net_confirm_seconds: self.config.pending_seconds_remaining(),
            running: matches!(mining_state, Some(ubos_mining::MiningState::Running)),
            mining_state: mining_state.map(ApiMiningState::from),
            stopped,
            stop_reason,
            // One entry per chain the board wired up. The snapshot holds
            // at most `MAX_CHAINS` of them, so `collect` cannot overflow
            // the vector.
            chains: chains
                .iter()
                .enumerate()
                .zip(HashboardIndex::range(chain_readings.slots()))
                .map(|((chain, stats), index)| {
                    ApiInfoChain::new(chain, stats, chain_readings.dies(index))
                })
                .collect(),
            ip: crate::system::build_ip_string(self.net),
            mac: crate::system::build_mac_string(self.net),
            time: crate::system::build_time_string(self.net),
            build: self.build,
            product_name: self.identity.product_name.clone(),
            nominal_hashrate: self.identity.nominal_hashrate,
            ota,
        }
    }

    /// Answer `GET /api/info` with the telemetry snapshot.
    ///
    /// A method of its own so the body buffer and the one await that
    /// holds it stay out of the branches of `handle`.
    async fn serve_info<TcpSocket, const N: usize>(
        &self,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        let mut body_buf = [0u8; API_INFO_BODY_BUFFER_SIZE];
        // The snapshot is a temporary, so it does not live on the
        // future across the write.
        let serialize_result = serde_json_core::ser::to_slice(&self.info(), &mut body_buf);
        // Both outcomes share one await: a buffer held across two
        // awaits grows every HTTP worker by its size.
        let (status, body): (Status, &[u8]) = if let Ok(length) = serialize_result {
            (Status::OK, &body_buf[..length])
        } else {
            warn!("info: failed to serialize ApiInfo response");
            (
                Status::INTERNAL_SERVER_ERROR,
                b"{\"message\":\"serialization error\"}",
            )
        };
        write_json_response(connection, status, body).await
    }

    /// Answer `GET /api/config` with the configuration snapshot.
    ///
    /// A method of its own so the body buffer stays out of the branches
    /// of `handle`.
    async fn serve_config<TcpSocket, const N: usize>(
        &self,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        // The view is read before the buffer exists, so the
        // future holds the buffer across the write only.
        let response = self.config.view().await;
        let mut body_buf = [0u8; CONFIG_RESPONSE_BUFFER_SIZE];
        // Drop the response struct before the await so it does
        // not live on the rest_api future stack across
        // write_json_response.
        let serialize_result = {
            let response = response;
            serde_json_core::ser::to_slice(&response, &mut body_buf)
        };
        let Ok(length) = serialize_result else {
            warn!("config: failed to serialize ConfigUpdate response");
            return write_message(
                connection,
                Status::INTERNAL_SERVER_ERROR.with_message("config serialize failed"),
            )
            .await;
        };
        write_json_response(connection, Status::OK, &body_buf[..length]).await
    }

    /// Answer `GET /api/system/hardware` with what identifies the machine.
    ///
    /// A method of its own so the body buffer stays out of the branches
    /// of `handle`.
    async fn serve_hardware<TcpSocket, const N: usize>(
        &self,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        let mut body_buf = [0u8; HARDWARE_BUFFER_SIZE];
        let serialize_result = serde_json_core::ser::to_slice(
            &SystemHardware::new(self.identity, self.psu.model()),
            &mut body_buf,
        );
        let Ok(length) = serialize_result else {
            warn!("hardware: the body does not fit its buffer");
            return write_message(
                connection,
                Status::INTERNAL_SERVER_ERROR.with_message("hardware serialize failed"),
            )
            .await;
        };
        write_json_response(connection, Status::OK, &body_buf[..length]).await
    }

    /// Answer `POST /api/config` by validating the update in `body` and
    /// sending the merged config to the config task.
    ///
    /// A method of its own so the validation branches stay out of
    /// `handle`.
    async fn update_config<TcpSocket, const N: usize>(
        &self,
        connection: &mut Connection<'_, TcpSocket, N>,
        body: &[u8],
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        info!("config update ({} bytes)", body.len());
        let Ok((mut update, _)) =
            serde_json_core::de::from_slice::<ubos_config::ConfigUpdate>(body)
        else {
            warn!("config: rejected POST /api/config with invalid JSON");
            crate::events::config_update_rejected(ConfigRejection::Json);
            return write_message(
                connection,
                Status::BAD_REQUEST.with_message("invalid config update JSON"),
            )
            .await;
        };

        let current = self.config.current().await;

        // An empty password means the operator did not re-type the
        // current secret. It is restored before validation, so the
        // stored value is the one checked.
        if let Some(ref mut api) = update.api
            && api.password.is_empty()
        {
            api.password = current.api.password.clone();
        }

        if let Err(reason) = update.validate(&current, self.bounds, &self.thermal_info.bounds) {
            warn!("config: rejected POST /api/config: {}", reason);
            crate::events::config_update_rejected(ConfigRejection::Value);
            return write_message(connection, Status::BAD_REQUEST.with_message(reason)).await;
        }

        let mut new_config = current;
        update.apply(&mut new_config);
        self.config
            .send(ubos_config::Message::Update(new_config))
            .await;
        write_json_response(connection, Status::OK, CONFIG_ACK_BODY).await
    }
}

impl Service for RestApiService {
    // The line count comes from the gates every request passes in order
    // and from the two uploads, which this function calls itself so their
    // futures stay out of `dispatch` and its scratch buffer.
    #[allow(clippy::too_many_lines)]
    async fn handle<TcpSocket, const N: usize>(
        &self,
        peer_ip: core::net::IpAddr,
        parts: &RequestParts,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        let method = parts.method;
        let path = parts.path.as_str();
        let authorization = parts.authorization.as_deref();
        let cookie = parts.cookie.as_deref();
        let content_length = parts.content_length;

        // No anonymous endpoint exists under this prefix. CSRF is checked
        // after the body is read, so an oversized body does not burn the
        // session's token.
        let identity_policy = ubos_auth::Policy {
            allow_anonymous: false,
        };
        let auth_ctx =
            match ubos_auth::gate_identity(peer_ip, authorization, cookie, &identity_policy) {
                Err(ubos_auth::Rejection::NotAllowed) => {
                    return write_message(
                        connection,
                        Status::UNAUTHORIZED.with_message("Client not in allowed network range"),
                    )
                    .await;
                }
                Err(_) => {
                    // The challenge header goes with this answer, and
                    // `write_message` sends no header of the caller, so
                    // the body is written out here.
                    return write_status_only(
                        connection,
                        Status::UNAUTHORIZED,
                        "application/json",
                        &[("WWW-Authenticate", "Basic realm=\"ubos\"")],
                        b"{\"message\":\"unauthorized\"}",
                    )
                    .await;
                }
                Ok(auth_ctx) => auth_ctx,
            };

        let is_mutating = matches!(method, Method::Post | Method::Patch | Method::Delete);

        // An upload reads the connection itself, because a firmware image
        // and one chunk of it are both larger than `body_buffer`. The
        // outcome states that, so the body stays unread here.
        let outcome = route(method, path);
        let streams_body = matches!(outcome, DispatchOutcome::Found(Endpoint::Upload(_)));

        // Read mutating request bodies before the CSRF check so an
        // oversized payload returns 413 without consuming the token.
        let mut body_buffer = [0u8; BODY_READ_BUFFER_SIZE];
        let body: &[u8] = if is_mutating && !streams_body {
            let Some(bytes) = read_body(connection, &mut body_buffer, content_length).await else {
                record_oversized_body(&outcome);
                return write_status_only(
                    connection,
                    Status::PAYLOAD_TOO_LARGE,
                    "text/plain",
                    &[],
                    b"payload too large",
                )
                .await;
            };
            bytes
        } else {
            &[]
        };

        // Only the offset-0 chunk, which starts a session, consumes a CSRF
        // token. A continuation is bound to the in-progress session by the
        // target mutex and the offset check, so a forged one can at most
        // corrupt an upload that then fails validation; it cannot start one.
        let ota_offset = parts
            .ota_offset
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok());
        let is_ota_continuation = outcome
            == DispatchOutcome::Found(Endpoint::Upload(Upload::Chunk))
            && ota_offset.is_some_and(|offset| offset > 0);

        // Basic-authenticated requests are exempt: only a session cookie can
        // be forged cross-site. The identity resolved above is reused, so the
        // body read between the two cannot change who is checked.
        if is_mutating
            && !is_ota_continuation
            && ubos_auth::check_csrf(&auth_ctx, parts.csrf.as_deref()).is_err()
        {
            return write_message(
                connection,
                Status::FORBIDDEN.with_message("CSRF token invalid or missing"),
            )
            .await;
        }

        match outcome {
            DispatchOutcome::Found(Endpoint::Upload(Upload::Image)) => {
                self.handle_ota(connection, content_length).await
            }
            DispatchOutcome::Found(Endpoint::Upload(Upload::Chunk)) => {
                let Some(ota_offset) = ota_offset else {
                    return write_message(
                        connection,
                        Status::BAD_REQUEST.with_message("X-OTA-Offset header missing or invalid"),
                    )
                    .await;
                };
                let ota_final = parts.ota_final.as_deref() == Some("1");
                self.handle_ota_chunk(connection, content_length, ota_offset, ota_final)
                    .await
            }
            DispatchOutcome::Found(Endpoint::System(route)) => {
                self.dispatch(connection, route, path, body).await
            }
            DispatchOutcome::Found(Endpoint::Dashboard(Dashboard::Info)) => {
                self.serve_info(connection).await
            }
            DispatchOutcome::Found(Endpoint::Dashboard(Dashboard::Config)) => {
                self.serve_config(connection).await
            }
            DispatchOutcome::Found(Endpoint::Dashboard(Dashboard::Hardware)) => {
                self.serve_hardware(connection).await
            }
            DispatchOutcome::Found(Endpoint::Dashboard(Dashboard::ConfigUpdate)) => {
                self.update_config(connection, body).await
            }
            DispatchOutcome::MethodNotAllowed(entry) => {
                crate::system::write_method_not_allowed(connection, entry).await
            }
            DispatchOutcome::NotFound => {
                write_status_only(
                    connection,
                    Status::NOT_FOUND,
                    "text/plain",
                    &[],
                    b"not found",
                )
                .await
            }
        }
    }
}

/// Seed the credential store from the persisted config. Called once
/// before the worker tasks, so the first request sees the operator's
/// credentials.
pub async fn seed_api_credentials(config: ubos_config::Handle) {
    let api = config.current().await.api;
    ubos_auth::auth::set_credentials(&api.username, &api.password);
    ubos_auth::auth::warn_if_default_credentials();
}

/// Period of the events that tell the failed logins and the failed
/// headers.
const AUTH_COUNT_PERIOD: Duration = Duration::from_secs(60);

/// Update the credential store on each config publish, so a credential
/// change takes effect without a reboot. The future holds only the two
/// strings across the await, not the `Config` snapshot.
///
/// It also records the failed logins and headers each
/// `AUTH_COUNT_PERIOD`. Every product that serves a login runs this
/// task, and `ubos-auth` has no task of its own.
pub async fn run_sync_credentials(config: ubos_config::Handle) -> ! {
    let mut subscription = config.subscribe();
    let mut ticker = Ticker::every(AUTH_COUNT_PERIOD);
    loop {
        match select(subscription.changed(), ticker.next()).await {
            Either::First(snapshot) => {
                let credentials = snapshot.api;
                ubos_auth::auth::set_credentials(&credentials.username, &credentials.password);
            }
            Either::Second(()) => ubos_auth::auth::record_failure_counts(),
        }
    }
}

/// Task shell around [`run_sync_credentials`].
#[macro_export]
macro_rules! sync_credentials_task {
    () => {
        #[embassy_executor::task]
        async fn sync_credentials_task(config: ubos_config::Handle) -> ! {
            ubos_api::run_sync_credentials(config).await
        }
    };
}

/// A chunk-ack upload that makes no progress for this long is abandoned:
/// the watcher aborts it and starts mining, so a vanished client does
/// not strand the board stopped.
const OTA_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Reclaim abandoned chunk-ack upload sessions; see
/// `OTA_SESSION_IDLE_TIMEOUT`.
pub async fn run_ota_session_watchdog(manager: ManagerHandle) -> ! {
    let mut last_seen_chunks: u32 = 0;
    loop {
        Timer::after(OTA_SESSION_IDLE_TIMEOUT).await;

        let snapshot = crate::ota::ota_session().snapshot();

        if snapshot.phase != crate::ota::OtaPhase::Uploading || snapshot.chunks != last_seen_chunks
        {
            last_seen_chunks = snapshot.chunks;
            continue;
        }

        let Ok(mut guard) = crate::ota::target_mutex().try_lock() else {
            // A handler owns the session and cleans up on its own error path.
            continue;
        };

        // The authoritative check is under the lock.
        let snapshot = crate::ota::ota_session().snapshot();
        if snapshot.phase == crate::ota::OtaPhase::Uploading && snapshot.chunks == last_seen_chunks
        {
            if let Some(ota) = guard.as_deref_mut() {
                ota.abort();
            }
            crate::ota::ota_session().timeout();
            // Sent under the target mutex, so a fresh offset-0 chunk cannot
            // stop mining between this abort and the start and then be
            // started by it.
            manager.send(ManagerMessage::OtaEnd).await;
            drop(guard);
            warn!(
                "OTA: chunk session idle for {}s; aborting and starting mining",
                OTA_SESSION_IDLE_TIMEOUT.as_secs(),
            );
        }

        last_seen_chunks = snapshot.chunks;
    }
}

/// Task shell around [`run_ota_session_watchdog`].
#[macro_export]
macro_rules! ota_watchdog_task {
    () => {
        #[embassy_executor::task]
        async fn ota_watchdog_task(manager: ubos_manager::Handle) -> ! {
            ubos_api::run_ota_session_watchdog(manager).await
        }
    };
}
