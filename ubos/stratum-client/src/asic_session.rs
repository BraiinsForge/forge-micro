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

//! `AsicSession` — the polled-cell contract between the host-side
//! stratum sessions and whatever drives the ASIC.
//!
//! One work/solution channel pair per pool slot. `work[slot]` is a
//! `Watch<WorkAssignment>`: each session writes its latest assignment
//! unconditionally (latest-wins), and the ASIC dispatcher decides at
//! dispatch time which slot's cell to read. That decision lives on
//! the consumer side, in `ubos-mining`'s scheduler: a share-ratio
//! policy fed back by difficulty-1 shares picks the slot for each
//! work tick. `solutions[slot]` is a `Channel<Solution>`: the ASIC
//! routes each found solution back to the slot whose work produced
//! it, so a session still receives and submits its in-flight
//! solutions after the scheduler moves on to another slot. Sessions
//! access their pair through a [`PoolHandle`] and never learn which
//! slot the scheduler is currently reading.
//!
//! The two channels differ on purpose. Work has no backlog: a slow chip
//! skips to the newest assignment. A solution can be a payment, so it
//! waits in a real queue and nothing overwrites it. The
//! `CriticalSectionRawMutex` of both makes each end safe on another
//! core, which is how a board with two cores runs the serial task on
//! core 1.
//!
//! # Series
//!
//! The session of a slot pushes seven series, each with the slot in the
//! label `pool`. It pushes them at each reconnect attempt, after each
//! pool message that moved a counter, and on a period while the slot has
//! a pool, through connect and backoff too. A slot that never had a pool
//! in the config has no session and none of these series. A slot whose
//! pool is removed keeps pushing its last counts, and its difficulty as
//! 0.
//!
//! - `pool_submits{type="accepted"}` and `pool_submits{type="rejected"}`
//!   count the submits that the pool accepted and rejected.
//! - `pool_shares{type="accepted"}` and `pool_shares{type="rejected"}`
//!   are the sums of the work of those submits, in shares of 2^32
//!   expected hashes. A Stratum V2 pool names no work in its error, so
//!   the rejected sum counts the difficulty of the channel target when
//!   the error arrives.
//! - `pool_difficulty` is the difficulty of the target that the pool
//!   last sent, as a whole number: 0 below difficulty 1 and when the
//!   target is too hard for it. A target change pushes it at once. It
//!   reads 0 until the first target, and again from the end of each
//!   session until the first target of the next one.
//! - `pool_reconnects` counts the reconnect attempts.
//! - `pool_stale_solutions` counts the solutions that the session
//!   dropped as stale and did not submit. A drop reaches the series at
//!   the next push.
//!
//! No series has an unlabelled duplicate, so a board total is a sum
//! over the label.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::watch::{DynReceiver, Watch};
use embassy_time::Ticker;

