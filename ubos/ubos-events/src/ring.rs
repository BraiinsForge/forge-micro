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

use core::cell::RefCell;
use core::task::{Context, Poll};

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::waitqueue::MultiWakerRegistration;

use crate::counts::{self, Counts};
use crate::record::encode_args;
use crate::{Arg, EventRecord, Severity};

#[cfg(test)]
#[path = "tests/ring.rs"]
mod tests;

/// Sentinel marking a header written by this firmware. A mismatch means an
/// uninitialised cold boot or garbage, so the boot path starts fresh.
const MAGIC: u32 = 0x5542_4556;

/// Binary-layout stamp. Bump when [`RetainedHeader`] or [`EventRecord`] changes
/// shape so a post-OTA build never adopts a stale-layout ring.
const LAYOUT_VERSION: u32 = 1;

/// The ring's mutable header, kept beside the entries in retained RAM so the
/// write position and sequence survive a warm reset.
///
/// `head` and `len` share one `packed` word so the boot path can never observe
/// a torn pair: a reset can land between two stores but not mid-store, and the
/// push path updates `packed` in a single write after the entry is in place.
#[repr(C)]
pub struct RetainedHeader {
    magic: u32,
    layout: u32,
    seq: u32,
    packed: u32,
}

impl RetainedHeader {
    /// A valid empty header, the state a fresh or reset ring starts from.
    const FRESH: RetainedHeader = RetainedHeader {
        magic: MAGIC,
        layout: LAYOUT_VERSION,
        seq: 0,
        packed: 0,
    };

    const fn head(&self) -> usize {
        (self.packed & 0xFFFF) as usize
    }

    const fn len(&self) -> usize {
        (self.packed >> 16) as usize
    }

    fn set_head_len(&mut self, head: usize, len: usize) {
        // head and len are bounded by the ring capacity, at most 65535, so
        // the casts to u32 cannot lose data.
        #[allow(clippy::cast_possible_truncation)]
        let packed = ((len as u32) << 16) | (head as u32 & 0xFFFF);
        self.packed = packed;
    }

    /// True when this header was written by a matching-layout build and its
    /// indices fit the backing of `capacity` entries.
    fn is_valid(&self, capacity: usize) -> bool {
        self.magic == MAGIC
            && self.layout == LAYOUT_VERSION
            && self.len() <= capacity
            && self.head() < capacity
    }
}

/// Firmware-owned ring backing: the header plus a fixed entry array. Placed
/// in retained RAM on boards that support it, as firmware's
/// `EVENT_LOG_BACKING` statics do, so the ring survives warm resets; plain
/// RAM elsewhere.
#[repr(C)]
pub struct RetainedRing<const N: usize> {
    header: RetainedHeader,
    entries: [EventRecord; N],
}

impl<const N: usize> RetainedRing<N> {
    /// Compile-time bound: head and len each pack into 16 bits of the header
    /// word, so the capacity must be non-zero and fit in 16 bits. Referenced
    /// from `new` so every backing forces the check at monomorphisation.
    const CAPACITY_VALID: () = assert!(
        N > 0 && N <= 0xFFFF,
        "RetainedRing capacity must be 1..=65535"
    );

    /// All-zero backing, matching cold-boot retained RAM and a freshly
    /// zeroed volatile static. The zero header has `magic == 0`, so the
    /// boot path treats it as invalid and resets it.
    #[must_use]
    pub const fn new() -> Self {
        let () = Self::CAPACITY_VALID;
        Self {
            header: RetainedHeader {
                magic: 0,
                layout: 0,
                seq: 0,
                packed: 0,
            },
            entries: [EventRecord::EMPTY; N],
        }
    }

    /// Discards any prior contents and starts an empty, valid ring.
    ///
    /// Only the header is rewritten; stale entry bytes are left in place
    /// because every read gates on the validated `len`, so no caller can
    /// observe an entry past the live region.
    fn reset(&mut self) {
        self.header = RetainedHeader::FRESH;
    }
}

impl<const N: usize> Default for RetainedRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Operating view over a [`RetainedRing`]: borrows the retained header and
/// entries plus the volatile clock and counts.
///
/// Factored out of the global so its logic can be exercised in host unit tests
/// without touching the global `RING` state. `head`/`len`/`seq` live in the
/// borrowed header, so a ring rebuilt over retained memory after a warm reset
/// resumes where it left off.
pub(crate) struct Ring {
    /// Retained header carrying the write position and sequence.
    header: &'static mut RetainedHeader,
    /// Retained entry storage owned by firmware.
    entries: &'static mut [EventRecord],
    /// Clock returning seconds since boot or Unix epoch. Matches
    /// `ubos_net::wall_clock_secs`, so firmware passes it directly.
    clock: fn() -> u64,
    /// The records of each severity that this view wrote.
    recorded: Counts,
    /// The `seq` of the newest record that the header held when this view
    /// began, so each record after it is of this boot.
    before_boot: u32,
}

