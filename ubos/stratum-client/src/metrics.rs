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

//! Per-pool counters, one [`PoolMetrics`] per pool slot.
//!
//! Every counter a pool session accumulates over its lifetime lives
//! here: accepted and rejected shares, their work, the pool difficulty,
//! reconnect attempts, and reachability. Session tasks write through
//! [`PoolHandle`](crate::asic_session::PoolHandle) or, for the visitor's
//! share counters, through the slot index `StratumState` already
//! carries. Readers take a `PoolMetricsSnapshot` rather than the
//! atomics themselves, and another crate reads through
//! [`PoolCountersHandle`]: the sums over all slots, or the
//! [`PoolCounters`] of one slot.
//! A session writes the count and the work of a submit one after the
//! other with no lock, so a read between the two holds the count of a
//! submit without its work.
//!
//! # Stale solutions
//!
//! One dropped solution is no warning, as the doc of
//! `STALE_SOLUTIONS_EVENT_MIN` says. Many drops in a short time show a
//! fault, and [`CountsTold`] records the event `pool_stale_solutions`
//! for them:
//!
//! - The session counts the drops in blocks of half a period of the
//!   count events.
//! - At the end of each block it adds the count of the block before.
//! - A sum at or above the minimum records one event with that sum.
//! - After an event the next block is judged alone, so no drop is
//!   reported twice.
//!
//! The doc of `CountsTold::record_stale` says why two blocks are judged
//! together. Drops that are spread over three blocks can stay below the
//! minimum in each pair.

use embassy_time::Duration;
use portable_atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use ubos_core::units::{Difficulty, Shares};

use crate::run::POOL_INDEX_SPACE;

/// Period of the counter pushes from the pool session task.
pub(crate) const PUSH_PERIOD: Duration = Duration::from_secs(2);

/// Period of the events that tell how many shares and jobs a pool cost.
/// A pool that rejects each share writes one record each period, where
/// one record for each share would fill the ring.
pub(crate) const COUNT_EVENT_PERIOD: Duration = Duration::from_secs(60);

#[cfg(test)]
#[path = "tests/metrics.rs"]
mod tests;

/// One pool slot's lifetime counters.
pub struct PoolMetrics {
    shares_accepted: AtomicU64,
    shares_rejected: AtomicU64,
    /// Sum of the `work` of the accepted submits, in diff-1 share units.
    work_accepted: AtomicU64,
    /// Sum of the `work` of the rejected submits, in diff-1 share units.
    work_rejected: AtomicU64,
    /// Jobs the ring refused, since boot.
    jobs_dropped: AtomicU64,
    /// Solutions dropped before the wire because their work was gone.
    solutions_stale: AtomicU64,
    /// Difficulty of the target the pool last sent, `0` before the first
    /// and for a target outside the approximation.
    difficulty: AtomicU64,
    reconnects: AtomicU32,
    /// Cleared by the first call to [`PoolMetrics::record_reconnect_attempt`];
    /// see its doc for why.
    first_reconnect_attempt: AtomicBool,
    alive: AtomicBool,
}

impl PoolMetrics {
    const fn new() -> Self {
        Self {
            shares_accepted: AtomicU64::new(0),
            shares_rejected: AtomicU64::new(0),
            work_accepted: AtomicU64::new(0),
            work_rejected: AtomicU64::new(0),
            jobs_dropped: AtomicU64::new(0),
            solutions_stale: AtomicU64::new(0),
            difficulty: AtomicU64::new(0),
            reconnects: AtomicU32::new(0),
            first_reconnect_attempt: AtomicBool::new(true),
            alive: AtomicBool::new(false),
        }
    }

    /// Record `count` shares the pool accepted, worth `work` in all.
    pub(crate) fn record_shares_accepted(&self, count: u32, work: u64) {
        self.shares_accepted
            .fetch_add(u64::from(count), Ordering::Relaxed);
        self.work_accepted.fetch_add(work, Ordering::Relaxed);
    }

    /// Record one share the pool rejected, worth `work`.
    pub(crate) fn record_share_rejected(&self, work: u64) {
        self.shares_rejected.fetch_add(1, Ordering::Relaxed);
        self.work_rejected.fetch_add(work, Ordering::Relaxed);
    }

