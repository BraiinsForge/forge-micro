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

//! REST API handler for the firmware.
//!
//! Serves the [`PATH_PREFIX`] surface and the reference-miner-shaped read
//! endpoints under `/api/system/*`. The web-UI shell that shares the
//! listener lives in `ubos-webui`, and the transport, the router that
//! joins the two and the listener's own tuning live in `ubos-http`.
//!
//! `REST_API_SERVICE` advertises the surface via mDNS. Firmware includes
//! it in the service list passed to [`ubos_mdns::run_mdns`].
//!
//! The surface targets two audiences: operators driving the on-device SPA
//! and machine clients (e.g. Braiins Deck) speaking REST. The schema is
//! ours, not reference-device's; the shape mirrors reference-miner where
//! compatibility costs nothing.
//!
//! The servers of the firmware, the crate map of the HTTP surface, the
//! mDNS services and the owners of the limits are in `docs/REST_API.md`.
//! The [`system`] module holds the routes, the [`rest`] module holds
//! `/api/config`, and the [`schema`] module holds the response types.
//!
//! # Request lifecycle
//!
//! The router reads the request path first. A path that starts with `/api/`
//! reaches the REST handler. Every other path reaches the dashboard
//! handler. The two route tables do not overlap. Each handler then runs the
//! same four steps, and the rustdoc of the item in the second column holds
//! the rules of each step.
//!
//! | Step | Item | Answer on failure |
//! |------|------|-------------------|
//! | IP allow-list | `ubos_auth::gate::gate_identity` | `401`, `{"message":"Client not in allowed network range"}` |
//! | Authentication | `ubos_auth::gate::gate_identity` | `401` with `WWW-Authenticate: Basic realm="ubos"` |
//! | CSRF | `ubos_auth::gate::check_csrf` | `403`, `{"message":"CSRF token invalid or missing"}` |
//! | Routing | `system::route` in this crate, and the dashboard handler in `ubos-webui/src/dashboard.rs` | `404` for an unknown path, `405` for a wrong method |
//!
//! The two handlers differ in two steps:
//!
//! - **Authentication.** Every route under `/api/` requires authentication.
//!   The dashboard handler admits an anonymous request to the routes
//!   that the "Pages" table in `ubos-webui/src/dashboard.rs` marks with
//!   no authentication.
//! - **Routing.** The REST handler reads every path from one table,
//!   `system::ROUTES`. A query string takes no part in the match. Its `405`
//!   carries an `Allow` header that lists the methods of that path.
//!
//! Both handlers share the credential store, the session table and the CSRF
//! table, so a session started on the login form authenticates an API call
//! from the same page.
//!
//! # The routes
//!
//! The `/api/*` surface is described in `openapi.json`, in the directory
//! of this crate. That file is an `OpenAPI` 3.1 document. The host tests of
//! this crate generate it from the request and response types, and the
//! test `committed_document_is_current` fails when the file and the types
//! disagree. The generator is built only with the `schema` feature, so a
//! plain `cargo test` writes nothing. To regenerate the file, run this in
//! the `host` shell from `ubos/ubos-api`, then commit the file:
//!
//! ```sh
//! UBOS_OPENAPI_WRITE=1 cargo test --no-default-features --features schema
//! ```
//!
//! The OTA upload routes and their headers are in that document. The
//! flash layout is in `docs/OTA.md`.
//!
//! # Authentication
//!
//! A client authenticates in one of two ways. Both read one credential
//! store, which the firmware fills from the `config.api` section. A
//! `POST /api/config` that changes the credentials takes effect at once and
//! persists across a reboot. A board with an empty store accepts `root` /
//! `root`.
//!
//! - **HTTP Basic.** Send `Authorization: Basic <base64>` with each
//!   request. The firmware checks it on each request and applies no CSRF
//!   step. Use this for a machine client.
//! - **Session cookie.** `POST /login` with a form body sets a `session=`
//!   cookie with `HttpOnly; SameSite=Lax; Path=/`. A session lasts 24 h.
//!
//! CAUTION: Do not give a `GET` route a side effect. A `SameSite=Lax`
//! cookie travels on a cross-site top-level `GET` navigation, and a cookie
//! ignores the port.
//!
//! The rustdoc of [`ubos_auth`] holds the rules: the `auth` module for the
//! credential store and the compare, and the `session` module for the
//! session table.
//!
//! # CSRF
//!
//! A session client must send `X-CSRF-Token` with each `POST`, `PATCH` and
//! `DELETE`. The firmware issues the token in the `X-CSRF-Token` header of
//! `GET /`. A token is valid for one request, for 1 h, and only for the
//! session that received it. A Basic client needs no token, because the
//! `Authorization` header proves the identity on each request.
//!
//! The rustdoc of the `csrf` module in [`ubos_auth`] holds the rules of the
//! token table.
//!
//! # CORS
//!
//! The firmware sends no CORS headers on port 80 and answers no preflight.
//! The SPA and the API share one origin, so the browser applies no
//! cross-origin restriction and each API call costs one request.
//!
//! CAUTION: Do not return a CORS header on port 80. The earlier design on
//! port 8080 echoed the request origin with
//! `Access-Control-Allow-Credentials: true`. Every page in the browser then
//! had read access to the API.
//!
//! The session cookie was not what that echo reached, because
//! `dashboard.rs` sets it `SameSite=Lax`, which a cross-site fetch
//! never carries. It reached the `Basic`
//! credentials. The API answers a 401 with
//! `WWW-Authenticate: Basic realm="ubos"`, so the browser sends the
//! credentials it holds for that origin on its own. One origin needs no such
//! header.
//!
//! The metrics listener on port 8081 is the one cross-origin surface. It
//! answers with a wildcard `Access-Control-Allow-Origin` and takes no
//! credentials.
//!
//! The IP allow-list is the security boundary: only clients on the RFC 1918
//! LAN can reach the surface at all.
//!
//! # IP allow-list
//!
//! The firmware checks the peer address before the authentication. The
//! default list is the RFC 1918 private ranges and the link-local range
//! `169.254.0.0/16`. The firmware refuses a native IPv6 peer.
//! `DEFAULT_ALLOW_LIST` and `is_allowed` in `ubos-auth/src/allow_list.rs`
//! hold the list and the rule.
//!
//! # Out of scope
//!
//! No TLS on either listener. No `WiFi` or NVS. No log streaming.
//! Time-series ring buffer behind `/api/system/statistics` is wired but
//! not yet populated.
#![no_std]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

