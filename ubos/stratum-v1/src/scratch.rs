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

//! Typed binary-derivation slots.
//!
//! V1's wire form is hex-ASCII; the visitor wants binary. Each
//! `accept()` call hex-decodes the borrowed wire fields into this
//! struct and hands the visitor borrowed slices that point in here.
//! Fields are overwritten, not cleared, at the start of every notify
//! dispatch.

/// Maximum bytes for `coinbase_1` / `coinbase_2` after hex decode. A
/// production Ocean notify's `coinb2` has reached 667 bytes; this
/// bound gives headroom above that, and the 4096-byte wire buffer
/// still caps the whole notify line.
pub const MAX_COINBASE_PART: usize = 1024;

/// Maximum merkle path length supported by V1 today.
pub const MAX_MERKLE_BRANCHES: usize = 16;

/// Maximum bytes for `extranonce_1` after hex decode.
pub const MAX_EXTRANONCE_1: usize = 8;

/// Storage for the binary form of one notify. Slices in
/// `MiningJob<'_>::merkle::Prepared` and the `prev_hash` field point
/// in here for the duration of the visitor call.
pub struct DecodeScratch {
    pub(crate) prev_hash: [u8; 32],
    pub(crate) coinbase_1: [u8; MAX_COINBASE_PART],
    pub(crate) coinbase_1_len: usize,
    pub(crate) coinbase_2: [u8; MAX_COINBASE_PART],
    pub(crate) coinbase_2_len: usize,
    pub(crate) branches: [[u8; 32]; MAX_MERKLE_BRANCHES],
    pub(crate) branch_count: usize,
}

impl DecodeScratch {
    /// Makes a scratch with each slot zeroed and each length at zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            prev_hash: [0; 32],
            coinbase_1: [0; MAX_COINBASE_PART],
            coinbase_1_len: 0,
            coinbase_2: [0; MAX_COINBASE_PART],
            coinbase_2_len: 0,
            branches: [[0; 32]; MAX_MERKLE_BRANCHES],
            branch_count: 0,
        }
    }
}

impl Default for DecodeScratch {
    fn default() -> Self {
        Self::new()
    }
}
