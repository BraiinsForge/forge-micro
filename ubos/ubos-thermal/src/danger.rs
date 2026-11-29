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
//! [`Danger`] sets the flag when a reading reaches the limit of its kind,
//! and clears it when the operator acknowledges it and at no other time:
//! a board that overheated does not start again on its own. The flag is
//! `true` while mining must stay halted.

use crate::{Reading, TempSource};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use portable_atomic::{AtomicI32, Ordering};
use ubos_config::TemperatureDescriptor;
use ubos_core::units::Temperature;
use ubos_logging::{error, info};

use crate::Source;
use crate::WATCH_CAPACITY;

/// The watch that the flag is published into.
pub(crate) type FlagWatch = Watch<CriticalSectionRawMutex, bool, WATCH_CAPACITY>;

#[cfg(test)]
#[path = "tests/danger.rs"]
mod tests;

/// The kind that a reading of `source` is judged as, or `None` for a
/// source that the flag does not judge.
const fn kind_of(source: TempSource) -> Option<Source> {
    match source {
        TempSource::Chip { .. } => Some(Source::Chip),
        TempSource::Hashboard { .. } => Some(Source::Hashboard),
        TempSource::Ambient | TempSource::Mcu | TempSource::ControlBoard | TempSource::Psu => None,
    }
}

/// The hottest reading of each kind that found the input channel full,
/// so a die at its limit sets the flag although its reading was dropped.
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
        let slot = match kind_of(reading.source) {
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
}

impl Danger {
    /// A clear flag that publishes into `watch` and judges against
    /// `limits`.
    #[must_use]
    pub(crate) const fn new(watch: &'static FlagWatch, limits: TemperatureDescriptor) -> Self {
        Self {
            is_set: false,
            watch,
            limits,
            exceeded: false,
        }
    }

    /// Publish the flag as it stands, so a consumer that starts later
    /// reads a value.
    pub(crate) fn publish(&self) {
        self.watch.sender().send(self.is_set);
    }

    /// Judge against `limits` from now on. A flag that is set stays set
    /// until the operator clears it.
    pub(crate) const fn set_limits(&mut self, limits: TemperatureDescriptor) {
        self.limits = limits;
    }

    /// Set or clear the flag and publish the edge.
    fn set(&mut self, set: bool) {
        self.is_set = set;
        self.watch.sender().send(set);
    }

    /// Set the flag if `reading` reaches the limit of its kind. A hot
    /// reading does not wait for a tick.
    pub(crate) fn on_reading(&mut self, reading: Reading) {
        if let Some(kind) = kind_of(reading.source) {
            self.on_value(kind, reading.value);
        }
    }

    /// Judge the hottest readings that `dropped` holds, as if they had
    /// arrived.
    pub(crate) fn on_dropped(&mut self, dropped: &Dropped) {
        for kind in [Source::Chip, Source::Hashboard] {
            if let Some(value) = dropped.take(kind) {
                self.on_value(kind, value);
            }
        }
    }

    /// Set the flag if `value` reaches the limit of `kind`. A kind with no
    /// limit never sets it.
    fn on_value(&mut self, kind: Source, value: Temperature) {
        if self.limits.temp(kind).is_some_and(|limit| value >= limit) {
            self.trip(value);
        }
    }

    /// Set the flag for `value`, which reached its limit, and log the
    /// edge. A flag that is already set stays quiet.
    fn trip(&mut self, value: Temperature) {
        self.exceeded = true;
        if self.is_set {
            return;
        }
        error!("thermal: dangerous temperature {} °C, mining halted", value);
        crate::events::dangerous_temperature(value);
        self.set(true);
    }

    /// End the tick, so the next one starts with no reading at its
    /// limit.
    pub(crate) const fn end_tick(&mut self) {
        self.exceeded = false;
    }

    /// Clear the flag on the operator's word. Nothing holds it against
    /// the operator but a reading at its limit in this tick, which keeps
    /// the flag and drops the acknowledge.
    pub(crate) fn acknowledge(&mut self) {
        if !self.is_set || self.exceeded {
            return;
        }
        info!("thermal: the operator cleared the dangerous temperature");
        self.set(false);
    }
}
