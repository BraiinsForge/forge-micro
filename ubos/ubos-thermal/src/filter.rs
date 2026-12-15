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

//! The hold of one kind of temperature source.
//!
//! A [`TempFilter`] keeps the fold of the newest tick that had a reading
//! for [`SAMPLES`] ticks and merges no ticks, so the value is what the
//! sensors last read. It keeps one summary, so the memory of a filter
//! does not grow with the number of sensors or chips behind the source.

use crate::TempStats;

#[cfg(test)]
#[path = "tests/filter.rs"]
mod tests;

/// The number of ticks that a fold stands for: the tick that took it and
/// the two after it. The sampling task runs on a timer of its own, so a
/// sensor that misses two reads in a row keeps its value only while its
/// next reading lands before the tick it is due before.
pub(crate) const SAMPLES: usize = 3;

/// The hold over the folds of one kind of source. The thermal loop ends
/// a sample on each of its ticks, so a kind that is silent for
/// [`SAMPLES`] ticks yields `None`.
pub(crate) struct TempFilter {
    held: Option<TempStats>,
    /// The samples that ended since the fold was taken.
    age: usize,
}

impl TempFilter {
    pub(crate) const fn new() -> Self {
        Self { held: None, age: 0 }
    }

    /// Take the fold of this tick in place of the one that is held.
    pub(crate) fn hold(&mut self, stats: TempStats) {
        self.held = Some(stats);
        self.age = 0;
    }

    /// The newest fold, or `None` if none was taken inside the last
    /// [`SAMPLES`] ticks.
    pub(crate) fn value(&self) -> Option<TempStats> {
        self.held
    }

    /// End this sample and start the next one.
    pub(crate) fn end_sample(&mut self) {
        self.age += 1;
        if self.age >= SAMPLES {
            self.held = None;
        }
    }
}
