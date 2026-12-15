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

//! The temperatures that thermal publishes.
//!
//! [`Temperatures`] holds one [`TempFilter`] for each kind of source and
//! publishes their values into a [`Watches`]. A consumer subscribes to the
//! watch of the value it needs and decides what a `None` means.

use crate::{Reading, TempSource};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use embassy_time::Instant;
use ubos_config::{ControlTarget, Source};
use ubos_core::units::Temperature;

use ubos_core::index::MAX_CHAINS;

use crate::filter::{SAMPLES, TempFilter};
use crate::low_pass::LowPass;
use crate::metrics::publish_source;
use crate::peak::Peak;
use crate::stats::TickFold;
use crate::{TempSample, TempStats};

#[cfg(test)]
#[path = "tests/temps.rs"]
mod tests;

/// Subscriber capacity of each thermal watch. Four receivers cover
/// cooling, the API, the display and mining without enlarging a watch
/// further for today's consumers.
pub(crate) const WATCH_CAPACITY: usize = 4;

/// The watch that the dangerous temperature flag is published into.
pub(crate) type FlagWatch = Watch<CriticalSectionRawMutex, bool, WATCH_CAPACITY>;

/// A published temperature. `None` means that no reading of the source
/// is inside the hold of its filter.
pub(crate) type TempWatch = Watch<CriticalSectionRawMutex, Option<Temperature>, WATCH_CAPACITY>;

/// The temperature that the fan control follows, with the kind that
/// selected it. The kind travels with the value because the target can
/// change between the tick that selects and the reader that steers, and
/// the reader then sees that the value answers another target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlTemperature {
    /// The kind of reading that the value follows the hottest of.
    pub source: Source,
    /// The value, or `None` when that kind has no reading inside the
    /// hold of its filter.
    pub temp: Option<Temperature>,
}

/// The published temperature that the fan control follows.
pub(crate) type ControlWatch = Watch<CriticalSectionRawMutex, ControlTemperature, WATCH_CAPACITY>;

/// The published chip and hashboard temperatures. They travel together
/// so that a reader sees both kinds of one tick. `None` means that neither
/// kind has a reading inside the hold of its filter.
pub(crate) type FilteredWatch = Watch<CriticalSectionRawMutex, Option<TempSample>, WATCH_CAPACITY>;

/// One watch for each published value.
pub(crate) struct Watches {
    /// The chip and the hashboard temperatures.
    pub(crate) filtered: FilteredWatch,
    /// The temperature that the fan control follows.
    pub(crate) control: ControlWatch,
    /// The air around the board.
    pub(crate) ambient: TempWatch,
    /// The dangerous temperature flag.
    pub(crate) danger: FlagWatch,
    /// The missing control temperature flag.
    pub(crate) missing_control: FlagWatch,
}

impl Watches {
    pub(crate) const fn new() -> Self {
        Self {
            filtered: Watch::new(),
            control: Watch::new(),
            ambient: Watch::new(),
            danger: Watch::new(),
            missing_control: Watch::new(),
        }
    }
}

/// The low-pass of the temperature that the fan control follows, with
/// the kind that it follows. It has a value while the filter of that
/// kind holds a fold, so the hold of the kind is its one clock.
struct ControlFilter {
    low_pass: LowPass,
    followed: Option<Source>,
}

impl ControlFilter {
    const fn new() -> Self {
        Self {
            low_pass: LowPass::control(),
            followed: None,
        }
    }

    /// Take the hottest reading of `held`, the fold that the filter of
    /// `source` holds, and give the value. A fold counts on each tick of
    /// its hold, as the reading that still stands. Another kind starts
    /// the low-pass anew, because its value is the temperature of the
    /// kind before, and so does an empty hold.
    fn follow(&mut self, source: Source, held: Option<TempStats>) -> Option<Temperature> {
        if self.followed != Some(source) {
            *self = Self {
                low_pass: LowPass::control(),
                followed: Some(source),
            };
        }
        match held {
            Some(fold) => self.low_pass.update(fold.max),
            None => self.low_pass = LowPass::control(),
        }
        self.low_pass.value()
    }

    fn end_sample(&mut self) {
        self.low_pass.end_sample();
    }
}

/// The filters of every published temperature, by the table of the crate
/// doc. A reading of the control board or of the power supply has no
/// consumer but its metric, so it has no filter.
pub(crate) struct Temperatures {
    hashboard: TempFilter,
    chip: TempFilter,
    ambient: LowPass,
    control: ControlFilter,
    /// The sensors of each hashboard, which the sampling task reads in
    /// turn as a chain reads its chips.
    hashboards: [Peak; MAX_CHAINS],
    /// The samples in a row that found no answer of a sensor of each
    /// hashboard, so a hashboard whose sensors fall silent leaves the
    /// fold after [`SAMPLES`] of them.
    quiet_samples: [u8; MAX_CHAINS],
    /// When a sensor of each hashboard last answered, so an outage
    /// restarts the peak as it does for a chain, see
    /// [`RESTART_PAUSE`](crate::chain::RESTART_PAUSE).
    last_answer: [Option<Instant>; MAX_CHAINS],
}