    /// Record one job that the ring refused.
    pub(crate) fn record_job_dropped(&self) {
        self.jobs_dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Record one solution dropped before the wire, because the work it
    /// answers is gone.
    pub(crate) fn record_solution_stale(&self) {
        self.solutions_stale.fetch_add(1, Ordering::Relaxed);
    }

    /// Record the difficulty of the target the pool sent, or `0` for a
    /// slot that no session backs.
    pub(crate) fn set_difficulty(&self, difficulty: u64) {
        self.difficulty.store(difficulty, Ordering::Relaxed);
    }

    /// Increment the reconnect counter on every call past the first.
    ///
    /// The pool session task calls this at the top of its outer
    /// reconnect loop. The very first call after boot is a no-op so a
    /// successful first connection does not register as a reconnect;
    /// every subsequent loop entry adds one, capturing both TCP-level
    /// connect failures and session-level disconnects.
    pub(crate) fn record_reconnect_attempt(&self) {
        if !self.first_reconnect_attempt.swap(false, Ordering::Relaxed) {
            self.reconnects.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn set_alive(&self, alive: bool) {
        self.alive.store(alive, Ordering::Relaxed);
    }

    /// Accepted shares since boot.
    pub(crate) fn shares_accepted(&self) -> u64 {
        self.shares_accepted.load(Ordering::Relaxed)
    }

    /// Rejected shares since boot.
    pub(crate) fn shares_rejected(&self) -> u64 {
        self.shares_rejected.load(Ordering::Relaxed)
    }

    /// Snapshot every counter in one pass.
    pub(crate) fn snapshot(&self) -> PoolMetricsSnapshot {
        PoolMetricsSnapshot {
            shares_accepted: self.shares_accepted.load(Ordering::Relaxed),
            shares_rejected: self.shares_rejected.load(Ordering::Relaxed),
            work_accepted: Shares::new(self.work_accepted.load(Ordering::Relaxed)),
            work_rejected: Shares::new(self.work_rejected.load(Ordering::Relaxed)),
            jobs_dropped: self.jobs_dropped.load(Ordering::Relaxed),
            solutions_stale: self.solutions_stale.load(Ordering::Relaxed),
            difficulty: Difficulty::new(self.difficulty.load(Ordering::Relaxed)),
            reconnects: self.reconnects.load(Ordering::Relaxed),
            alive: self.alive.load(Ordering::Relaxed),
        }
    }
}

/// A consistent read of one slot's counters at one point in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoolMetricsSnapshot {
    pub(crate) shares_accepted: u64,
    pub(crate) shares_rejected: u64,
    pub(crate) work_accepted: Shares,
    pub(crate) work_rejected: Shares,
    pub(crate) jobs_dropped: u64,
    pub(crate) solutions_stale: u64,
    pub(crate) difficulty: Difficulty,
    pub(crate) reconnects: u32,
    pub(crate) alive: bool,
}

/// Pushes of the counters in one period of the count events.
const COUNT_EVENT_PUSHES: u64 = COUNT_EVENT_PERIOD.as_secs() / PUSH_PERIOD.as_secs();

/// Pushes of the counters in one block of the stale solutions, which is
/// half a period. [`CountsTold::record_stale`] judges two blocks
/// together, so the solutions it judges came within one period.
const STALE_BLOCK_PUSHES: u64 = COUNT_EVENT_PUSHES / 2;

// The end of a period must end a block too, because the caller asks for
// the period only at the end of a block.
const _: () =
    assert!(STALE_BLOCK_PUSHES > 0 && COUNT_EVENT_PUSHES.is_multiple_of(STALE_BLOCK_PUSHES));

/// Stale solutions in two blocks next to each other that make an event.
/// A pool cleans its jobs at each new block of the chain, so a miner
/// that works correctly drops one now and then, and fewer than this many
/// show no fault.
const STALE_SOLUTIONS_EVENT_MIN: u32 = 10;

/// What the count events of a pool slot already told, so each period
/// tells only what came after. The session task of the slot holds it
/// across its sessions, so a session shorter than a period still counts.
#[derive(Default)]
pub struct CountsTold {
    shares_rejected: u64,
    jobs_dropped: u64,
    solutions_stale: u64,
    /// Stale solutions of the block before the running one, or zero when
    /// an event already told them.
    stale_block_before: u32,
    /// Pushes since the last end of a period.
    pushes: u64,
}

impl CountsTold {
    /// Count one push of the counters. True at the end of each block of
    /// the stale solutions, when the caller calls
    /// [`record_stale`](Self::record_stale).
    pub(crate) fn push_is_block_end(&mut self) -> bool {
        self.pushes = self.pushes % COUNT_EVENT_PUSHES + 1;
        self.pushes.is_multiple_of(STALE_BLOCK_PUSHES)
    }

    /// True when the last push ended a [`COUNT_EVENT_PERIOD`], when the
    /// caller calls [`record`](Self::record).
    pub(crate) fn is_period_end(&self) -> bool {
        self.pushes == COUNT_EVENT_PUSHES
    }

    /// Record one event for each count of rejected shares and dropped
    /// jobs that grew since the last call. A count of zero records
    /// nothing.
    pub(crate) fn record(&mut self, pool: u8, now: &PoolMetricsSnapshot) {
        tell(
            &mut self.shares_rejected,
            now.shares_rejected,
            pool,
            crate::events::pool_shares_rejected,
        );
        tell(
            &mut self.jobs_dropped,
            now.jobs_dropped,
            pool,
            crate::events::pool_jobs_dropped,
        );
    }

    /// Record the stale solutions of the block that ends now and of the
    /// block before it as one event, when they are at least
    /// [`STALE_SOLUTIONS_EVENT_MIN`] together, because a burst that
    /// crosses the edge of a block can be below the minimum in each of
    /// them. An event tells both blocks, so the next call judges its
    /// block alone, and the solutions of a sum below the minimum are told
    /// by the `pool_stale_solutions` series alone.
    pub(crate) fn record_stale(&mut self, pool: u8, now: &PoolMetricsSnapshot) {
        let block = growth(&mut self.solutions_stale, now.solutions_stale);
        let both = block.saturating_add(self.stale_block_before);
        if both >= STALE_SOLUTIONS_EVENT_MIN {
            crate::events::pool_stale_solutions(pool, both);
            self.stale_block_before = 0;
        } else {
            self.stale_block_before = block;
        }
    }
}

/// Record `event` with the growth of a counter since `told`, see
/// [`growth`]. No growth records nothing.
fn tell(told: &mut u64, now: u64, pool: u8, event: fn(u8, u32)) {
    let growth = growth(told, now);
    if growth > 0 {
        event(pool, growth);
    }
}

/// The growth of a counter since `told`, which then moves to `now`. A
/// growth past what an event argument holds saturates.
fn growth(told: &mut u64, now: u64) -> u32 {
    let growth = now.saturating_sub(core::mem::replace(told, now));
    u32::try_from(growth).unwrap_or(u32::MAX)
}

/// Every pool slot's counters, indexed by pool index; see
/// [`crate::run::POOL_INDEX_SPACE`] for the size bound.
type PoolTable = [PoolMetrics; POOL_INDEX_SPACE];

pub(crate) static POOL_METRICS: PoolTable = [const { PoolMetrics::new() }; POOL_INDEX_SPACE];

/// The counters for `pool_index`, or `None` past [`POOL_INDEX_SPACE`]. The
/// session code of this crate counts through it.
pub(crate) fn for_slot(pool_index: usize) -> Option<&'static PoolMetrics> {
    POOL_METRICS.get(pool_index)
}

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("stratum");

/// Reader-side handle to the pool counters. It holds no data, because the
/// session tasks of this crate count in the private statics directly, and a
/// firmware takes it once and passes a copy to each reader.
#[derive(Clone, Copy)]
pub struct PoolCountersHandle(());

impl PoolCountersHandle {
    /// The firmware's one pool counter handle. A second call panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> Self {
        TAKEN.take();
        Self(())
    }

