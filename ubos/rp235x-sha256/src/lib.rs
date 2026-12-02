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

//! Hardware SHA-256 driver for the RP2350 on-chip accelerator.
//!
//! The peripheral processes 512-bit blocks: write 16 little-endian u32
//! words to WDATA, then SUM0..SUM7 hold the running digest, and a
//! multi-block message keeps writing without re-asserting START. The
//! polled overhead is roughly 1 microsecond per double-hash at 150 MHz,
//! negligible for share-rate rehash workloads.

#![no_std]

mod sha256d;

pub use sha256d::HardwareSha256d;