use crate::metrics::{CountsTold, PoolMetricsSnapshot};
use crate::work::{Solution, WorkAssignment};
use ubos_metrics::catalog::{POOL_LABEL, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Count;

#[cfg(test)]
#[path = "tests/asic_session.rs"]
mod tests;

/// Channel depth for solutions, per slot. Far more headroom than a
/// CPU mock produces between the host's `select!` polls.
pub const SOLUTION_QUEUE_DEPTH: usize = 8;

/// Polled host↔ASIC handoff with one channel pair per pool slot.
///
/// `N` is the pool-slot capacity. `CHAINS` is the receiver budget of
/// each slot's work cell: every chain's serial actor takes one receiver
/// from every slot, so it is the number of chains the session feeds.
/// Both default to 1 so single-pool, single-chain consumers, such as
/// host tooling and tests, can keep writing plain `AsicSession`;
/// firmware instantiates the alias from `ubos-firmware`, which fixes
/// `CHAINS` at the machine ceiling. Firmware allocates one in a
/// `static` and passes `&'static AsicSession<N, CHAINS>` to both the
/// host-side stratum tasks and the ASIC-side worker.
pub struct AsicSession<const N: usize = 1, const CHAINS: usize = 1> {
    work: [Watch<CriticalSectionRawMutex, WorkAssignment, CHAINS>; N],
    solutions: [Channel<CriticalSectionRawMutex, Solution, SOLUTION_QUEUE_DEPTH>; N],
}

impl<const N: usize, const CHAINS: usize> AsicSession<N, CHAINS> {
    /// A session with no work published and no solution queued. It
    /// is `const`, so firmware holds it in a `static`.
    #[must_use]
    pub const fn new() -> Self {
        const { assert!(N > 0, "AsicSession needs at least one slot") };
        Self {
            work: [const { Watch::new() }; N],
            solutions: [const { Channel::new() }; N],
        }
    }

    // ---- Host side ----

    /// Per-slot face of the session, handed to the stratum task that
    /// owns `slot`.
    ///
    /// # Panics
    ///
    /// Panics if `slot` is not below `N`.
    #[must_use]
    pub fn pool_handle(&self, slot: usize) -> PoolHandle<'_, N, CHAINS> {
        assert!(slot < N, "pool slot out of range");
        PoolHandle {
            session: self,
            slot,
        }
    }

    // ---- ASIC side ----

    /// Receiver handle for one slot's work cell. The budget is one
    /// receiver per chain per slot, `CHAINS` in all, and the call
    /// returns `None` once a slot has handed out that many.
    ///
    /// # Panics
    ///
    /// Panics if `slot` is not below `N`.
    #[must_use]
    pub fn work_receiver(&self, slot: usize) -> Option<DynReceiver<'_, WorkAssignment>> {
        assert!(slot < N, "pool slot out of range");
        self.work[slot].dyn_receiver()
    }

    /// Push a found solution into `slot`'s channel — the slot that
    /// dispatched the originating work, not necessarily the slot the
    /// scheduler currently reads. Returns `false` on full, since the
    /// chip's own FIFO is tiny and the host is expected to drain
    /// promptly.
    ///
    /// # Panics
    ///
    /// Panics if `slot` is not below `N`.
    pub fn submit_solution(&self, slot: usize, solution: Solution) -> bool {
        self.solutions[slot].try_send(solution).is_ok()
    }
}

impl<const N: usize, const CHAINS: usize> Default for AsicSession<N, CHAINS> {
    fn default() -> Self {
        Self::new()
    }
}

/// One pool slot's face of the [`AsicSession`] — the only view a
/// stratum session task gets. `Copy`: the firmware creates one per
/// session task from the shared `&'static AsicSession<N, CHAINS>`.
#[derive(Clone, Copy)]
pub struct PoolHandle<'a, const N: usize, const CHAINS: usize> {
    session: &'a AsicSession<N, CHAINS>,
    slot: usize,
}

