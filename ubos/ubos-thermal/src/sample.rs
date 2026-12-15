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
//! The sample that thermal publishes on a tick.

use crate::{Source, TempStats};

/// One sample from a board temperature sensor: the coolest, the mean and
/// the hottest of each kind of reading it took, and `None` for a kind it
/// took none of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TempSample {
    /// The dies of the chips.
    pub chip: Option<TempStats>,
    /// The sensors on the hashboard.
    pub hashboard: Option<TempStats>,
}

impl TempSample {
    /// The stats of `source`, when the sample read it.
    #[must_use]
    pub const fn temp_stats(self, source: Source) -> Option<TempStats> {
        match source {
            Source::Chip => self.chip,
            Source::Hashboard => self.hashboard,
        }
    }
}
