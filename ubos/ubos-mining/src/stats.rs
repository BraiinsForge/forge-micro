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

//! Per-chain accounting, one instance in each [`chain::Handle`](crate::chain::Handle).
//!
//! That chain's serial actor and the miner write a `ChainStats`. The
//! actor publishes it to the API, the display and the metrics store,
//! and it resets the event counts with the `take_*` methods. The serial actor's `Reset`
//! command also runs [`ChainStats::clear`], which puts every
//! per-bring-up field back to its initial value. The chip count has one
//! writer, the miner, which stores it with the enumeration outcome that
//! produced it; the serial actor reports the count it read to the miner
//! and writes nothing here, so the count and the presence can never
//! disagree.
//!
//! A consumer outside the crate reads a [`Chains`] snapshot from
//! `Handle::chains`.

use crate::consts::MAX_POOL_SLOTS;
use crate::hashrate::{HashrateEstimator, solution_shares};
use portable_atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use ubos_core::index::HashboardIndex;
use ubos_core::units::{Frequency, Hashrate, Shares};

pub mod presence;

pub use presence::ChainPresence;
pub use ubos_machine::MAX_CHAINS;

#[cfg(test)]
#[path = "stats/tests/stats.rs"]
mod tests;

/// Sentinel stored in `active_pool` while the chain is mining no pool's
/// work. It lies past [`MAX_POOL_SLOTS`], so no real slot can collide.
const NO_POOL: u8 = u8::MAX;

/// Why a chain failed. The task of the chain is the one writer: the
/// miner sends it the two bring-up failures after the last attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainFailure {
    /// The chain answered `found` chips on its last attempt, and its
    /// descriptor states `expected`.
    ChipCount {
        /// Chips that answered the last enumeration.
        found: u8,
        /// Chips that the hashboard descriptor states.
        expected: u8,
    },
    /// The chain answered every chip and then refused its safe-boot
    /// configuration, or no chip answered the temperature read.
    ConfigRefused,
    /// The serial line of the chain ended while the actor read it.
    LineLost,
}

/// Storage codes for [`ChainFailure`], in the byte above the two chip
/// counts. Zero is a chain with no failure.
const FAILURE_NONE: u32 = 0;
const FAILURE_CHIP_COUNT: u32 = 1;
const FAILURE_CONFIG_REFUSED: u32 = 2;
const FAILURE_LINE_LOST: u32 = 3;

impl ChainFailure {
    fn word(self) -> u32 {
        match self {
            Self::ChipCount { found, expected } => {
                FAILURE_CHIP_COUNT << 16 | u32::from(found) << 8 | u32::from(expected)
            }
            Self::ConfigRefused => FAILURE_CONFIG_REFUSED << 16,
            Self::LineLost => FAILURE_LINE_LOST << 16,
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn from_word(word: u32) -> Option<Self> {
        match word >> 16 {
            FAILURE_CHIP_COUNT => Some(Self::ChipCount {
                found: (word >> 8) as u8,
                expected: word as u8,
            }),
            FAILURE_CONFIG_REFUSED => Some(Self::ConfigRefused),
            FAILURE_LINE_LOST => Some(Self::LineLost),
            _ => None,
        }
    }
}

/// Accounting for a single chain.
pub struct ChainStats {
    hashrate: HashrateEstimator,
    desync_bytes: AtomicU32,
    uart_errors: AtomicU32,
    /// The submissions dropped since the last
    /// [`Self::take_dropped_shares`].
    dropped_shares: AtomicU32,
    pool_shares: [AtomicU64; MAX_POOL_SLOTS],
    /// The work of the solutions that failed the chip difficulty, in
    /// the unit of [`Shares`].
    invalid_shares: AtomicU64,
    /// The frames that the driver wrote to the line of the chain.
    tx_messages: AtomicU64,
    /// The response frames that the driver parsed from the line.
    rx_messages: AtomicU64,
    frequency_khz: AtomicU32,
    active_pool: AtomicU8,
    /// [`ChainPresence::as_code`] in the high byte and
    /// [`ChainPresence::payload`] in the low byte, so one store keeps
    /// the two consistent.
    presence: AtomicU16,
    /// [`ChainFailure::word`], so one store keeps the cause and its
    /// counts consistent.
    failure: AtomicU32,
}

impl ChainStats {
    /// The accounting of a chain with presence `Unknown`, no
    /// failure and each counter at zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hashrate: HashrateEstimator::new(),
            desync_bytes: AtomicU32::new(0),
            uart_errors: AtomicU32::new(0),
            dropped_shares: AtomicU32::new(0),
            pool_shares: [const { AtomicU64::new(0) }; MAX_POOL_SLOTS],
            invalid_shares: AtomicU64::new(0),
            tx_messages: AtomicU64::new(0),
            rx_messages: AtomicU64::new(0),
            frequency_khz: AtomicU32::new(0),
            active_pool: AtomicU8::new(NO_POOL),
            presence: AtomicU16::new(0),
            failure: AtomicU32::new(FAILURE_NONE),
        }
    }