impl<const N: usize, const CHAINS: usize> PoolHandle<'_, N, CHAINS> {
    /// Slot index this handle publishes to and drains, doubling as
    /// the pool index into the table of [`crate::PoolCountersHandle`].
    #[must_use]
    pub fn slot(&self) -> usize {
        self.slot
    }

    /// `None` for a slot past the counter table.
    pub(crate) fn counters(&self) -> Option<PoolMetricsSnapshot> {
        crate::metrics::for_slot(self.slot).map(crate::metrics::PoolMetrics::snapshot)
    }

    /// Push the slot's counters, labelled `pool="<slot>"`, and
    /// return the snapshot pushed. A full channel drops the sample rather
    /// than waiting, so the session future holds no metric across an
    /// await; [`Self::push_counters_periodically`] replaces a dropped one.
    pub(crate) fn push_counters(&self) -> Option<PoolMetricsSnapshot> {
        let snapshot = self.counters()?;
        // Each series pair is told apart by the answer of the pool.
        for (answer, submits, work) in [
            ("accepted", snapshot.shares_accepted, snapshot.work_accepted),
            ("rejected", snapshot.shares_rejected, snapshot.work_rejected),
        ] {
            metric!("pool_submits", Count(submits))
                .label(POOL_LABEL, self.slot)
                .label(TYPE_LABEL, answer)
                .try_push();
            metric!("pool_shares", work)
                .label(POOL_LABEL, self.slot)
                .label(TYPE_LABEL, answer)
                .try_push();
        }
        metric!("pool_difficulty", snapshot.difficulty)
            .label(POOL_LABEL, self.slot)
            .try_push();
        metric!("pool_reconnects", Count(u64::from(snapshot.reconnects)))
            .label(POOL_LABEL, self.slot)
            .try_push();
        metric!("pool_stale_solutions", Count(snapshot.solutions_stale))
            .label(POOL_LABEL, self.slot)
            .try_push();
        Some(snapshot)
    }

    /// Push the slot's counters every
    /// `PUSH_PERIOD`, forever. It runs
    /// beside the whole session, connect and backoff included, because a
    /// pool that never answers never reaches the session loop.
    ///
    /// It also records the counts of rejected shares and dropped jobs
    /// every `COUNT_EVENT_PERIOD`,
    /// and judges the stale solutions twice in each, see
    /// `CountsTold::record_stale`. The
    /// caller drops this future with each session, so `told` is the
    /// caller's and carries the period over a reconnect.
    pub async fn push_counters_periodically(&self, told: &mut CountsTold) -> ! {
        let mut ticker = Ticker::every(crate::metrics::PUSH_PERIOD);
        let pool = crate::state::pool_number(self.slot);
        loop {
            ticker.next().await;
            self.push_counters();
            if told.push_is_block_end()
                && let (Some(pool), Some(now)) = (pool, self.counters())
            {
                told.record_stale(pool, &now);
                if told.is_period_end() {
                    told.record(pool, &now);
                }
            }
        }
    }

    /// Publish a new `WorkAssignment` into this slot's cell.
    /// Latest-wins, and unconditional: whether it reaches the ASIC is
    /// the dispatcher's decision, not the session's.
    pub fn publish_work(&self, work: WorkAssignment) {
        self.session.work[self.slot].sender().send(work);
    }

    /// Empty this slot's work cell. Sessions call it on teardown so
    /// the dispatcher never re-dispatches a dead pool's last job.
    pub fn clear_work(&self) {
        self.session.work[self.slot].sender().clear();
    }

    /// Zero this slot's pool difficulty. Sessions call it on teardown,
    /// because a slot that no session backs has no target.
    pub fn clear_difficulty(&self) {
        if let Some(metrics) = crate::metrics::for_slot(self.slot) {
            metrics.set_difficulty(0);
        }
    }

    /// Wait for the next solution routed to this slot.
    pub async fn take_solution(&self) -> Solution {
        self.session.solutions[self.slot].receive().await
    }

    /// Try to take one solution without blocking. Returns `None` if
    /// the queue is empty.
    #[must_use]
    pub fn try_take_solution(&self) -> Option<Solution> {
        self.session.solutions[self.slot].try_receive().ok()
    }

    /// The dashboard renders the flag as the slot's `Alive` or `Dead`.
    pub fn set_alive(&self, alive: bool) {
        if let Some(metrics) = crate::metrics::for_slot(self.slot) {
            metrics.set_alive(alive);
        }
    }

    /// Increment this slot's reconnect counter on every call past the
    /// first, then push the counters: a connect that fails never reaches
    /// the session loop, and the reconnect count matters most for a pool
    /// that does not answer.
    pub fn record_reconnect_attempt(&self) {
        if let Some(metrics) = crate::metrics::for_slot(self.slot) {
            metrics.record_reconnect_attempt();
        }
        self.push_counters();
    }
}
