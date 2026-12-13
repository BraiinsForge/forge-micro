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

//! Who rolls the ntime of a header while its job is current.
//!
//! The cadence is the choice of the board. A board whose chip searches
//! the nonce alone passes [`NtimeRoll::Host`], and the generator
//! publishes one assignment for each roll period. A board whose chip
//! searches ntime on its own passes [`NtimeRoll::Chip`]. Each job is then
//! published once on arrival, the ntime offset of its slot stays zero,
//! and the ntime of a solution is the one the chip used.

/// Work-generator cadence in seconds when the host rolls ntime: publish
/// and advance ntime once per second. [`NtimeRoll::Host`] hands it to
/// `run_stratum_session`.
pub const NTIME_ROLL_PERIOD_SECS: u32 = 1;

/// Who advances the header's ntime while a job is current.
///
/// A chip that searches only the nonce needs the host to hand it a new
/// header every second, so the generator republishes with ntime moved on.
/// A chip that searches ntime on its own must not: a header that overlaps
/// the one it holds makes it re-find the same solutions once the write
/// restarts its scan, so the generator publishes each job exactly once
/// and the chip's driver reports the offset the chip chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NtimeRoll {
    /// The host republishes the current job each
    /// [`NTIME_ROLL_PERIOD_SECS`], with ntime moved on.
    Host,
    /// The chip rolls ntime, so the host publishes each job one time.
    Chip,
}

impl From<bool> for NtimeRoll {
    fn from(chip_rolls_ntime: bool) -> Self {
        if chip_rolls_ntime {
            Self::Chip
        } else {
            Self::Host
        }
    }
}

impl NtimeRoll {
    /// The republish period, or `None` to publish each job once.
    #[must_use]
    pub const fn period_secs(self) -> Option<u32> {
        match self {
            Self::Host => Some(NTIME_ROLL_PERIOD_SECS),
            Self::Chip => None,
        }
    }
}