    /// Record a chip solution found against `target`, crediting the
    /// estimator and, when `pool_slot` is in range, that slot's counter,
    /// both as the solution's difficulty in [`Shares`].
    /// The counter wraps, unlike [`Self::add_desync_bytes`]: a `u64` of
    /// shares cannot wrap in practice, and a compare-and-swap would cost
    /// every solution.
    pub fn record_share(&self, target: &[u8; 32], pool_slot: usize) {
        let shares = self.hashrate.record_share(target);
        if let Some(counter) = self.pool_shares.get(pool_slot) {
            counter.fetch_add(shares.get(), Ordering::Relaxed);
        }
    }

    /// Count a solution that failed the chip difficulty of `target`, as
    /// the difficulty of that target in [`Shares`], so the count has the
    /// unit of [`Self::valid_share_count`]. The counter wraps, for the reason
    /// of [`Self::record_share`].
    pub fn record_invalid_share(&self, target: &[u8; 32]) {
        self.invalid_shares
            .fetch_add(solution_shares(target).get(), Ordering::Relaxed);
    }

    /// Saturating, because a mis-clocked line counts bytes at the baud
    /// rate and a wrap would read as the line recovering when it is worst.
    pub fn add_desync_bytes(&self, n: u32) {
        let _ = self
            .desync_bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
                Some(held.saturating_add(n))
            });
    }

    /// Saturating, for the reason of [`Self::add_desync_bytes`].
    pub fn add_uart_error(&self) {
        let _ = self
            .uart_errors
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
                Some(held.saturating_add(1))
            });
    }

    /// Saturating, for the reason of [`Self::add_desync_bytes`].
    pub fn add_dropped_share(&self) {
        let _ = self
            .dropped_shares
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
                Some(held.saturating_add(1))
            });
    }

    /// Count one frame that the driver wrote to the line. The counter
    /// wraps, for the reason of [`Self::record_share`].
    pub fn add_tx_message(&self) {
        self.tx_messages.fetch_add(1, Ordering::Relaxed);
    }

    /// Count `frames` response frames that the driver parsed. The
    /// counter wraps, for the reason of [`Self::record_share`].
    pub fn add_rx_messages(&self, frames: u32) {
        self.rx_messages
            .fetch_add(u64::from(frames), Ordering::Relaxed);
    }

    /// The frames written to the line of the chain since boot.
    #[must_use]
    pub fn tx_messages(&self) -> u64 {
        self.tx_messages.load(Ordering::Relaxed)
    }

    /// The response frames parsed from the line of the chain since boot.
    #[must_use]
    pub fn rx_messages(&self) -> u64 {
        self.rx_messages.load(Ordering::Relaxed)
    }

    /// The submissions dropped since the last call, which resets the
    /// count.
    pub fn take_dropped_shares(&self) -> u32 {
        self.dropped_shares.swap(0, Ordering::Relaxed)
    }

    /// See `HashrateEstimator::hashrate`.
    #[must_use]
    pub fn hashrate(&self) -> Hashrate {
        self.hashrate.hashrate()
    }

    /// The lifetime chip shares of the chain, in diff-1 share units.
    #[must_use]
    pub fn valid_share_count(&self) -> Shares {
        self.hashrate.share_count()
    }

    /// The lifetime work of the solutions that failed the chip
    /// difficulty, in diff-1 share units.
    #[must_use]
    pub fn invalid_share_count(&self) -> Shares {
        Shares::new(self.invalid_shares.load(Ordering::Relaxed))
    }

    /// Zero when `slot` is out of range.
    #[must_use]
    pub fn pool_shares(&self, slot: usize) -> Shares {
        self.pool_shares
            .get(slot)
            .map_or_else(Shares::default, |counter| {
                Shares::new(counter.load(Ordering::Relaxed))
            })
    }

    /// The lifetime bytes that the frame parser dropped to find a
    /// frame start. It saturates.
    #[must_use]
    pub fn desync_bytes(&self) -> u32 {
        self.desync_bytes.load(Ordering::Relaxed)
    }

    /// The lifetime read, write, flush and line errors of the UART.
    /// It saturates.
    #[must_use]
    pub fn uart_errors(&self) -> u32 {
        self.uart_errors.load(Ordering::Relaxed)
    }

    /// Chip count of a `Present` chain, zero for any other state. Read
    /// out of the presence word, so the two cannot disagree.
    #[must_use]
    pub fn chips(&self) -> u16 {
        u16::from(self.presence().chips())
    }

    /// Record the frequency that the serial actor of the chain confirmed.
    pub fn set_frequency(&self, freq: Frequency) {
        self.frequency_khz.store(freq.khz(), Ordering::Relaxed);
    }

    /// The last frequency the serial actor of the chain confirmed,
    /// zero before the first configuration.
    #[must_use]
    pub fn frequency(&self) -> Frequency {
        Frequency::from_khz(self.frequency_khz.load(Ordering::Relaxed))
    }

    /// Record the pool slot whose work the chain was last given, or
    /// `None` when a work tick dispatched nothing.
    pub fn set_active_pool(&self, slot: Option<usize>) {
        let stored = slot
            .and_then(|slot| u8::try_from(slot).ok())
            .filter(|&slot| usize::from(slot) < MAX_POOL_SLOTS)
            .unwrap_or(NO_POOL);
        self.active_pool.store(stored, Ordering::Relaxed);
    }

    /// The pool slot the chain is mining, or `None` if it has no work.
    #[must_use]
    pub fn active_pool(&self) -> Option<usize> {
        let stored = self.active_pool.load(Ordering::Relaxed);
        (stored != NO_POOL).then_some(usize::from(stored))
    }

    /// Record the outcome of an enumeration. The chip count and the
    /// state go in one store.
    pub fn set_presence(&self, presence: ChainPresence) {
        self.presence
            .store(presence_word(presence), Ordering::Relaxed);
    }

    /// The enumeration outcome of the chain, as the last store left it.
    #[must_use]
    pub fn presence(&self) -> ChainPresence {
        let word = self.presence.load(Ordering::Relaxed);
        #[allow(clippy::cast_possible_truncation)]
        ChainPresence::from_code((word >> 8) as u8, word as u8)
    }

    /// Record why the chain failed, with its chip counts in the same store.
    pub fn set_failure(&self, failure: ChainFailure) {
        self.failure.store(failure.word(), Ordering::Relaxed);
    }

    /// The last failure of the chain, or `None` after a chain reset.
    #[must_use]
    pub fn failure(&self) -> Option<ChainFailure> {
        ChainFailure::from_word(self.failure.load(Ordering::Relaxed))
    }

    /// See `HashrateEstimator::stop`.
    pub fn stop_hashrate(&self) {
        self.hashrate.stop();
    }

    /// Every field at this moment.
    #[must_use]
    pub fn snapshot(&self) -> ChainSnapshot {
        self.snapshot_with(self.hashrate())
    }

    /// Every field at this moment beside `hashrate`, which the caller
    /// read before. The read of the hashrate decays it, and the rest is
    /// a load of each field, so a caller with interrupts off calls this.
    #[must_use]
    pub(crate) fn snapshot_with(&self, hashrate: Hashrate) -> ChainSnapshot {
        let mut pool_shares = [Shares::default(); MAX_POOL_SLOTS];
        for (slot, shares) in pool_shares.iter_mut().enumerate() {
            *shares = self.pool_shares(slot);
        }
        ChainSnapshot {
            presence: self.presence(),
            failure: self.failure(),
            frequency: self.frequency(),
            hashrate,
            valid_shares: self.valid_share_count(),
            pool_shares,
            invalid_shares: self.invalid_share_count(),
            desync_bytes: self.desync_bytes(),
            uart_errors: self.uart_errors(),
            active_pool: self.active_pool(),
        }
    }

    /// Reset the per-bring-up fields. The lifetime counters stay, since
    /// this runs on every chain reset.
    pub fn clear(&self) {
        self.frequency_khz.store(0, Ordering::Relaxed);
        self.active_pool.store(NO_POOL, Ordering::Relaxed);
        self.presence
            .store(presence_word(ChainPresence::Unknown), Ordering::Relaxed);
        self.failure.store(FAILURE_NONE, Ordering::Relaxed);
    }
}

