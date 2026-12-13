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
//! reading of the chip arrives. On each tick the thermal loop
//! takes the hottest and the mean die across the chains for the chip
//! filter, and every so often logs each chain's summary, so no task
//! exists for that alone.
//!
//! A chain is known from its dies alone. It starts with its first die,
//! and from then on it owes a reading: a started chain that is silent for
//! [`MAX_SILENCE`] is an outage, handled by
//! [`SILENT_TICKS_BEFORE_FAULT`]. A chain that never reports a die is
//! never started, so nothing watches it. A board with nothing powered
//! has no dies, which is no fault: "Chain presence" in
//! `ubos_mining::chain::presence`.
//!
//! Freshness is the chain's, not the chip's. A chip's turn comes round
//! once per pass, minutes on a long chain, so judging each chip against
//! a clock either stops a healthy board or needs a window too wide to
//! mean anything. One chip falling silent among answering neighbours
//! fades from the peak of its chain within a few passes.
//!
//! The filter takes the hottest and the mean die of the chains on every
//! sample, because a chip that answers once in a pass would leave its
//! window between two turns.

use crate::chain_readings::ChainReadings;
use crate::metrics::publish_chain;
use crate::peak::Peak;
use crate::stats::{Accumulator, TempStats};
use embassy_time::{Duration, Instant};
use ubos_core::index::{ChipAddress, HashboardIndex, MAX_CHAINS};
use ubos_core::units::Temperature;
use ubos_logging::{debug, warn};

#[cfg(test)]
#[path = "tests/chain.rs"]
mod tests;

/// Longest a started chain may go without a reading before it is silent.
/// It must outlast the walk from a bring-up reading to the end of the
/// tuner's ramp, measured at 36 s, which is the longest stretch in which
/// nothing drives the chain.
pub(crate) const MAX_SILENCE: Duration = Duration::from_secs(60);

/// How long a chain may be silent before it is forgotten, and starts
/// again with its next die. A chain that left the board must not hold
/// the dies of the others back for ever, and by this time the miner has
/// acted on the outage.
const FORGET_AFTER: Duration = Duration::from_secs(2 * MAX_SILENCE.as_secs());

/// How many samples the miner needs after the chip filter runs out to
/// act on the outage: it stops on the tick that sets the missing control
/// temperature flag.
const MINER_GRACE_TICKS: u8 = 1;

/// How many samples in a row a silent chain is kept for, whatever
/// [`FORGET_AFTER`] says. With a long sample interval the time alone
/// would forget the chain before the filter runs out and the miner acts,
/// and the outage would clear itself.
// The window of the filter is a few samples.
#[allow(clippy::cast_possible_truncation)]
const SILENT_TICKS_KEPT: u8 =
    SILENT_TICKS_BEFORE_FAULT + (crate::filter::SAMPLES - 1) as u8 + MINER_GRACE_TICKS;

/// A pause in the dies of a chain after which its next die starts the
/// peak anew, so a chain that was silent for a whole outage does not
/// keep the peak from before. It is the silence of an outage, so the
/// tuner's ramp and a sensor read at the slowest sample interval never
/// restart the peak.
pub(crate) const RESTART_PAUSE: Duration = MAX_SILENCE;

/// How many samples in a row a started chain may be silent before no
/// chain gives its dies, so the chip filter runs out and mining cuts
/// the rail. The first
/// silent sample still delivers a sibling's hot reading, so a trip
/// already in hand is not delayed; from the second on, the quiet chain's
/// unread dies count for more.
pub(crate) const SILENT_TICKS_BEFORE_FAULT: u8 = 2;

const REPORT_INTERVAL: Duration = Duration::from_secs(10);

/// The thermal loop's view of a board whose chips are its thermometer.
/// Each started chain's own hottest chip is written into
/// [`ChainReadings`].
pub(crate) struct ChainTemperature {
    dies: [Peak; MAX_CHAINS],
    /// When a chip of each chain last answered. A chain is started once
    /// it holds an answer.
    last_answer: [Option<Instant>; MAX_CHAINS],
    readings: ChainReadings,
    /// When the next summary of the chains is due.
    report_due: Instant,
    /// The previous report's answer, so a report with nothing new is
    /// recognised without a second clock.
    reported_answer: [Option<Instant>; MAX_CHAINS],
    /// See [`SILENT_TICKS_BEFORE_FAULT`].
    silent_ticks: [u8; MAX_CHAINS],
}

