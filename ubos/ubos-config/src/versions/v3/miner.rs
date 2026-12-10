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

//! The miner config of version 3.

use super::{super::v2, Tuning};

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

impl From<v2::MinerConfig> for MinerConfig {
    /// A record that converts up has the switch off, so a machine that
    /// mined with a failed chain stops after the update.
    fn from(miner: v2::MinerConfig) -> Self {
        let v2::MinerConfig { tuning } = miner;
        Self {
            tuning,
            allow_failed_chains: false,
        }
    }
}

impl From<MinerConfig> for v2::MinerConfig {
    fn from(miner: MinerConfig) -> Self {
        let MinerConfig {
            tuning,
            allow_failed_chains: _,
        } = miner;
        Self { tuning }
    }
}