fn presence_word(presence: ChainPresence) -> u16 {
    u16::from(presence.as_code()) << 8 | u16::from(presence.payload())
}

impl Default for ChainStats {
    fn default() -> Self {
        Self::new()
    }
}

/// The accounting of one chain at one moment, as a consumer outside the
/// miner reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainSnapshot {
    /// The outcome of the last enumeration of the chain.
    pub presence: ChainPresence,
    /// The last failure of the chain, or `None` after a chain reset.
    pub failure: Option<ChainFailure>,
    /// The last frequency the serial actor of the chain confirmed.
    pub frequency: Frequency,
    /// The smoothed hashrate of the chain.
    pub hashrate: Hashrate,
    /// The lifetime chip shares of the chain.
    pub valid_shares: Shares,
    /// The lifetime chip shares that each pool slot was credited.
    pub pool_shares: [Shares; MAX_POOL_SLOTS],
    /// The lifetime work of the solutions that failed the chip
    /// difficulty, in the unit of `valid_shares`.
    pub invalid_shares: Shares,
    /// The lifetime bytes that the frame parser dropped to find a
    /// frame start.
    pub desync_bytes: u32,
    /// The lifetime read, write, flush and line errors of the UART.
    pub uart_errors: u32,
    /// The pool slot the chain is mining, or `None` if it has no work.
    pub active_pool: Option<usize>,
}