impl ChainTemperature {
    pub(crate) fn new() -> Self {
        Self {
            dies: [const { Peak::new() }; MAX_CHAINS],
            last_answer: [None; MAX_CHAINS],
            readings: ChainReadings::board(),
            report_due: Instant::now() + REPORT_INTERVAL,
            reported_answer: [None; MAX_CHAINS],
            silent_ticks: [0; MAX_CHAINS],
        }
    }

    /// Fold `die`, which `chip` of `chain` read, into the dies of
    /// `chain`, which starts the chain if this is its first die. A chain
    /// past the slots of a machine has no place for it.
    pub(crate) fn record(&mut self, chain: HashboardIndex, chip: ChipAddress, die: Temperature) {
        let slot = chain.slot();
        let (Some(dies), Some(last_answer)) =
            (self.dies.get_mut(slot), self.last_answer.get_mut(slot))
        else {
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
    }

    /// Drop everything that is known of `chain`, so its next die starts
    /// it again.
    fn forget(&mut self, chain: HashboardIndex) {
        let slot = chain.slot();
        self.dies[slot] = Peak::new();
        self.last_answer[slot] = None;
        self.reported_answer[slot] = None;
        self.readings.set_hottest(chain, None);
        self.silent_ticks[slot] = 0;
    }

    /// Drop everything that is known of every chain. A rail cut ends the
    /// dies of all of them, and the next bring-up may not start each one.
    pub(crate) fn forget_all(&mut self) {
        for chain in HashboardIndex::range(MAX_CHAINS) {
            self.forget(chain);
        }
    }

    fn stalled(&self) -> bool {
        self.silent_ticks
            .iter()
            .any(|&ticks| ticks >= SILENT_TICKS_BEFORE_FAULT)
    }

    /// Every [`REPORT_INTERVAL`], one summary line of each started chain.
    fn report(&mut self, now: Instant) {
        if now < self.report_due {
            return;
        }
        // The next deadline is a full interval from now, so a stalled
        // loop cannot make this fire repeatedly to catch up.
        self.report_due = now + REPORT_INTERVAL;
        for chain in HashboardIndex::range(MAX_CHAINS) {
            self.report_chain(chain);
        }
    }

    /// One started chain's log line.
    fn report_chain(&mut self, chain: HashboardIndex) {
        let slot = chain.slot();
        let answered = self.last_answer[slot];
        if answered.is_none() {
            return;
        }
        if answered == self.reported_answer[slot] {
            warn!(
                "chain {} pvt: nothing reported since the last report",
                chain
            );
            return;
        }
        self.reported_answer[slot] = answered;
        if let Some(dies) = self.dies[slot].stats() {
            debug!(
                "chain {} pvt: hottest {} °C, mean {} °C",
                chain, dies.max, dies.mean
            );
        }
    }

    /// The hottest and the mean die of the started chains now, and
    /// `None` when no chain is started or one of them is stalled.
    pub(crate) fn sample(&mut self) -> Option<TempStats> {
        let now = Instant::now();
        self.report(now);
        let mut chips: Option<Accumulator> = None;
        let mut any_started = false;
        for chain in HashboardIndex::range(MAX_CHAINS) {
            let slot = chain.slot();
            let Some(last) = self.last_answer[slot] else {
                continue;
            };
            let silence = now.saturating_duration_since(last);
            let silent = silence >= MAX_SILENCE;
            self.silent_ticks[slot] = if silent {
                self.silent_ticks[slot].saturating_add(1)
            } else {
                0
            };
            if silence >= FORGET_AFTER && self.silent_ticks[slot] > SILENT_TICKS_KEPT {
                self.forget(chain);
                continue;
            }
            any_started = true;
            let summary = self.dies[slot].stats().filter(|_| !silent);
            self.readings
                .set_hottest(chain, summary.map(|summary| summary.max));
            if let Some(summary) = summary {
                publish_chain(chain, summary);
                chips = chips
                    .map(|acc| acc.include(summary))
                    .or_else(|| Some(summary.into()));
            }
        }
        // Nothing reports a die, so nothing owes a reading; see the
        // module doc.
        if !any_started {
            return None;
        }
        // A stalled chain stops the dies of every chain, so the chip
        // filter empties and the readings of a sibling cannot stand in
        // for the dies that nothing reads.
        if self.stalled() {
            return None;
        }
        chips.map(Accumulator::stats)
    }
}
