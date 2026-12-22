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

//! The miner config of version 4, which holds the power target of
//! version 4.

use super::super::v3;
use super::{FrequencyVoltageTarget, PowerTarget};

/// Tuner selection and target parameters used at bring-up.
///
/// A variant names a kind of tuning and carries that kind's target.
/// Which tuner a machine runs for a kind is the firmware's answer, and
/// a machine need not answer every kind: the firmware
/// lists the tuners it offers in the mining bounds. Changing the
/// variant tears down the chip and restarts under the tuner the
/// firmware selects for it; changing only the target does not, because
/// the running tuner reads it at its next step.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Tuning {
    /// Hold one frequency and one rail voltage, reached by a ramp.
    Fixed(FrequencyVoltageTarget),
    /// Hold a power draw, leaving the frequency and the rail to the
    /// tuner.
    Power(PowerTarget),
}

impl From<v3::Tuning> for Tuning {
    fn from(tuning: v3::Tuning) -> Self {
        match tuning {
            v3::Tuning::Fixed(target) => Self::Fixed(target),
            v3::Tuning::Power(target) => Self::Power(target.into()),
        }
    }
}

impl From<Tuning> for v3::Tuning {
    fn from(tuning: Tuning) -> Self {
        match tuning {
            Tuning::Fixed(target) => Self::Fixed(target),
            Tuning::Power(target) => Self::Power(target.into()),
        }
    }
}

/// Miner-level configuration.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MinerConfig {
    /// Tuner variant and target selected for the next bring-up.
    pub tuning: Tuning,
    /// Whether the machine mines with the chains that are present when
    /// another chain failed. Off, one failed chain stops the machine.
    pub allow_failed_chains: bool,
}

impl From<v3::MinerConfig> for MinerConfig {
    fn from(miner: v3::MinerConfig) -> Self {
        let v3::MinerConfig {
            tuning,
            allow_failed_chains,
        } = miner;
        Self {
            tuning: tuning.into(),
            allow_failed_chains,
        }
    }
}

impl From<MinerConfig> for v3::MinerConfig {
    fn from(miner: MinerConfig) -> Self {
        let MinerConfig {
            tuning,
            allow_failed_chains,
        } = miner;
        Self {
            tuning: tuning.into(),
            allow_failed_chains,
        }
    }
}