impl Ring {
    /// A view that has written no record yet, over a header that can hold
    /// the records of an earlier boot.
    pub(crate) fn new(
        header: &'static mut RetainedHeader,
        entries: &'static mut [EventRecord],
        clock: fn() -> u64,
    ) -> Self {
        let before_boot = header.seq;
        Self {
            header,
            entries,
            clock,
            recorded: Counts::new(),
            before_boot,
        }
    }

    /// Pushes a new event into the ring, overwriting the oldest on overflow,
    /// and returns the records of `severity` that this view has now written.
    /// A ring with no entries writes nothing and returns `None`.
    pub(crate) fn push(&mut self, code: u32, severity: Severity, args: &[Arg]) -> Option<u32> {
        let capacity = self.entries.len();
        if capacity == 0 {
            return None;
        }
        let head = self.header.head();
        let len = self.header.len();
        // Wrapping is intentional: once every ~4 billion events the seq
        // returns to a small value, and a streaming client whose cursor sat
        // near u32::MAX sees a backward jump and must reset its cursor. At
        // device event rates this wrap is never reached in practice.
        self.header.seq = self.header.seq.wrapping_add(1);
        // Unix seconds fit in u32 until 2106; truncating the wall clock is intended.
        #[allow(clippy::cast_possible_truncation)]
        let ts = (self.clock)() as u32;
        let payload = encode_args(args);

        self.entries[head] = EventRecord {
            seq: self.header.seq,
            ts,
            code,
            severity: severity as u8,
            args: payload,
        };

        // Publish the new position last, in one store, so a reset before this
        // point only drops the in-flight entry rather than corrupting the ring.
        let new_head = (head + 1) % capacity;
        let new_len = if len < capacity { len + 1 } else { len };
        self.header.set_head_len(new_head, new_len);

        Some(self.recorded.add(severity))
    }

    /// The records of `severity` that this view wrote.
    pub(crate) fn recorded(&self, severity: Severity) -> u32 {
        self.recorded.get(severity)
    }

    /// Copies live records with `seq` greater than `after_seq` into `out`,
    /// oldest-first, returning the count copied.
    ///
    /// Records carry monotonically increasing sequence numbers, so callers
    /// stream the whole ring without a large buffer by passing the highest
    /// `seq` they have seen as `after_seq` on each call.
    pub(crate) fn snapshot_after(&self, out: &mut [EventRecord], after_seq: u32) -> usize {
        let capacity = self.entries.len();
        let len = self.header.len();
        if capacity == 0 || len == 0 {
            return 0;
        }
        let oldest = if len < capacity {
            0
        } else {
            self.header.head()
        };
        let mut written = 0;
        let mut index = 0;
        while index < len && written < out.len() {
            let record = self.entries[(oldest + index) % capacity];
            if record.seq > after_seq {
                out[written] = record;
                written += 1;
            }
            index += 1;
        }
        written
    }

    /// Copies the records after `cursor` into `out` as
    /// [`Self::snapshot_after`] does, returning their count and the cursor
    /// that is past them. A cursor that no record is after moves to the
    /// newest `seq`, which is the cursor that [`poll_after`] parks on.
    pub(crate) fn read_after(&self, out: &mut [EventRecord], cursor: u32) -> (usize, u32) {
        let count = self.snapshot_after(out, cursor);
        // The greatest `seq` and not the last, because a reset in a push
        // to a full ring leaves the newest record in the oldest place.
        if let Some(newest) = out[..count].iter().map(|record| record.seq).max() {
            return (count, newest);
        }
        // A buffer with no room copies nothing of the records that wait.
        if out.is_empty() {
            return (0, cursor);
        }
        (0, self.latest_seq())
    }

    /// Returns the sequence number of the most recently recorded event, or
    /// zero when the ring is empty.
    pub(crate) fn latest_seq(&self) -> u32 {
        self.header.seq
    }
}

/// Global ring guarded by a critical-section blocking mutex.
///
/// `RefCell` gives interior mutability because `blocking_mutex::Mutex` only
/// yields `&T` inside the closure, and accessing it only inside the
/// critical section is what rules out a concurrent borrow, both within one
/// core and across cores.
static RING: Mutex<CriticalSectionRawMutex, RefCell<Option<Ring>>> = Mutex::new(RefCell::new(None));

