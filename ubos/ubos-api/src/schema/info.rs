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

//! Response shape for `GET /api/info`.
//!
//! The dashboard polls this body every two seconds and reads it by the
//! keys `ubos-webui/web/lib/types.ts` names. The top level spells its
//! keys in snake case and the `ota` block in camel case, so only
//! [`ApiInfoOta`] renames its fields.

use heapless::{String, Vec};
use serde::Serialize;
use ubos_config::POOL_SLOTS;
use ubos_core::units::{FanPwm, FanRpm, Frequency, Hashrate, Power, Voltage};
use ubos_mining::stats::{ChainSnapshot, MAX_CHAINS};
use ubos_thermal::TempStats;

use crate::ota::{OtaPhase, OtaSessionSnapshot, OtaWritePhase, ResetDiag, ResetReason};
use crate::schema::state::{ApiChainFailure, ApiChainState, ApiMiningState, ApiStopReason};
use crate::schema::system_info::OtaInfo;

/// Full snapshot for `GET /api/info`.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
// Mirrors the body the dashboard reads, whose flags are JSON booleans;
// folding them into enums would change the keys it reads.
#[allow(clippy::struct_excessive_bools)]
pub struct ApiInfo {
    /// The control board's product name.
    pub name: &'static str,
    /// Sum of every chain's smoothed hashrate in hashes per second.
    pub hashrate: Hashrate,
    /// Firmware uptime in whole seconds since boot.
    pub uptime: u64,
    /// Fan speed, or zero where no fan reports. The body carries it as
    /// integer RPM.
    pub fan_rpm: FanRpm,
    /// Fan PWM duty cycle, or zero where no fan reports. The body carries
    /// it as integer percent.
    pub fan_pwm: FanPwm,
    /// Wall power: what the supply draws on its input. `null` before the
    /// first reading and on a supply that does not measure it. The body
    /// carries it as integer milliwatts under `wall_power_mw`.
    #[serde(rename = "wall_power_mw")]
    pub wall_power: Option<Power>,
    /// Rail power: what the supply delivers to the hashboard rail. `null`
    /// before the first reading and on a supply that does not measure it.
    /// The body carries it as integer milliwatts under `rail_power_mw`.
    #[serde(rename = "rail_power_mw")]
    pub rail_power: Option<Power>,
    /// The wall power the power tuner plans for: the configured target
    /// scaled to the chains that are present. `null` until the tuner plans
    /// its first step of a run, after the rail is cut, and under a tuning
    /// with no power target. The body carries it as integer milliwatts
    /// under `power_target_mw`.
    #[serde(rename = "power_target_mw")]
    pub power_target: Option<Power>,
    /// Output voltage the supply was set to. The body carries it as
    /// integer millivolts under `psu_voltage_set_mv`.
    #[serde(rename = "psu_voltage_set_mv")]
    pub psu_voltage_set: Voltage,
    /// Output voltage the supply measured. The body carries it as
    /// integer millivolts under `psu_voltage_measured_mv`.
    #[serde(rename = "psu_voltage_measured_mv")]
    pub psu_voltage_measured: Voltage,
    /// `true` when the supply reports a sensor fault.
    pub psu_fault: bool,
    /// Bitmask of live pool slots: bit N is set when pool N is alive.
    pub pools: u8,
    /// Seconds left in the network confirm window, or zero when no change
    /// is pending.
    pub net_confirm_seconds: u64,
    /// `true` while the miner is in its running state.
    pub running: bool,
    /// The miner's lifecycle state, or `null` before its first publish.
    pub mining_state: Option<ApiMiningState>,
    /// `true` while at least one stop reason is active.
    pub stopped: bool,
    /// The highest-priority active stop reason, or `null` when `stopped`
    /// is `false`.
    pub stop_reason: Option<ApiStopReason>,
    /// One entry per chain the board wired up, in chain order.
    #[cfg_attr(feature = "schema", schemars(with = "&[ApiInfoChain]"))]
    pub chains: Vec<ApiInfoChain, MAX_CHAINS>,
    /// IPv4 address as a dotted quad, or empty before DHCP assigns one.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = 16)))]
    pub ip: String<16>,
    /// MAC address as six colon-separated lowercase hex pairs, or empty
    /// before the board publishes one.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = 17)))]
    pub mac: String<17>,
    /// UTC wall-clock time as `HH:MM:SS UTC`, or empty before NTP
    /// synchronizes.
    #[cfg_attr(feature = "schema", schemars(with = "str", length(max = 24)))]
    pub time: String<24>,
    /// The version of the image, which a step after the build wrote: the
    /// release tag, with the time of the stamp and the commit for a
    /// checkout that the tag does not name alone.
    pub build: &'static str,
    /// The machine's product name as its maker names the model, or `null`
    /// on a board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::PRODUCT_NAME_BYTES)))]
    pub product_name: Option<String<{ ubos_machine::hardware::PRODUCT_NAME_BYTES }>>,
    /// The hashrate the machine's maker rates it at, in hashes per second,
    /// or `null` on a board that reads none.
    pub nominal_hashrate: Option<Hashrate>,
    /// OTA slot and session state. The key is left out on a board with no
    /// OTA target, and the dashboard renders its firmware card only when
    /// the key is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ota: Option<ApiInfoOta>,
}

