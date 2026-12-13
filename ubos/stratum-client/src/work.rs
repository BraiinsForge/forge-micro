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

//! `WorkAssignment` and `Solution` — the stratum↔mining contract.
//!
//! `WorkAssignment` carries one concrete header to the mining actor after
//! extranonce2 has been folded into the merkle root. The actor maps it to a
//! bounded hardware `work_id`, then restores `assignment_id` on the returned
//! `Solution` so the stratum session can recover its submit context.

use mining_protocol::JobId;
pub use mining_protocol::MAX_EXTRANONCE_2;

/// Work pushed from the host to the ASIC for one round of hashing.
///
/// All hash-shaped fields are in canonical block-header byte order
/// — direct memcpy into the corresponding `[u8; 80]` header slots.
/// `extranonce_2` is intentionally absent: it has already been
/// folded into `merkle_root` before the assignment is published.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WorkAssignment {
    /// Stratum-session correlation token. The mining actor restores it
    /// after resolving the hardware `work_id`, allowing the session to find
    /// the matching per-share state in its `WorkRing`.
    pub assignment_id: u32,
    /// Hash of the previous block: header bytes 4 to 35.
    pub prev_hash: [u8; 32],
    /// Merkle root with `extranonce_2` folded in: header bytes 36 to 67.
    pub merkle_root: [u8; 32],
    /// Share target of the pool, as a 256-bit little-endian integer.
    pub target: [u8; 32],
    /// Block version before the chip rolls a bit of `version_mask`.
    pub version: u32,
    /// Compact network target of the block.
    pub nbits: u32,
    /// Header time in seconds of the Unix epoch: the base of the
    /// pool plus the offset the host rolled.
    pub ntime: u32,
    /// The version-rolling mask the pool granted for this work; bits
    /// inside it may be varied by the chip, zero means the version
    /// must be used as given.
    pub version_mask: u32,
}

/// Found nonce returned from the ASIC.
#[derive(Clone, Copy)]
pub struct Solution {
    /// The `assignment_id` of the [`WorkAssignment`] that the chip solved.
    pub assignment_id: u32,
    /// Header nonce that the chip reported.
    pub nonce: u32,
    /// Header time the chip hashed, which differs from the
    /// assignment when the chip rolls ntime.
    pub ntime: u32,
    /// The rolled bits of the header version, inside the
    /// `version_mask` of the assignment.
    pub version_bits: u32,
}

/// Per-share context the host needs to construct a `Share` for the
/// pool, recovered from the `WorkRing` on solution lookup. `ntime`
/// and `version_bits` aren't kept here — the ASIC echoes whichever
/// values it actually used directly in the `Solution`.
#[derive(Clone)]
pub struct OutstandingWork {
    /// The `assignment_id` of the [`WorkAssignment`] this context
    /// belongs to.
    pub assignment_id: u32,
    /// The pool job the assignment was built from, which the share
    /// names on submit.
    pub job_id: JobId,
    /// The `extranonce_2` bytes folded into the merkle root of the
    /// assignment.
    pub extranonce_2: heapless::Vec<u8, MAX_EXTRANONCE_2>,
}
