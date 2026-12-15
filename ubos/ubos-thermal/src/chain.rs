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

//! The chips of the chains as the thermometer of the board. The thermal
//! loop folds the die of each chip into the [`Peak`] of its chain, as the
//! reading of the chip arrives. On each tick the thermal loop takes the
//! coolest, the mean and the hottest die across the chains for the chip
//! filter, and every so often logs each chain's summary, so no task
//! exists for that alone.
//!
//! # The window
//!
//! The window of a chain is the hold of the chip filter, [`SAMPLES`]
//! ticks. A tick that follows a die of any chain gives the filter the
//! peak of every chain inside its window, so a chain that misses a tick
//! stays in the chip temperature beside the chains that answer. The
//! filter holds the newest fold of the chains, so the peak of the last
//! chain leaves the chip temperature [`SAMPLES`] ticks after its last
//! die. That fold holds each chain that was inside its window, so the
//! peak of a chain that stopped up to two ticks before the last one
//! stays in the chip temperature for as long. [`ChainReadings`] and the
//! two series of a chain keep its peak and its mean for its window alone.
//!
//! Freshness is the chain's, not the chip's. A chip's turn comes round
//! once per pass, and each die of a chain renews the peak of the whole
//! chain. One chip falling silent among answering neighbours fades from
//! the peak of its chain within a few passes.
//!
//! # The first pass
//!
//! A chain reads each chip once in its bring-up, and its next die comes
//! only when the miner starts the work, after the slowest chain is up.
//! A chain is in its first pass until one of its chips answers a second
//! time, and a first pass gives its peak on every tick for
//! [`FIRST_PASS_ALLOWANCE`] after its last die. A first pass starts with
//! the first die of a chain, with the first die after a rail cut, and
//! with a die that follows a gap of [`RESTART_PAUSE`].
//!
//! # A chain that stops
//!
//! Each chain is judged alone. A chain that stops leaves the sample, and
//! the chains that report stay in it, so nothing reads the dies of that
//! chain and nothing stops the board for them. The log has one warning
//! for each chain that leaves. When every chain stops,
//! the chip filter empties and the missing control temperature flag
//! follows. A board with nothing powered has no dies, which is no fault:
//! "Chain presence" in `ubos_mining::chain::presence`.

use crate::chain_readings::ChainReadings;
use crate::filter::SAMPLES;
use crate::metrics::publish_chain;
use crate::peak::Peak;
use crate::stats::{TempStats, TickFold};
use embassy_time::{Duration, Instant};
use ubos_core::index::{ChipAddress, HashboardIndex, MAX_CHAINS};
use ubos_core::units::Temperature;
use ubos_logging::{debug, warn};

#[cfg(test)]
#[path = "tests/chain.rs"]
mod tests;

/// The longest measured time from the bring-up reading of a chain to
/// the first die of the work, in which nothing reads the chain.
pub(crate) const SWEEP_TO_WORK: Duration = Duration::from_secs(36);

/// How long a first pass gives its peak after its last die, which
/// outlasts [`SWEEP_TO_WORK`].
const FIRST_PASS_ALLOWANCE: Duration = Duration::from_secs(60);

const _: () = assert!(SWEEP_TO_WORK.as_ticks() < FIRST_PASS_ALLOWANCE.as_ticks());

/// A pause in the dies of a chain after which its next die starts the
/// peak anew, so a chain that was silent for a whole outage does not
/// keep the peak from before. A sensor read at the slowest sample
/// interval never restarts the peak.
pub(crate) const RESTART_PAUSE: Duration = FIRST_PASS_ALLOWANCE;

const REPORT_INTERVAL: Duration = Duration::from_secs(10);

/// What one chain gives to a sample.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// It gave a die, so the tick has a fold for the chip filter.
    Fresh,
    /// Its peak counts in the fold of a tick that has a fresh chain, and
    /// alone it gives the filter nothing.
    Held,
    /// It is outside the window.
    Outside,
}

/// The thermal loop's view of a board whose chips are its thermometer.
/// The coolest, the mean and the hottest die of each chain inside the
/// window are written into [`ChainReadings`].
pub(crate) struct ChainTemperature {
    dies: [Peak; MAX_CHAINS],
    /// When a chip of each chain last answered, and `None` before the
    /// first die of a chain and after a rail cut.
    last_answer: [Option<Instant>; MAX_CHAINS],
    /// The samples in a row that found no new die of each chain.
    quiet_samples: [u8; MAX_CHAINS],
    readings: ChainReadings,
    /// When the next summary of the chains is due.
    report_due: Instant,
}

