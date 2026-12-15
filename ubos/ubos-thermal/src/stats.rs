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

//! The coolest, the mean and the hottest of one kind of reading, and the
//! accumulator that reduces a sensor's readings to them.

use core::num::NonZeroU16;
use ubos_core::units::Temperature;

#[cfg(test)]
#[path = "tests/stats.rs"]
mod tests;

/// The coolest, the mean and the hottest of one kind of reading in one
/// sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TempStats {
    /// The coolest reading of the kind in the sample.
    pub min: Temperature,
    /// The hottest reading of the kind in the sample.
    pub max: Temperature,
    /// The mean of the readings of the kind, in whole millidegrees.
    pub mean: Temperature,
}

/// The running coolest, hottest, sum and count of one kind of reading,
/// which [`stats`](Self::stats) reduces to [`TempStats`]. It starts from
/// its first reading, so a kind that took none has no accumulator and
/// the mean never divides by zero. The sum saturates, which no real
/// count of readings comes near.
#[derive(Clone, Copy)]
pub(crate) struct Accumulator {
    min: Temperature,
    max: Temperature,
    total_millicelsius: i32,
    count: NonZeroU16,
}

impl From<Temperature> for Accumulator {
    fn from(value: Temperature) -> Self {
        Self {
            min: value,
            max: value,
            total_millicelsius: value.millicelsius(),
            count: const { NonZeroU16::new(1).unwrap() },
        }
    }
}

/// A chain counts once, whatever its count of dies, because it keeps its
/// coolest, its mean and its hottest die alone.
impl From<TempStats> for Accumulator {
    fn from(chain: TempStats) -> Self {
        Self {
            min: chain.min,
            max: chain.max,
            total_millicelsius: chain.mean.millicelsius(),
            count: const { NonZeroU16::new(1).unwrap() },
        }
    }
}

impl Accumulator {
    /// These readings together with `readings`.
    pub(crate) fn include(self, readings: impl Into<Self>) -> Self {
        let readings = readings.into();
        Self {
            min: self.min.min(readings.min),
            max: self.max.max(readings.max),
            total_millicelsius: self
                .total_millicelsius
                .saturating_add(readings.total_millicelsius),
            count: self.count.saturating_add(readings.count.get()),
        }
    }

    /// The coolest, the mean and the hottest of the readings taken.
    pub(crate) fn stats(self) -> TempStats {
        let mean = self.total_millicelsius / i32::from(self.count.get());
        TempStats {
            min: self.min,
            max: self.max,
            mean: Temperature::from_millicelsius(mean),
        }
    }
}

/// The fold of one tick over the groups of one kind, which are the
/// chains or the hashboards. Each group inside its hold counts once. The
/// tick has a fold only when one of them is fresh, and that fold holds
/// the others too, because the fresh ones alone would drop a group that
/// misses one tick and move the value by the gap between two groups.
#[derive(Default)]
pub(crate) struct TickFold {
    groups: Option<Accumulator>,
    fresh: bool,
}

impl TickFold {
    /// Count `group`, which is inside its hold and is `fresh` when it
    /// gave a reading since the last tick.
    pub(crate) fn include(&mut self, group: TempStats, fresh: bool) {
        self.fresh |= fresh;
        self.groups = Some(match self.groups {
            Some(groups) => groups.include(group),
            None => group.into(),
        });
    }

    /// The coolest, the mean and the hottest of the groups, or `None` on
    /// a tick with no fresh group.
    pub(crate) fn stats(self) -> Option<TempStats> {
        self.groups.filter(|_| self.fresh).map(Accumulator::stats)
    }
}
