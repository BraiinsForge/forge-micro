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

//! The coolest, the mean and the hottest die of each chain, as the
//! thermal task last took them.
//!
//! The chain reduction of `chain` is the one writer. The API and the tuner
//! read them through [`crate::Handle::chains`].
//!
//! The table follows the dies alone, so it holds the readings of a chain
//! that was just reset until the next sample ends. A consumer that shows
//! a reading takes it for a present chain alone.

use crate::TempStats;
use portable_atomic::{AtomicI32, Ordering};
use ubos_core::index::{HashboardIndex, MAX_CHAINS};
use ubos_core::units::Temperature;

/// One temperature in millidegrees, or none.
struct Cell(AtomicI32);

impl Cell {
    /// Stands for no temperature; no sensor reports it.
    const EMPTY: i32 = i32::MIN;

    const fn new() -> Self {
        Self(AtomicI32::new(Self::EMPTY))
    }

    fn load(&self) -> Option<Temperature> {
        let stored = self.0.load(Ordering::Relaxed);
        (stored != Self::EMPTY).then(|| Temperature::from_millicelsius(stored))
    }

    fn store(&self, value: Option<Temperature>) {
        self.0.store(
            value.map_or(Self::EMPTY, Temperature::millicelsius),
            Ordering::Relaxed,
        );
    }
}

/// The readings of one chain.
pub(crate) struct ChainReading {
    coolest: Cell,
    hottest: Cell,
    mean: Cell,
}

impl ChainReading {
    pub(crate) const fn new() -> Self {
        Self {
            coolest: Cell::new(),
            hottest: Cell::new(),
            mean: Cell::new(),
        }
    }
}

static CHAIN_READINGS: [ChainReading; MAX_CHAINS] = [const { ChainReading::new() }; MAX_CHAINS];

/// The readings of every chain slot as a consumer sees them.
#[derive(Clone, Copy)]
pub struct ChainReadings {
    table: &'static [ChainReading],
}

impl ChainReadings {
    /// The readings over a caller-owned table, for a test that needs a
    /// table of its own.
    #[cfg(test)]
    pub(crate) const fn new(table: &'static [ChainReading]) -> Self {
        Self { table }
    }

    /// The readings of the board.
    pub(crate) const fn board() -> Self {
        Self {
            table: &CHAIN_READINGS,
        }
    }

    /// Slots in the table, wired up or not.
    #[must_use]
    pub const fn slots(&self) -> usize {
        self.table.len()
    }

    /// The coolest, the mean and the hottest die of `chain`, or `None`
    /// while the chain is outside its window and for a slot past the
    /// table. The module doc of `chain` holds the window.
    #[must_use]
    pub fn dies(&self, chain: HashboardIndex) -> Option<TempStats> {
        let reading = self.table.get(chain.slot())?;
        Some(TempStats {
            min: reading.coolest.load()?,
            max: reading.hottest.load()?,
            mean: reading.mean.load()?,
        })
    }

    /// The hottest die of `chain`, and `None` where [`dies`](Self::dies)
    /// gives `None`.
    #[must_use]
    pub fn hottest(&self, chain: HashboardIndex) -> Option<Temperature> {
        self.dies(chain).map(|dies| dies.max)
    }

    /// `None` clears the readings. Every reader runs on the executor of
    /// the thermal task, so it takes each cell from one call of this.
    pub(crate) fn set(&self, chain: HashboardIndex, dies: Option<TempStats>) {
        let reading = &self.table[chain.slot()];
        reading.coolest.store(dies.map(|dies| dies.min));
        reading.hottest.store(dies.map(|dies| dies.max));
        reading.mean.store(dies.map(|dies| dies.mean));
    }
}
