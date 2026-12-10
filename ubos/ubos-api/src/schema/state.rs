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

//! Enumerations the `/api/*` bodies report as strings.
//!
//! Each enum here is the wire form of a domain enum another crate owns,
//! converted by an exhaustive `From`, so the document lists its values
//! and the domain crates carry no serde dependency.

use serde::Serialize;
use ubos_manager::StopReason;
use ubos_mining::MiningState;
use ubos_mining::stats::{ChainFailure, ChainPresence};

/// A chain's presence as the `/api/info` `chains[].state` string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum ApiChainState {
    /// No enumeration attempt has completed yet.
    Unknown,
    /// The chain answered with the expected chip count.
    Present,
    /// The connector answered with zero chips.
    Absent,
    /// The chain failed enumeration or its safe-boot configuration.
    Faulted,
}

/// Why a chain failed, as the `/api/info` `chains[].failure` string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum ApiChainFailure {
    /// The chain answered a chip count other than the expected one.
    ChipCount,
    /// The chain refused its safe-boot configuration.
    ConfigRefused,
    /// The chain lost its serial line.
    LineLost,
}

impl From<ChainFailure> for ApiChainFailure {
    fn from(failure: ChainFailure) -> Self {
        match failure {
            ChainFailure::ChipCount { .. } => Self::ChipCount,
            ChainFailure::ConfigRefused => Self::ConfigRefused,
            ChainFailure::LineLost => Self::LineLost,
        }
    }
}

/// The miner's lifecycle state as the `mining_state` string of both
/// info bodies.
// The metrics label spells the same strings through
// `MiningState::as_api_str`, and a test holds the two equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum ApiMiningState {
    /// Chips are held in reset until a pool slot holds a job.
    WaitingForPool,
    /// Bring-up is in progress.
    Starting,
    /// Every present chain receives work.
    Running,
    /// Chips are held in reset, or no mining hardware is configured.
    Stopped,
    /// Chips are held in reset because the temperature that the cooling
    /// PID follows is missing.
    NoTemperature,
    /// Chips are held in reset because a chain failed and the config
    /// does not allow a failed chain.
    ChainFailed,
}

impl From<MiningState> for ApiMiningState {
    fn from(state: MiningState) -> Self {
        match state {
            MiningState::WaitingForPool => Self::WaitingForPool,
            MiningState::Starting => Self::Starting,
            MiningState::Running => Self::Running,
            MiningState::Stopped => Self::Stopped,
            MiningState::NoTemperature => Self::NoTemperature,
            MiningState::ChainFailed => Self::ChainFailed,
        }
    }
}

/// Why mining is stopped, as the `stop_reason` string of both info
/// bodies. The dashboard reads these strings as an enum, so a rename
/// is a schema change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum ApiStopReason {
    /// Chip temperature at or above the dangerous threshold.
    DangerousTemperature,
    /// An operator asked for the stop.
    UserRequest,
    /// A firmware update is erasing flash.
    OtaUpdate,
    /// Mining holds the rail off because the temperature that the
    /// cooling PID follows is missing.
    TemperatureUnreadable,
    /// Mining holds the rail off because a chain failed and the config
    /// does not allow a failed chain. A start ends it.
    ChainFailed,
}

impl ApiStopReason {
    /// The reason of a stop that mining holds by itself, with no reason
    /// in the mask of the manager.
    pub(crate) fn of_mining(state: MiningState) -> Option<Self> {
        match state {
            MiningState::NoTemperature => Some(Self::TemperatureUnreadable),
            MiningState::ChainFailed => Some(Self::ChainFailed),
            MiningState::WaitingForPool
            | MiningState::Starting
            | MiningState::Running
            | MiningState::Stopped => None,
        }
    }
}

impl From<StopReason> for ApiStopReason {
    fn from(reason: StopReason) -> Self {
        match reason {
            StopReason::UserRequest => Self::UserRequest,
            StopReason::OtaUpdate => Self::OtaUpdate,
        }
    }
}

impl From<ChainPresence> for ApiChainState {
    fn from(presence: ChainPresence) -> Self {
        match presence {
            ChainPresence::Unknown => Self::Unknown,
            ChainPresence::Present { .. } => Self::Present,
            ChainPresence::Absent => Self::Absent,
            ChainPresence::Faulted { .. } => Self::Faulted,
        }
    }
}