// The index conversion below cannot saturate while both tables fit a
// byte.
const _: () = assert!(MAX_CHAINS <= u8::MAX as usize);
const _: () = assert!(POOL_SLOTS <= u8::MAX as usize);

/// A chain or pool slot index as the byte the wire carries.
fn index_u8(index: usize) -> u8 {
    u8::try_from(index).unwrap_or(u8::MAX)
}

/// One chain's entry in the `/api/info` `chains` array.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApiInfoChain {
    /// The chain's index on the board.
    pub chain: u8,
    /// The chain's most recently recorded presence.
    pub state: ApiChainState,
    /// Why the chain last failed, or `null` when it did not. A lost
    /// serial line leaves `state` as the miner last recorded it, so a
    /// `present` chain can carry `lineLost`.
    pub failure: Option<ApiChainFailure>,
    /// Chips the chain enumerated.
    pub chips: u16,
    /// The chain's clock. The body carries it as integer kHz under
    /// `frequency_khz`.
    #[serde(rename = "frequency_khz")]
    pub frequency: Frequency,
    /// The chain's smoothed hashrate in hashes per second.
    pub hashrate: Hashrate,
    /// The chain's hottest die in whole degrees Celsius, or `null` before
    /// a reading lands, while the chain is not present and while it
    /// reports no die.
    pub hottest_chip_c: Option<i32>,
    /// The mean of the chain's dies in whole degrees Celsius, or `null`
    /// when `hottest_chip_c` is `null`. It is the mean of the last
    /// complete pass over the dies, or of the dies read so far while the
    /// first pass runs, so it follows a change later than
    /// `hottest_chip_c` does.
    pub mean_chip_c: Option<i32>,
    /// The pool slot the chain mines for, or `null` when it mines for none.
    pub pool: Option<u8>,
}

impl ApiInfoChain {
    #[must_use]
    pub(crate) fn new(chain: usize, stats: &ChainSnapshot, dies: Option<TempStats>) -> Self {
        // The table of the readings lags a reset: see `ChainReadings`.
        let dies = dies.filter(|_| stats.presence.is_present());
        Self {
            chain: index_u8(chain),
            state: stats.presence.into(),
            failure: stats.failure.map(ApiChainFailure::from),
            chips: stats.chips(),
            frequency: stats.frequency,
            hashrate: stats.hashrate,
            hottest_chip_c: dies.map(|dies| dies.max.celsius_i32()),
            mean_chip_c: dies.map(|dies| dies.mean.celsius_i32()),
            pool: stats.active_pool.map(index_u8),
        }
    }
}

/// The `/api/info` `ota` block: the slot state, the live upload session
/// and the reset diagnostics in one flat object.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ApiInfoOta {
    /// Label of the running firmware slot.
    pub running_slot: &'static str,
    /// `true` when the inactive slot holds a previous image.
    pub has_previous_image: bool,
    /// Largest image in bytes the board accepts for an upload.
    pub max_image_bytes: u64,
    /// Phase of the current or most recent upload.
    pub phase: OtaPhase,
    /// Bytes written in the current or most recent upload.
    pub bytes_written: u32,
    /// Chunks written in the current or most recent upload.
    pub chunks: u32,
    /// Mapped error code of the last failed upload, or zero when none.
    pub last_error: u8,
    /// Cause of the most recent reset.
    pub reset_reason: ResetReason,
    /// `true` when an upload was active at the most recent reset.
    pub reset_ota_active: bool,
    /// Byte offset the upload had reached at the most recent reset.
    pub reset_ota_offset: u32,
    /// Where in a flash write the most recent reset landed.
    pub reset_write_phase: OtaWritePhase,
}

impl ApiInfoOta {
    /// A board that published no reset diagnostics reports an unknown
    /// reset with no upload active, which is what a fresh boot records.
    pub(crate) fn new(
        info: OtaInfo,
        session: OtaSessionSnapshot,
        reset: Option<ResetDiag>,
    ) -> Self {
        let reset = reset.unwrap_or(ResetDiag {
            reason: ResetReason::Unknown,
            ota_was_active: false,
            ota_offset: 0,
            write_phase: OtaWritePhase::None,
        });
        Self {
            running_slot: info.running_slot,
            has_previous_image: info.has_previous_image,
            max_image_bytes: info.max_image_bytes,
            phase: session.phase,
            bytes_written: session.bytes_written,
            chunks: session.chunks,
            last_error: session.last_error,
            reset_reason: reset.reason,
            reset_ota_active: reset.ota_was_active,
            reset_ota_offset: reset.ota_offset,
            reset_write_phase: reset.write_phase,
        }
    }
}
