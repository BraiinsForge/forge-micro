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

//! A reader of the event ring that keeps its place and can wait for the
//! next record.
//!
//! A task that sends each event somewhere holds one [`Reader`]. The
//! reader owns the cursor, so the task reads each record once, and
//! [`Reader::wait`] parks the task until [`record`](crate::record)
//! writes a record.

use core::future::poll_fn;

use crate::{EventRecord, ring};

#[cfg(test)]
#[path = "tests/reader.rs"]
mod tests;

/// One place in the event ring, which moves past each record that it
/// reads.
#[derive(Debug)]
pub struct Reader {
    /// The `seq` of the newest record that the reader is past.
    cursor: u32,
}

impl Reader {
    /// The tasks that can wait at once. One more task wakes the others
    /// each time it registers, so the tasks then poll with no pause.
    pub const WAITERS: usize = ring::WAITERS;

    /// A reader that is past the record `seq` and each one before it.
    /// Zero reads every record of the ring.
    #[must_use]
    pub const fn after(seq: u32) -> Self {
        Self { cursor: seq }
    }

    /// A reader that is past each record of the boot before, which a
    /// ring that survived a warm reset holds. The ring knows that place
    /// from [`init`](crate::init) on, so the reader is made after it.
    #[must_use]
    pub fn of_this_boot() -> Self {
        Self::after(ring::before_boot())
    }

    /// Copies the records after this place into `out`, oldest first,
    /// and moves past them, returning their count. A ring that wrote
    /// over records after this place gives the oldest that is left.
    pub fn read(&mut self, out: &mut [EventRecord]) -> usize {
        let (count, cursor) = ring::read_after(out, self.cursor);
        self.cursor = cursor;
        count
    }

    /// Waits until the ring holds a record after this place, as one of
    /// [`Self::WAITERS`] tasks at most.
    pub async fn wait(&self) {
        poll_fn(|context| ring::poll_after(self.cursor, context)).await;
    }
}
