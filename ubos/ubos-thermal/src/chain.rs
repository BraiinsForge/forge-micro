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
//! loop keeps the last die of each chip in a table of each chain, as the
//! reading of the chip arrives. On
//! each tick the thermal loop takes the hottest and the mean die
//! across the tables for the chip filter, and every so often logs each
//! chain's summary, so no task exists for that alone.
//!
//! A chain is known from its dies alone. It starts with its first die,
//! and from then on it owes a reading: a started chain that is silent for
//! [`MAX_SILENCE`] is an outage, handled by
//! [`SILENT_TICKS_BEFORE_FAULT`]. A chain that never reports a die is
//! never started, so nothing watches it. A board with nothing powered
//! has no dies, which is no fault: "Chain presence" in `docs/MINING.md`.
//!
//! Freshness is the chain's, not the chip's. A chip's turn comes round
//! once per pass, minutes on a long chain, so judging each chip against
//! a clock either halts a healthy board or needs a window too wide to
//! mean anything. The cost is that one chip falling silent among
//! answering neighbours leaves its last reading standing.
//!
//! The producer of a die hands it to thermal when it measures it, and
//! the thermal task writes its series and its cell of the table. The
//! filter takes the hottest and the
//! mean die of the chains on every sample, because a chip that answers
//! once in a pass would leave its window between two turns.

use crate::chain_readings::ChainReadings;
use crate::chip_table::ChipTable;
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
/// act on the outage: its grace is one sample interval and a margin.
const MINER_GRACE_TICKS: u8 = 2;

/// How many samples in a row a silent chain is kept for, whatever
/// [`FORGET_AFTER`] says. With a long sample interval the time alone
/// would forget the chain before the filter runs out and the miner acts,
/// and the outage would clear itself.
// The window of the filter is a few samples.
#[allow(clippy::cast_possible_truncation)]
const SILENT_TICKS_KEPT: u8 =
    SILENT_TICKS_BEFORE_FAULT + (crate::filter::SAMPLES - 1) as u8 + MINER_GRACE_TICKS;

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
    /// What the chips of each chain last reported.
    chips: &'static [ChipTable],
    readings: ChainReadings,
    /// When the next summary of the chains is due.
    report_due: Instant,
    /// The previous report's answer, so a report with nothing new is
    /// recognised without a second clock.
    reported_answer: [Option<Instant>; MAX_CHAINS],
    /// The answer that each forgotten chain stopped at. The table keeps
    /// it, and the chain starts again with an answer after it.
    forgotten: [Option<Instant>; MAX_CHAINS],
    /// See [`SILENT_TICKS_BEFORE_FAULT`].
    silent_ticks: [u8; MAX_CHAINS],
}

impl ChainTemperature {
    pub(crate) fn new() -> Self {
        Self {
            chips: ChipTable::board(),
            readings: ChainReadings::board(),
            report_due: Instant::now() + REPORT_INTERVAL,
            reported_answer: [None; MAX_CHAINS],
            forgotten: [None; MAX_CHAINS],
            silent_ticks: [0; MAX_CHAINS],
        }
    }

    /// Keep `die` as the last die of `chip` of `chain`, which starts the
    /// chain if this is its first die. A chain past the tables of the
    /// board has no place for it.
    pub(crate) fn record(&self, chain: HashboardIndex, chip: ChipAddress, die: Temperature) {
        if let Some(table) = self.chips.get(chain.slot()) {
            table.record(chip, die, Instant::now());
        }
    }

    /// When a chip of `chain` last answered, or `None` for a chain that
    /// is not started: one with no die yet, or one that was forgotten and
    /// has no die since.
    fn last_answer(&self, chain: HashboardIndex) -> Option<Instant> {
        let slot = chain.slot();
        self.chips[slot]
            .last_answer()
            .filter(|&answer| Some(answer) != self.forgotten[slot])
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
        let chips = &self.chips[slot];
        let answered = self.last_answer(chain);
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
        if let Some(temperature) = chips.temperature_summary() {
            debug!(
                "chain {} pvt: {} chips report {} to {} °C, mean {} °C",
                chain, temperature.chips, temperature.lowest, temperature.highest, temperature.mean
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
            let silence = self
                .last_answer(chain)
                .map(|last| now.saturating_duration_since(last));
            let silent = silence.is_some_and(|silence| silence >= MAX_SILENCE);
            self.silent_ticks[slot] = if silent {
                self.silent_ticks[slot].saturating_add(1)
            } else {
                0
            };
            let kept = self.silent_ticks[slot] <= SILENT_TICKS_KEPT;
            if silence.is_none_or(|silence| silence >= FORGET_AFTER && !kept) {
                self.forgotten[slot] = self.chips[slot].last_answer();
                self.readings.set_hottest(chain, None);
                self.silent_ticks[slot] = 0;
                continue;
            }
            any_started = true;
            let summary = (!silent)
                .then(|| self.chips[slot].temperature_summary())
                .flatten();
            self.readings
                .set_hottest(chain, summary.map(|summary| summary.highest));
            if let Some(summary) = summary {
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
