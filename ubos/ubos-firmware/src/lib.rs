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

#![no_std]

//! Top-of-graph firmware assembly layer.
//!
//! Workspace dependency edges flow downward, so wiring that names all of
//! `ubos-config`, `ubos-thermal`, `ubos-mining`, `ubos-psu`,
//! `ubos-manager`, `ubos-api`, `ubos-net` and `stratum-client` cannot live
//! in the foundational crates without a cycle; it lives here.
//!
//! The crate owns the events that open the log of a boot. [`events::install`]
//! takes the `Boot` that the platform read and records `boot` with its
//! reset reason as the first record, then `previous_boot_panicked` or
//! `previous_boot_faulted` when a handler of the run before left a mark.
//! The install has no form without a `Boot`, so every boot of every board
//! starts with that record.
//!
//! It depends on hardware-coupled crates, so it does not host-build and
//! carries no unit tests. Anything worth testing stays in the subsystem
//! crates below.

mod boot;
pub mod events;
pub mod handles;
pub mod net;
pub mod serve;
pub mod stratum;
pub mod tasks;

pub use handles::{Handles, Runners};
pub use stratum::{MAX_POOLS, StratumShared, init_stratum, run_stratum_session};
/// Re-exported so a board names the protocol its sessions carry, or
/// `NoExtension`, without a direct `stratum-client` dependency.
pub use stratum_client::{NoExtension, SessionExtension};
/// The session a board allocates, named `AsicSession<POOL_SLOTS>`
/// without a direct `stratum-client` dependency. The alias fills in the
/// work receiver budget, one per chain up to the machine ceiling, so the
/// protocol crate never reads the hardware descriptor.
pub type AsicSession<const N: usize> =
    stratum_client::AsicSession<N, { ubos_mining::stats::MAX_CHAINS }>;
/// Re-exported for the same reason: `serve_all` names the merged
/// listener's port, buffer sizes and timeouts through this path.
pub use ubos_http::consts as http_consts;
/// Re-exported for the same reason: [`serve_all`](crate::serve_all) expands
/// to uses of all three, so a board serves both listeners without naming
/// `ubos-http` in its own manifest.
pub use ubos_http::{PrefixRouter, http_worker_task, serve_http_pool};
/// Re-exported so the metrics macros reach the scrape service through
/// `$crate`, and a board names only `ubos-firmware/metrics`.
#[cfg(feature = "metrics")]
#[doc(hidden)]
pub use ubos_prometheus;
