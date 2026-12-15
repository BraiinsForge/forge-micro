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

//! Integration layer between `mining-protocol` adapters and the
//! `AsicSession` ASIC abstraction.
//!
//! Owns the `JobRing<2>`, `WorkRing<8>`, the work generator, and
//! the visitor impl that drives both. Generic over `MiningClient`,
//! so V1 and V2 share the same integration code.
//!
//! How the two rings translate between the coordinate systems of the
//! pool and of the ASIC is the module doc of [`state`]. The picture of
//! the whole stack: `../../../docs/STRATUM_ARCHITECTURE.md`.
//!
//! # Usage
//!
//! A firmware holds one [`AsicSession`] in a `static`. The task of a
//! pool slot builds an adapter and a [`PoolConnector`], and runs one
//! session until it ends with an error. The chip side takes the work of a slot
//! from [`AsicSession::work_receiver`] and returns each solution through
//! [`AsicSession::submit_solution`].
//!
//! ```
//! use mining_protocol::MiningClient;
//! use stratum_client::{
//!     AsicSession, NoExtension, NtimeRoll, PoolConnector, SessionError, StratumState,
//!     run_stratum_session,
//! };
//!
//! static ASIC_SESSION: AsicSession = AsicSession::new();
//! const SLOT: usize = 0;
//!
//! async fn session<P, C>(connector: &mut P, client: &mut C) -> Result<(), SessionError>
//! where
//!     P: PoolConnector,
//!     C: MiningClient,
//! {
//!     let mut state = StratumState::new(SLOT);
//!     run_stratum_session(
//!         connector,
//!         client,
//!         ASIC_SESSION.pool_handle(SLOT),
//!         &mut state,
//!         NtimeRoll::Host.period_secs(),
//!         &mut NoExtension,
//!     )
//!     .await
//! }
//! ```

#![no_std]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

#[cfg(test)]
#[path = "tests/doubles.rs"]
mod tests_doubles;

pub mod asic_session;
pub mod connector;
pub mod extension;
pub mod job_ring;
pub mod metrics;
mod ntime;
pub mod outage;
pub mod run;
pub mod state;
pub mod work;
pub mod work_ring;

pub use asic_session::{AsicSession, PoolHandle, SOLUTION_QUEUE_DEPTH};
pub use connector::{
    ConnectError, PoolConnector, SOCKET_TIMEOUT, STRATUM_TCP_BUFFER_SIZE, SessionError,
    run_stratum_session,
};
pub use extension::{NoExtension, SessionExtension};
pub use job_ring::{JOB_RING_DEPTH, JobRing, JobSlot, JobSlotError};
pub use metrics::{CountsTold, PoolCounters, PoolCountersHandle};
pub use ntime::{NTIME_ROLL_PERIOD_SECS, NtimeRoll};
pub use outage::{
    LostCause, Outages, RECONNECT_DELAY, RefusalCause, SESSION_REJECTED_DELAY, SessionEnd,
};
pub use run::{NTIME_ROLL_MAX_SECS, run_stratum_client};
pub use state::StratumState;
pub use work::{MAX_EXTRANONCE_2, OutstandingWork, Solution, WorkAssignment};
pub use work_ring::{WORK_RING_DEPTH, WorkRing};

ubos_events::events! {
    pool_list_empty()                                      warn = "Pool list is empty",
    pool_reconnect_requested(pool: u8)                     info = "Pool {} asked for a reconnect",
    pool_shares_rejected(pool: u8, count: u32)             warn = "Pool {} rejected {} shares",
    pool_jobs_dropped(pool: u8, count: u32)                warn = "Pool {} sent {} jobs that were dropped",
    pool_stale_solutions(pool: u8, count: u32)             warn = "Pool {} had {} solutions dropped as stale",
    pool_connected(pool: u8)                               info = "Pool {} connected",
    pool_disconnected(pool: u8, cause: LostCause)         warn = "Pool {} disconnected: {}",
    pool_connect_failed(pool: u8, cause: LostCause)       warn = "Pool {} gave no session: {}",
    pool_session_refused(pool: u8, cause: RefusalCause)   warn = "Pool {} refused the session: {}",
}
