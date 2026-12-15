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

//! Response shape for `GET /api/system/pools`: an array with one
//! entry for each pool slot, in the order of the slots.
//!
//! The array always has `ubos_config::POOL_SLOTS` entries, whatever
//! `pool` of `GET /api/config` holds. A build with a fee
//! slot has an entry for it, and that entry counts the fee pool. A slot
//! reads zero until its first session. The counts belong to the slot,
//! so they stay when the pool in the slot changes or its session ends.

use serde::Serialize;
use stratum_client::PoolCounters;
use ubos_core::units::Shares;

/// The share counters of one pool slot since boot, which a change of
/// the pool in the slot keeps. The index of the entry is the slot, as
/// in the `pools` bitmap of `GET /api/info`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemPool {
    /// Submits that the pool accepted.
    pub shares_accepted: u64,
    /// Submits that the pool rejected.
    pub shares_rejected: u64,
    /// Work of the accepted submits, in shares of difficulty 1.
    pub work_accepted: Shares,
    /// Work of the rejected submits, in shares of difficulty 1.
    pub work_rejected: Shares,
}

impl From<PoolCounters> for SystemPool {
    fn from(counters: PoolCounters) -> Self {
        Self {
            shares_accepted: counters.shares_accepted,
            shares_rejected: counters.shares_rejected,
            work_accepted: counters.work_accepted,
            work_rejected: counters.work_rejected,
        }
    }
}