pub mod boot;
pub mod hw_info;
pub mod ota;
pub mod rest;
pub mod schema;
pub mod system;

pub use boot::{Boot, BootReason, Crash};
pub use hw_info::{
    HW_STRING_LEN, HashboardIds, HwString, publish_bootloader_version, publish_brand_name,
    publish_fan_controller_version, publish_hardware_id, publish_hashboard_id,
    publish_hashboard_ids, publish_nominal_hashrate, publish_product_name,
};
pub use ota::{
    ConfirmOutcome, OtaCause, OtaError, OtaTarget, OtaWritePhase, ResetReason, StagedConfig,
    publish_reset_diag, record_confirm, register_ota_target,
};
pub use rest::{
    ConfigRejection, PATH_PREFIX, REST_API_SERVICE, RestApiService, run_ota_session_watchdog,
    run_sync_credentials, seed_api_credentials,
};

#[cfg(all(test, feature = "schema"))]
#[path = "tests/openapi.rs"]
mod openapi_tests;

#[cfg(test)]
#[path = "tests/board.rs"]
mod board;

#[cfg(test)]
#[path = "tests/mock_ota.rs"]
mod mock_ota;

// `user_paused` and `user_cleared_thermal_halt` keep their names: the code
// of an event is the hash of its name, so a new name would leave the
// records of an older firmware without a text.
ubos_events::events! {
    user_paused()               info = "User stopped mining",
    user_requested_start()      info = "User requested mining start",
    user_restart()              warn = "User-requested restart",
    user_cleared_thermal_halt() warn = "User cleared the dangerous-temperature stop",
    config_update_rejected(cause: ConfigRejection) warn = "A config update was rejected: {}",
    ota_started()               info = "Update upload started",
    ota_failed(cause: OtaCause) error = "Update failed: {}",
    ota_timed_out()             warn = "Update upload stopped after it was idle",
    ota_installed()             info = "Update installed, the board reboots",
    ota_confirmed()             info = "The new image booted and is confirmed",
    ota_confirm_failed()        error = "The new image booted and cannot be confirmed",
    ota_reverted()              warn = "The new image was not confirmed and the bootloader reverted it",
}
