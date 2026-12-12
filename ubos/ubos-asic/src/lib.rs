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

//! Pure chip-protocol library for the supported ASIC families.
//!
//! Reference for the hashboard driver: the chip support split across
//! `ubos-asic` (pure, sans-IO chip logic) and `ubos-mining` (the serial
//! I/O edge plus tuning policy). The Bitmain **BM1362 / BM1366 / BM1370**
//! family ships in the open `bm13xx` module behind a vendor-neutral seam;
//! the seam admits additional vendor drivers, which live in their own
//! crates depending on `ubos-asic` and are injected into the actor by the
//! consumer. Register bit layouts are documented separately in
//! [`bm13xx::registers`]; the crate root covers the architecture, [`chain`]
//! the vendor-neutral seam, and [`bm13xx`] the bring-up sequence and the
//! per-chip differences.
//!
//! # Crate responsibilities
//!
//! - **`ubos-asic`** — pure and unit-testable, owns no UART and performs no
//!   direct I/O. Holds the vendor-neutral seam (`ChipDriver` /
//!   `Transport`), the `ChipDescriptor` data, the `ChainTopology` that a
//!   driver takes, and the
//!   `bm13xx` module (the Bitmain register layouts, wire framing, and
//!   `Bm1362` / `Bm1366` / `Bm1370` recipes) implementing `ChipDriver` as
//!   `Bm13xxDriver`. Other vendor drivers implement the same `ChipDriver`
//!   from their own crates; the consumer injects one concrete driver.
//! - **`ubos-mining`** — owns `Chain`, which holds the UART of one chain
//!   and implements `Transport` over it, `chain::Handle`, which the miner
//!   commands a chain through, the miner that
//!   applies bring-up and synchronous tuner plans, and the work dispatch / share
//!   verification path.
//!
//! The dependency arrow is `ubos-mining → ubos-asic`. `ubos-asic` declares
//! `Transport`; `ubos-mining` implements it. This is the sans-IO rule: the
//! vendor driver frames and acts through a passed-in byte transport, so it
//! is testable against a mock transport, and the actor stays the single
//! I/O edge.
//!
//! This crate holds no global state: the serial actor in `ubos-mining`
//! owns the UART and all atomics.
//!
//! # Hardware model
//!
//! A hashboard is a chain of chips in series. Power is organized into
//! **voltage domains**: a domain is one series element on the rail, and a
//! domain may contain more than one chip wired in parallel.
//!
//! [`Bm13xxDriver::new`] takes the topology as a [`ChainTopology`]:
//!
//! | Field | Meaning |
//! |-------|---------|
//! | `num_chips` | total chips on the serial chain |
//! | `num_voltage_domains` | series voltage domains on the rail |
//!
//! `chips_per_domain = num_chips / num_voltage_domains`. The chips of one
//! domain are in parallel, and the domains are in series.
//!
//! `ubos-asic` holds no hashboard. The `HashboardDescriptor` of a board
//! gives its topology with `HashboardDescriptor::topology`. The descriptor
//! and the hashboard constants are in `ubos-machine`, and the rustdoc of
//! `ubos_machine::hashboard` describes them.
//!
//! Chip-internal voltage stacking inside a package is **not modeled** — it
//! is a chip implementation detail with no bearing on the driver. All
//! domain handling is driven by the chain topology above, uniformly across
//! every chip model.
//!
//! # Architecture: sans-IO layering
//!
//! The vendor-neutral seam in `ubos-asic` is `Transport` (byte I/O) +
//! `ChipDriver` (operations); see [`chain`]. The register-level seam
//! inside the Bitmain family is described on [`bm13xx`].
//!
//! ```text
//! ubos-asic  (sans-IO: no UART, no direct I/O)
//!   Transport trait            ← byte I/O seam; the consumer implements it
//!   ChipDriver trait          ← vendor operations (bring-up, work, results)
//!   ChipDescriptor             ← neutral per-chip facts the actor/tuner read
//!   bm13xx/                    ← Bitmain: registers, framing, ChipProtocol
//!       Bm13xxDriver             (bridges ChipProtocol onto Transport)
//!   (other vendor drivers implement ChipDriver from their own crates)
//! ubos-mining
//!   Chain (one per chain)      ← owns the UART and the reset pin of one
//!                                chain and the select loop; it is the Transport and runs the
//!                                concrete driver the consumer injects
//!   chain::Handle              ← the command queue and the counters of one
//!                                chain; the miner sends, the Chain receives
//!   Miner                      ← holds one chain::Handle per chain;
//!                                enumerates every chain and retries a
//!                                bad chip count
//!   tuner (policy)             ← returns plans without hardware access
//! ```
//!
//! # Verification
//!
//! This crate is pure and unit-tested in-crate: the vendor-neutral
//! seam under `src/tests/` and the Bitmain module under `src/bm13xx/tests/`;
//! every register has a `REG_NUM` and an encode/decode round-trip test, and
//! the bring-up recipes are guarded by `MockBus` op-sequence tests.

#![no_std]

#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;

pub mod bm13xx;
pub mod chain;
pub mod transport;

pub use bm13xx::{chip::Chip, driver::Bm13xxDriver};
pub use chain::{
    BIP320_VERSION_MASK, ChainSolution, ChainTopology, ChipDescriptor, ChipDriver, ChipError,
    JobVersion, MAX_INGEST_CHUNK, MAX_SOLUTIONS_PER_BATCH, PollBatch, PollProgress, ResultMode,
    ShareDifficulty, ShareTarget, SolutionBatch, VersionPartition, WorkJob, block_header,
    partition_version_mask, rolled_version, solution_hash,
};
pub use transport::{BaudRateError, Transport};
