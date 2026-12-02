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

//! The event ring of a host test, so that the test of another crate reads
//! the events its code recorded.
//!
//! The functions are free because the ring is the one private static of
//! this crate.

extern crate std;

use std::boxed::Box;
use std::vec::Vec;

use crate::{EventRecord, RetainedRing};

/// How many records the ring holds, which is more than one test records.
const RECORDS: usize = 32;

/// Installs the event ring of this process. The caller runs in a process
/// of its own, because the ring is installed once.
pub fn install() {
    let ring = Box::leak(Box::new(RetainedRing::<RECORDS>::new()));
    crate::init(ring, || 0);
}

/// The events recorded after the record `after_seq`, oldest first. Zero
/// reads every event.
#[must_use]
pub fn records_after(after_seq: u32) -> Vec<EventRecord> {
    let mut records = [EventRecord::EMPTY; RECORDS];
    let count = crate::snapshot_after(&mut records, after_seq);
    records[..count].to_vec()
}

/// The codes of the events recorded after the record `after_seq`, oldest
/// first. Zero reads every event.
#[must_use]
pub fn codes_after(after_seq: u32) -> Vec<u32> {
    records_after(after_seq)
        .iter()
        .map(|record| record.code)
        .collect()
}
