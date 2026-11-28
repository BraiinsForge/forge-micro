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

//! What the chips of each chain last reported about themselves, and the
//! summaries that the chain sensor judges them by.
//!
//! The driver of a chain writes a die when the chip answers and the
//! sensor reads the table on each sample, from another task and on some
//! boards from another core. Every cell is an atomic, so neither side
//! waits and a die replaces the one before it.

use core::num::NonZeroU16;

use embassy_time::Instant;
use portable_atomic::{AtomicI32, AtomicU64, Ordering};
use ubos_core::index::ChipAddress;
use ubos_core::units::Temperature;
use ubos_machine::MAX_CHAINS;

#[cfg(test)]
#[path = "tests/chip_table.rs"]
mod tests;

/// Chips in the table of one chain: every index a [`ChipAddress`] names.
const CAPACITY: usize = u8::MAX as usize + 1;

/// Stored for a chip that has reported no temperature; no die reports it.
const NO_TEMPERATURE: i32 = i32::MIN;

/// Stored until a chip of the chain answers. The clock does not reach
/// it.
const NO_ANSWER: u64 = u64::MAX;

/// The last die temperature of each chip of one chain. A chip that has
/// reported nothing reads as absent and not as zero.
pub(crate) struct ChipTable {
    temperatures_mc: [AtomicI32; CAPACITY],
    /// When any chip last answered, in ticks. The chain's only clock: the
    /// sensor asks whether readings are still arriving, never which chip
    /// they came from.
    last_answer_ticks: AtomicU64,
}

static CHAINS: [ChipTable; MAX_CHAINS] = [const { ChipTable::new() }; MAX_CHAINS];

impl ChipTable {
    pub(crate) const fn new() -> Self {
        Self {
            temperatures_mc: [const { AtomicI32::new(NO_TEMPERATURE) }; CAPACITY],
            last_answer_ticks: AtomicU64::new(NO_ANSWER),
        }
    }

    /// The tables of the board, one for each chain slot of a machine.
    pub(crate) const fn board() -> &'static [Self] {
        &CHAINS
    }

    /// Take the die of `chip`, received at `now`.
    pub(crate) fn record(&self, chip: ChipAddress, die: Temperature, now: Instant) {
        self.temperatures_mc[chip.slot()].store(die.millicelsius(), Ordering::Relaxed);
        self.last_answer_ticks
            .store(now.as_ticks(), Ordering::Relaxed);
    }

    /// When any chip last answered, absent until one has.
    pub(crate) fn last_answer(&self) -> Option<Instant> {
        let ticks = self.last_answer_ticks.load(Ordering::Relaxed);
        (ticks != NO_ANSWER).then(|| Instant::from_ticks(ticks))
    }

    /// The chips that reported a temperature, with their mean and spread.
    /// The hottest and the mean drive the thermal loop; the spread says
    /// whether one die is running away from the rest.
    pub(crate) fn temperature_summary(&self) -> Option<TemperatureSummary> {
        let mut total = 0i32;
        let mut range: Option<(Temperature, Temperature)> = None;
        let mut count = 0u16;
        let dies = self
            .temperatures_mc
            .iter()
            .map(|die| die.load(Ordering::Relaxed))
            .filter(|&die| die != NO_TEMPERATURE)
            .map(Temperature::from_millicelsius);
        for die in dies {
            total = total.saturating_add(die.millicelsius());
            range = Some(range.map_or((die, die), |(lowest, highest)| {
                (lowest.min(die), highest.max(die))
            }));
            count += 1;
        }
        let (lowest, highest) = range?;
        let chips = NonZeroU16::new(count)?;
        Some(TemperatureSummary {
            chips,
            mean: Temperature::from_millicelsius(total / i32::from(chips.get())),
            lowest,
            highest,
        })
    }
}

/// The chips that reported a die temperature, with their mean and spread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct TemperatureSummary {
    pub(crate) chips: NonZeroU16,
    pub(crate) mean: Temperature,
    pub(crate) lowest: Temperature,
    pub(crate) highest: Temperature,
}