impl ChainSnapshot {
    /// Chip count of a `Present` chain, zero for any other state.
    #[must_use]
    pub fn chips(&self) -> u16 {
        u16::from(self.presence.chips())
    }
}

/// Every wired chain at one moment, in chain order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chains(heapless::Vec<ChainSnapshot, MAX_CHAINS>);

impl Chains {
    /// The snapshots of the wired chains, in chain order.
    pub fn iter(&self) -> impl Iterator<Item = &ChainSnapshot> {
        self.0.iter()
    }

    /// Saturating sum over the wired chains.
    #[must_use]
    pub fn machine_hashrate(&self) -> Hashrate {
        self.iter().fold(Hashrate::default(), |total, chain| {
            total.saturating_add(chain.hashrate)
        })
    }

    /// Saturating sum over the wired chains.
    #[must_use]
    pub fn machine_valid_share_count(&self) -> Shares {
        self.iter().fold(Shares::default(), |total, chain| {
            total.saturating_add(chain.valid_shares)
        })
    }

    /// Replace the snapshot of `chain`, when the miner has published
    /// that chain.
    pub(crate) fn refresh(&mut self, chain: HashboardIndex, snapshot: ChainSnapshot) {
        if let Some(held) = self.0.get_mut(chain.slot()) {
            *held = snapshot;
        }
    }

    /// How many wired chains are `Present`, which is at most
    /// [`MAX_CHAINS`].
    #[must_use]
    pub fn present_chain_count(&self) -> u8 {
        let count = self
            .iter()
            .filter(|chain| chain.presence.is_present())
            .count();
        u8::try_from(count).unwrap_or(u8::MAX)
    }
}

impl FromIterator<ChainSnapshot> for Chains {
    /// Chains past [`MAX_CHAINS`] are dropped, because no machine wires
    /// more.
    fn from_iter<I: IntoIterator<Item = ChainSnapshot>>(chains: I) -> Self {
        Self(chains.into_iter().take(MAX_CHAINS).collect())
    }
}
