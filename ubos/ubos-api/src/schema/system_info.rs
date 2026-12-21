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

//! Response shape for `GET /api/system/info`.

use heapless::String;
use serde::Serialize;
use ubos_core::units::{FanPwm, FanRpm, Frequency, Hashrate, Shares, Voltage};

use crate::schema::state::{ApiMiningState, ApiStopReason};

/// OTA-related fields embedded in the system-info response.
///
/// Present on a board with a dual-slot layout, and absent on one
/// without.
#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OtaInfo {
    /// Label of the currently-running firmware slot, e.g. `"ACTIVE"`.
    pub running_slot: &'static str,
    /// `true` when a previous image is present in the inactive slot.
    pub has_previous_image: bool,
    /// Maximum firmware image size in bytes this board accepts for an OTA
    /// upload, so a client can cap its file picker at the real slot size.
    pub max_image_bytes: u64,
}

/// Full system-info snapshot for `GET /api/system/info`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemInfo<'response> {
    /// Schema-version discriminator, the `info.version` of this document.
    pub api_variant: &'static str,
    /// The control board's product name, as the board descriptor
    /// spells it.
    pub board_name: &'response str,
    /// The version of the image, which a step after the build wrote: the
    /// release tag, with the time of the stamp and the commit for a
    /// checkout that the tag does not name alone.
    pub build: &'response str,
    /// Network hostname: the configured hostname when one is saved,
    /// else `boardName`.
    pub hostname: &'response str,
    /// EWMA-smoothed mining rate in hashes per second.
    pub hashrate: Hashrate,
    /// Firmware uptime in whole seconds since boot.
    pub uptime_seconds: u64,
    /// The speed of each fan in the order of the tachometers of the
    /// board; empty before the first read of them and on a board with no
    /// fan. A speed of 0 is a fan that stands or a tachometer that gave
    /// no reading. The body carries integer RPM under `fanSpeedsRpm`.
    #[serde(rename = "fanSpeedsRpm")]
    #[cfg_attr(feature = "schema", schemars(length(max = ubos_cooling::MAX_FANS)))]
    pub fan_speeds: &'response [FanRpm],
    /// Fan PWM duty cycle; zero if no fan is present. The body carries it
    /// as integer percent under `fanPwmPercent`.
    #[serde(rename = "fanPwmPercent")]
    pub fan_pwm: FanPwm,
    /// Bitmask of connected pool slots; bit N is set when pool N is
    /// alive.
    pub pools_bitmap: u8,
    /// IPv4 address as a dotted-quad string, or empty if DHCP has not
    /// yet assigned an address.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = 16)))]
    pub ip: String<16>,
    /// UTC wall-clock time as an `HH:MM:SS UTC` string, or empty if NTP
    /// has not yet synchronized.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = 24)))]
    pub time: String<24>,
    /// Number of BM1362 chips on the hashboard.
    pub asic_count: u8,
    /// ASIC chip model name.
    pub asic_model: &'static str,
    /// Default mining frequency programmed at boot. The body carries it
    /// as integer kHz under `defaultFrequencyKhz`.
    #[serde(rename = "defaultFrequencyKhz")]
    pub default_frequency: Frequency,
    /// Default ASIC core voltage programmed at boot. The body carries it
    /// as integer millivolts under `defaultVoltageMv`.
    #[serde(rename = "defaultVoltageMv")]
    pub default_voltage: Voltage,
    /// Accepted shares since boot, sourced from the stratum-client
    /// session counter.
    pub shares_accepted: u64,
    /// Rejected shares since boot, sourced from the stratum-client
    /// session counter.
    pub shares_rejected: u64,
    /// Total chip shares since boot, in units of 2^32 expected
    /// hashes: a solution at chip difficulty `d` counts `d`.
    pub shares_total: Shares,
    /// Best difficulty nonce found since boot; zero until the
    /// scoreboard ring buffer is wired.
    pub best_nonce_diff: u64,
    /// Best difficulty nonce found in the current stratum session;
    /// zero until the scoreboard ring buffer is wired.
    pub best_session_nonce_diff: u64,
    /// OTA slot information, or `null` on a board without a dual-slot
    /// layout.
    pub ota: Option<OtaInfo>,
    /// The miner's lifecycle state, or `null` before its first publish.
    pub mining_state: Option<ApiMiningState>,
    /// `true` when mining is stopped because at least one stop reason is
    /// active; `false` when mining is running normally.
    pub stopped: bool,
    /// The highest-priority active stop reason, or `null` when `stopped`
    /// is `false`.
    pub stop_reason: Option<ApiStopReason>,
    /// Count of chains whose most recently recorded presence is
    /// present.
    pub chains_present: u8,
}