impl ChainTemperature {
    pub(crate) fn new() -> Self {
        Self {
            dies: [const { Peak::new() }; MAX_CHAINS],
            last_answer: [None; MAX_CHAINS],
            quiet_samples: [0; MAX_CHAINS],
            readings: ChainReadings::board(),
            report_due: Instant::now() + REPORT_INTERVAL,
        }
    }

    /// Fold `die`, which `chip` of `chain` read, into the dies of
    /// `chain`. A chain past the slots of a machine has no place for it.
    pub(crate) fn record(&mut self, chain: HashboardIndex, chip: ChipAddress, die: Temperature) {
        let slot = chain.slot();
        let (Some(dies), Some(last_answer), Some(quiet_samples)) = (
            self.dies.get_mut(slot),
            self.last_answer.get_mut(slot),
            self.quiet_samples.get_mut(slot),
        ) else {
            return;
        };
        let now = Instant::now();
        let paused =
            last_answer.is_some_and(|last| now.saturating_duration_since(last) >= RESTART_PAUSE);
        if paused {
            *dies = Peak::new();
        }
        // A slot indexes a chip of a one-byte address, so it fits.
        #[allow(clippy::cast_possible_truncation)]
        dies.record(chip.slot() as u8, die);
        *last_answer = Some(now);
        *quiet_samples = 0;
    }

    /// Drop everything that is known of every chain. A rail cut ends the
    /// dies of all of them, and the next bring-up may not start each one.
    pub(crate) fn forget_all(&mut self) {
        for chain in HashboardIndex::range(MAX_CHAINS) {
            let slot = chain.slot();
            self.dies[slot] = Peak::new();
            self.last_answer[slot] = None;
            self.readings.set(chain, None);
        }
    }

    /// Count one sample for `chain` and judge it by the window and by
    /// the allowance of a first pass.
    fn standing(&mut self, chain: HashboardIndex, now: Instant) -> Standing {
        let slot = chain.slot();
        let Some(last) = self.last_answer[slot] else {
            return Standing::Outside;
        };
        let quiet = self.quiet_samples[slot];
        self.quiet_samples[slot] = quiet.saturating_add(1);
        let allowed = self.dies[slot].in_first_pass()
            && now.saturating_duration_since(last) < FIRST_PASS_ALLOWANCE;
        if quiet == 0 || allowed {
            Standing::Fresh
        } else if usize::from(quiet) < SAMPLES {
            Standing::Held
        } else {
            Standing::Outside
        }
    }

    /// Whether the summary of the chains is due, every
    /// [`REPORT_INTERVAL`].
    fn report_is_due(&mut self, now: Instant) -> bool {
        if now < self.report_due {
            return false;
        }
        // The next deadline is a full interval from now, so a stalled
        // loop cannot make this fire repeatedly to catch up.
        self.report_due = now + REPORT_INTERVAL;
        true
    }

    /// The coolest, the mean and the hottest die of the chains inside
    /// their window, and `None` on a tick in which no chain gave a die
    /// since the last sample or is in the allowance of a first pass.
    pub(crate) fn sample(&mut self) -> Option<TempStats> {
        let now = Instant::now();
        let report = self.report_is_due(now);
        let mut chips = TickFold::default();
        for chain in HashboardIndex::range(MAX_CHAINS) {
            let standing = self.standing(chain, now);
            let summary = self.dies[chain.slot()]
                .stats()
                .filter(|_| standing != Standing::Outside);
            // A rail cut clears the reading first, so this is a chain that
            // stopped while its rail is on.
            if summary.is_none() && self.readings.hottest(chain).is_some() {
                warn!("thermal: chain {} gives no die and left its window", chain);
            }
            self.readings.set(chain, summary);
            let Some(summary) = summary else {
                continue;
            };
            publish_chain(chain, summary);
            if report {
                debug!(
                    "chain {} pvt: hottest {} °C, mean {} °C",
                    chain, summary.max, summary.mean
                );
            }
            chips.include(summary, standing == Standing::Fresh);
        }
        chips.stats()
    }
}