/// See [`Reader::WAITERS`](crate::Reader::WAITERS).
pub(crate) const WAITERS: usize = 2;

/// The tasks that wait for a record. The list holds wakers alone, because
/// the ring holds the `seq` that a task waits for, and its mutex is a
/// critical section, because an interrupt handler can record an event.
static WAITING: Mutex<CriticalSectionRawMutex, RefCell<MultiWakerRegistration<WAITERS>>> =
    Mutex::new(RefCell::new(MultiWakerRegistration::new()));

/// Initialises the event ring from a firmware-owned [`RetainedRing`] and clock.
///
/// Must be called once at boot, before any task is spawned, so that
/// subsequent calls to [`record`] have a ring to write into.
///
/// If `ring` holds a valid header from a prior session on this build, with
/// matching `magic`/`layout` and in-range indices, it is adopted, so events
/// that preceded a warm reset are kept; otherwise it is reset to empty. On
/// boards whose backing is plain RAM the header is zeroed every boot, so
/// this always resets.
pub fn init<const N: usize>(ring: &'static mut RetainedRing<N>, clock: fn() -> u64) {
    if !ring.header.is_valid(N) {
        ring.reset();
    }
    let RetainedRing { header, entries } = ring;
    let entries: &'static mut [EventRecord] = entries;
    RING.lock(|cell| {
        let mut slot = cell.borrow_mut();
        // Install once. A stray second call keeps the first ring rather than
        // overwriting the global with a second borrow of the backing, so a
        // double init cannot corrupt the live state.
        if slot.is_none() {
            *slot = Some(Ring::new(header, entries, clock));
        }
    });
}

/// Records an event into the global ring.
///
/// No-op if [`init`] has not been called. Never blocks, allocates, or
/// writes flash, so it is safe to call from any task or interrupt handler.
pub fn record(code: u32, severity: Severity, args: &[Arg]) {
    let count = RING.lock(|cell| {
        cell.borrow_mut()
            .as_mut()
            .and_then(|ring| ring.push(code, severity, args))
    });
    if let Some(count) = count {
        WAITING.lock(|waiting| waiting.borrow_mut().wake());
        counts::publish(severity, count);
    }
}

/// Copies live records with `seq` greater than `after_seq` into `out`,
/// oldest-first, returning the count copied. Zero before [`init`] or when no
/// record is newer than `after_seq`.
pub fn snapshot_after(out: &mut [EventRecord], after_seq: u32) -> usize {
    RING.lock(|cell| {
        cell.borrow()
            .as_ref()
            .map_or(0, |ring| ring.snapshot_after(out, after_seq))
    })
}

/// Copies the records after `cursor` into `out` as [`snapshot_after`] does,
/// returning their count and the cursor that is past them. Zero and the
/// same cursor before [`init`], so a reader keeps its place.
pub(crate) fn read_after(out: &mut [EventRecord], cursor: u32) -> (usize, u32) {
    RING.lock(|cell| {
        cell.borrow()
            .as_ref()
            .map_or((0, cursor), |ring| ring.read_after(out, cursor))
    })
}

/// The `seq` of the newest record of the boot before, which is zero for a
/// ring that kept none and before [`init`].
pub(crate) fn before_boot() -> u32 {
    RING.lock(|cell| cell.borrow().as_ref().map_or(0, |ring| ring.before_boot))
}

/// Ready when the newest record is not the record `cursor`, and else
/// leaves the waker of `context` for [`record`] to wake. Pending before
/// [`init`], because a read then moves no cursor.
pub(crate) fn poll_after(cursor: u32, context: &mut Context<'_>) -> Poll<()> {
    // The waker is in place before the read of the ring, so a record
    // between the two still wakes the task.
    WAITING.lock(|waiting| waiting.borrow_mut().register(context.waker()));
    let newest = RING.lock(|cell| cell.borrow().as_ref().map(Ring::latest_seq));
    if newest.is_some_and(|newest| newest != cursor) {
        Poll::Ready(())
    } else {
        Poll::Pending
    }
}

/// Returns the highest sequence number recorded so far, or zero before
/// [`init`] or when the ring is empty. Used to bound a streamed read to the
/// records that existed when the read began.
#[must_use]
pub fn latest_seq() -> u32 {
    RING.lock(|cell| cell.borrow().as_ref().map_or(0, Ring::latest_seq))
}

/// The records of `severity` that this boot wrote. Zero before [`init`].
#[must_use]
pub fn recorded(severity: Severity) -> u32 {
    RING.lock(|cell| {
        cell.borrow()
            .as_ref()
            .map_or(0, |ring| ring.recorded(severity))
    })
}
