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

//! The dangerous temperature flag.
//!
//! [`Danger`] sets the flag on the last of [`DANGER_READINGS`] readings
//! that reach the limit of their kind inside [`DANGER_WINDOW`], so fewer
//! stop nothing, be they wrong values or the readings of a source that
//! then falls silent. The count is for the board and not for one sensor:
//! the readings of many hot places complete it together, and so do as
//! many wrong values of different sensors. It clears the flag when the
//! operator acknowledges it and at no other time: a board that overheated
//! does not start again on its own. The flag is `true` while mining must
//! stay stopped.

use crate::Reading;
use embassy_time::{Duration, Instant};
use heapless::HistoryBuf;
use portable_atomic::{AtomicI32, Ordering};
use ubos_config::TemperatureDescriptor;
use ubos_core::units::Temperature;

use crate::Source;
use crate::temps::FlagWatch;

#[cfg(test)]
#[path = "tests/danger.rs"]
mod tests;

/// The hottest reading of each kind that found the input channel full,
/// so a die at its limit counts towards the flag although its reading was
/// dropped.
/// Producers record into it from any task and the loop takes it on a tick.
pub(crate) struct Dropped {
    chip: AtomicI32,
    hashboard: AtomicI32,
}

/// Stands for no reading, below any temperature a sensor reports.
const NONE: i32 = i32::MIN;

impl Dropped {
    pub(crate) const fn new() -> Self {
        Self {
            chip: AtomicI32::new(NONE),
            hashboard: AtomicI32::new(NONE),
        }
    }

    /// Keep `reading` if it is the hottest of its kind so far.
    pub(crate) fn record(&self, reading: Reading) {
        let slot = match reading.source.kind() {
            Some(Source::Chip) => &self.chip,
            Some(Source::Hashboard) => &self.hashboard,
            None => return,
        };
        slot.fetch_max(reading.value.millicelsius(), Ordering::Relaxed);
    }

    /// The hottest reading of `kind` since the last take, if any.
    fn take(&self, kind: Source) -> Option<Temperature> {
        let slot = match kind {
            Source::Chip => &self.chip,
            Source::Hashboard => &self.hashboard,
        };
        match slot.swap(NONE, Ordering::Relaxed) {
            NONE => None,
            millicelsius => Some(Temperature::from_millicelsius(millicelsius)),
        }
    }
}

/// How many readings at their limit inside [`DANGER_WINDOW`] set the
/// flag.
pub(crate) const DANGER_READINGS: usize = 3;

/// How long a reading at its limit counts towards the flag. A chip of the
/// longest chain gives its die again inside a few seconds, so one hot
/// chip alone reaches the count.
const DANGER_WINDOW: Duration = Duration::from_secs(60);

/// The state of the dangerous temperature flag.
pub(crate) struct Danger {
    /// Whether the flag is set. The watch takes it on each edge only, so
    /// a subscriber wakes once for each.
    is_set: bool,
    watch: &'static FlagWatch,
    /// The limit of each kind, from `ThermalConfig::dangerous`.
    limits: TemperatureDescriptor,
    /// Whether a reading reached its limit since the last tick, which
    /// drops an acknowledge of that tick.
    exceeded: bool,
    /// The times of the last readings at their limit.
    recent: HistoryBuf<Instant, DANGER_READINGS>,
}

impl Danger {
    /// A clear flag that publishes into `watch`. No kind has a limit
    /// until [`Self::set_limits`] gives it one.
    #[must_use]
    pub(crate) const fn new(watch: &'static FlagWatch) -> Self {
        Self {
            is_set: false,
            watch,
            limits: TemperatureDescriptor {
                chip: None,
                hashboard: None,
            },
            exceeded: false,
            recent: HistoryBuf::new(),
        }
    }

    /// Publish the flag as it stands, so a consumer that starts later
    /// reads a value.
    pub(crate) fn publish(&self) {
        self.watch.sender().send(self.is_set);
    }

    /// Judge against `limits` from now on. A flag that is set stays set
    /// until the operator clears it. A limit that rose or went off starts
    /// the count again, because the readings kept reached the lower one.
    pub(crate) fn set_limits(&mut self, limits: TemperatureDescriptor) {
        let eased = [Source::Chip, Source::Hashboard].into_iter().any(|kind| {
            self.limits
                .temp(kind)
                .is_some_and(|old| limits.temp(kind).is_none_or(|new| new > old))
        });
        if eased {
            self.recent.clear();
        }
        self.limits = limits;
    }

    /// Set or clear the flag and publish the edge.
    fn set(&mut self, set: bool) {
        self.is_set = set;
        self.watch.sender().send(set);
    }

    /// Count `reading` if it reaches the limit of its kind. A hot
    /// reading does not wait for a tick.
    pub(crate) fn on_reading(&mut self, reading: Reading) {
        if let Some(kind) = reading.source.kind() {
            self.on_value(kind, reading.value);
        }
    }

    /// Judge the hottest reading of each kind that `dropped` holds, as if
    /// it had arrived. A kind counts once for a tick however many of its
    /// readings were dropped, because only the hottest is kept.
    pub(crate) fn on_dropped(&mut self, dropped: &Dropped) {
        for kind in [Source::Chip, Source::Hashboard] {
            if let Some(value) = dropped.take(kind) {
                self.on_value(kind, value);
            }
        }
    }

    /// Count `value` if it reaches the limit of `kind`. The reading that
    /// completes the count sets the flag and records the edge, and a flag
    /// that is already set stays quiet.
    fn on_value(&mut self, kind: Source, value: Temperature) {
        if self.limits.temp(kind).is_none_or(|limit| value < limit) {
            return;
        }
        self.exceeded = true;
        if self.is_set {
            return;
        }
        if !self.count() {
            return;
        }
        crate::events::dangerous_temperature(value);
        self.set(true);
    }

    /// Keep the present time as that of a reading at its limit, and
    /// answer whether the times kept are [`DANGER_READINGS`] inside
    /// [`DANGER_WINDOW`]. The time is that at which the loop took the
    /// reading, so readings that waited in the input together fall
    /// inside one window.
    fn count(&mut self) -> bool {
        let now = Instant::now();
        self.recent.write(now);
        // The times are in order, so the oldest one decides for all.
        self.recent.is_full()
            && self
                .recent
                .oldest()
                .is_some_and(|&oldest| now.saturating_duration_since(oldest) <= DANGER_WINDOW)
    }

    /// End the tick, so the next one starts with no reading at its
    /// limit.
    pub(crate) const fn end_tick(&mut self) {
        self.exceeded = false;
    }

    /// Clear the flag on the operator's word, and start the count again,
    /// so a board that is still hot runs until the count is complete once
    /// more. Nothing holds the flag against the operator but a reading at
    /// its limit in this tick, which keeps the flag and drops the
    /// acknowledge.
    pub(crate) fn acknowledge(&mut self) {
        if !self.is_set || self.exceeded {
            return;
        }
        crate::events::dangerous_temperature_cleared();
        self.recent.clear();
        self.set(false);
    }
}
