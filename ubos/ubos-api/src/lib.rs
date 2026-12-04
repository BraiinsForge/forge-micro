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
    publish_fan_controller_version, publish_hashboard_id, publish_hashboard_ids,
    publish_nominal_hashrate, publish_product_name,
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