impl Temperatures {
    pub(crate) const fn new() -> Self {
        Self {
            hashboard: TempFilter::new(),
            chip: TempFilter::new(),
            ambient: LowPass::ambient(),
            control: ControlFilter::new(),
            hashboards: [const { Peak::new() }; MAX_CHAINS],
            quiet_samples: [0; MAX_CHAINS],
            last_answer: [None; MAX_CHAINS],
        }
    }

    /// End this sample in every filter, after its values were published.
    pub(crate) fn end_sample(&mut self) {
        self.hashboard.end_sample();
        self.chip.end_sample();
        self.ambient.end_sample();
        self.control.end_sample();
    }

    /// Fold `reading` into the peak of its hashboard or the filter of
    /// its kind. The die of a chip goes to the peak of its chain instead,
    /// see [`update_dies`](Self::update_dies).
    pub(crate) fn update(&mut self, reading: Reading) {
        match reading.source {
            TempSource::Hashboard { chain, address } => {
                let slot = chain.slot();
                let (Some(sensors), Some(quiet_samples), Some(last_answer)) = (
                    self.hashboards.get_mut(slot),
                    self.quiet_samples.get_mut(slot),
                    self.last_answer.get_mut(slot),
                ) else {
                    return;
                };
                let now = Instant::now();
                let paused = last_answer.is_some_and(|last| {
                    now.saturating_duration_since(last) >= crate::chain::RESTART_PAUSE
                });
                if paused {
                    *sensors = Peak::new();
                }
                sensors.record(address, reading.value);
                *quiet_samples = 0;
                *last_answer = Some(now);
            }
            TempSource::Ambient => self.ambient.update(reading.value),
            TempSource::Chip { .. }
            | TempSource::Mcu
            | TempSource::ControlBoard
            | TempSource::Psu => {}
        }
    }

    /// Give the summary of the dies of the chains of a sample to the chip
    /// filter. A chain reads each chip once in a pass, so its dies reach
    /// the filter as the summary of every sample.
    pub(crate) fn update_dies(&mut self, dies: TempStats) {
        self.chip.hold(dies);
    }

    /// Empty the chip filter, so no die from before a rail cut stays in
    /// it. The low-pass of a control temperature that follows the chips
    /// starts anew on that empty hold.
    pub(crate) fn forget_dies(&mut self) {
        self.chip = TempFilter::new();
    }

    /// Give the summary of the hashboards whose sensors answered inside
    /// the last [`SAMPLES`] samples to the hashboard filter, on a tick in
    /// which a sensor answered. Each hashboard counts once, and one that
    /// misses a tick stays beside the others, as a chain does in
    /// [`ChainTemperature::sample`](crate::chain::ChainTemperature::sample).
    pub(crate) fn sample_hashboards(&mut self) {
        let mut hashboards = TickFold::default();
        for (sensors, quiet_samples) in self.hashboards.iter().zip(&mut self.quiet_samples) {
            let quiet = usize::from(*quiet_samples);
            *quiet_samples = quiet_samples.saturating_add(1);
            let Some(stats) = sensors.stats().filter(|_| quiet < SAMPLES) else {
                continue;
            };
            hashboards.include(stats, quiet == 0);
        }
        if let Some(hashboards) = hashboards.stats() {
            self.hashboard.hold(hashboards);
        }
    }

    /// The chip and hashboard values, or `None` when neither has
    /// a reading inside its hold.
    fn filtered(&self) -> Option<TempSample> {
        let chip = self.chip.value();
        let hashboard = self.hashboard.value();
        (chip.is_some() || hashboard.is_some()).then_some(TempSample { chip, hashboard })
    }

    /// Publish the chip and hashboard values and the ambient value into
    /// `watches`, and push the range of each kind that has a value.
    pub(crate) fn publish(&self, watches: &Watches) {
        let filtered = self.filtered();
        for source in [Source::Chip, Source::Hashboard] {
            if let Some(stats) = filtered.and_then(|filtered| filtered.temp_stats(source)) {
                publish_source(source, stats);
            }
        }
        watches.filtered.sender().send(filtered);
        watches.ambient.sender().send(self.ambient.value());
    }

    /// Publish the temperature that the fan control follows into
    /// `watches`, and return it: the low-pass of the hottest reading of
    /// the kind of `target`, or `None` when that kind has no reading
    /// inside its hold.
    pub(crate) fn publish_control(
        &mut self,
        target: ControlTarget,
        watches: &Watches,
    ) -> ControlTemperature {
        let source = target.source;
        let held = match source {
            Source::Chip => self.chip.value(),
            Source::Hashboard => self.hashboard.value(),
        };
        let control = ControlTemperature {
            source,
            temp: self.control.follow(source, held),
        };
        watches.control.sender().send(control);
        control
    }
}