    /// Per-pool reachability bitmap, one bit per pool index: a set bit renders
    /// as `Alive` on the dashboard, a clear bit as `Dead`, including an
    /// unconfigured slot. Owned here rather than in `ubos-net` because
    /// reachability is a stratum concern.
    #[must_use]
    pub fn pool_alive_bitmap(&self) -> u8 {
        let mut bitmap = 0u8;
        for (pool_index, metrics) in POOL_METRICS.iter().enumerate() {
            if metrics.snapshot().alive {
                bitmap |= 1u8 << pool_index;
            }
        }
        bitmap
    }

    /// Shares the pool has accepted since boot, summed across every pool
    /// slot.
    #[must_use]
    pub fn shares_accepted(&self) -> u64 {
        POOL_METRICS.iter().map(PoolMetrics::shares_accepted).sum()
    }

    /// Shares the pool has rejected since boot, summed across every pool
    /// slot.
    #[must_use]
    pub fn shares_rejected(&self) -> u64 {
        POOL_METRICS.iter().map(PoolMetrics::shares_rejected).sum()
    }

    /// The share counters of the slot `pool_index`, or `None` for an
    /// index that is no slot. A reader that shows each pool apart takes
    /// them here, because the sums above mix the pools.
    #[must_use]
    pub fn slot(&self, pool_index: usize) -> Option<PoolCounters> {
        let snapshot = for_slot(pool_index)?.snapshot();
        Some(PoolCounters {
            shares_accepted: snapshot.shares_accepted,
            shares_rejected: snapshot.shares_rejected,
            work_accepted: snapshot.work_accepted,
            work_rejected: snapshot.work_rejected,
        })
    }
}

/// The share counters of one pool slot since boot. Each one wraps, so a
/// reader that wants the growth between two reads subtracts with a wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolCounters {
    /// Submits that the pool accepted.
    pub shares_accepted: u64,
    /// Submits that the pool rejected.
    pub shares_rejected: u64,
    /// Work of the accepted submits, in shares of difficulty 1.
    pub work_accepted: Shares,
    /// Work of the rejected submits, in shares of difficulty 1.
    pub work_rejected: Shares,
}
