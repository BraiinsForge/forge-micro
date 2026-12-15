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

//! Tests for `Ring` push/snapshot behaviour and the global-ring pre-init
//! safety guarantees.

use crate::ring::Ring;
use crate::{
    EventRecord, RetainedHeader, RetainedRing, Severity, record, recorded, snapshot_after,
};

fn make_clock() -> fn() -> u64 {
    fn clock() -> u64 {
        0
    }
    clock
}

fn make_ring(capacity: usize) -> Ring {
    let header: &'static mut RetainedHeader = Box::leak(Box::new(RetainedHeader::FRESH));
    let entries: &'static mut [EventRecord] =
        Box::leak(vec![EventRecord::EMPTY; capacity].into_boxed_slice());
    Ring::new(header, entries, make_clock())
}

#[test]
fn ring_push_and_snapshot_basic() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);
    ring.push(2, Severity::Warn, &[]);

    let mut out = [EventRecord::EMPTY; 4];
    let count = ring.snapshot_after(&mut out, 0);
    assert_eq!(count, 2);
    assert_eq!(out[0].code, 1);
    assert_eq!(out[0].seq, 1);
    assert_eq!(out[1].code, 2);
    assert_eq!(out[1].seq, 2);
}

#[test]
fn ring_wrap_keeps_last_cap_records() {
    const CAPACITY: usize = 4;
    let mut ring = make_ring(CAPACITY);

    for code in 0u32..7 {
        ring.push(code, Severity::Info, &[]);
    }

    let mut out = [EventRecord::EMPTY; CAPACITY];
    let count = ring.snapshot_after(&mut out, 0);
    assert_eq!(count, CAPACITY);

    for (index, expected_code) in (3u32..7).enumerate() {
        assert_eq!(
            out[index].code, expected_code,
            "slot {index}: expected code {expected_code}, got {}",
            out[index].code
        );
        assert_eq!(
            out[index].seq,
            expected_code + 1,
            "slot {index}: expected seq {}",
            expected_code + 1
        );
    }
}

#[test]
fn ring_snapshot_oldest_first() {
    const CAPACITY: usize = 3;
    let mut ring = make_ring(CAPACITY);
    ring.push(10, Severity::Info, &[]);
    ring.push(20, Severity::Warn, &[]);
    ring.push(30, Severity::Error, &[]);
    // Ring is now exactly full; next push will overwrite slot 0.
    ring.push(40, Severity::Info, &[]);

    let mut out = [EventRecord::EMPTY; CAPACITY];
    let count = ring.snapshot_after(&mut out, 0);
    assert_eq!(count, CAPACITY);
    assert_eq!(out[0].code, 20);
    assert_eq!(out[1].code, 30);
    assert_eq!(out[2].code, 40);
}

#[test]
fn ring_snapshot_after_filters_by_seq() {
    let mut ring = make_ring(8);
    for code in 1u32..=5 {
        ring.push(code, Severity::Info, &[]);
    }
    let mut out = [EventRecord::EMPTY; 8];
    let count = ring.snapshot_after(&mut out, 2);
    assert_eq!(count, 3);
    assert_eq!(out[0].seq, 3);
    assert_eq!(out[1].seq, 4);
    assert_eq!(out[2].seq, 5);
    assert_eq!(ring.snapshot_after(&mut out, 5), 0);
    assert_eq!(ring.latest_seq(), 5);
}

#[test]
fn ring_snapshot_after_streams_in_batches() {
    let mut ring = make_ring(16);
    for code in 1u32..=10 {
        ring.push(code, Severity::Info, &[]);
    }
    // Drain the whole ring two records at a time using a seq cursor, the
    // pattern the HTTP handler uses to avoid a large buffer.
    let latest = ring.latest_seq();
    let mut cursor = 0u32;
    let mut seen = Vec::new();
    while cursor < latest {
        let mut batch = [EventRecord::EMPTY; 2];
        let count = ring.snapshot_after(&mut batch, cursor);
        if count == 0 {
            break;
        }
        for record in &batch[..count] {
            seen.push(record.seq);
            cursor = record.seq;
        }
    }
    assert_eq!(seen, (1u32..=10).collect::<Vec<_>>());
}

#[test]
fn ring_snapshot_after_on_wrapped_ring() {
    // Overfill a capacity-4 ring with 7 pushes so it wraps: only seq 4..=7
    // remain live, with the oldest at head. snapshot_after must walk from the
    // wrapped oldest, not index 0.
    const CAPACITY: usize = 4;
    let mut ring = make_ring(CAPACITY);
    for code in 1u32..=7 {
        ring.push(code, Severity::Info, &[]);
    }
    let mut out = [EventRecord::EMPTY; CAPACITY];
    let count = ring.snapshot_after(&mut out, 5);
    assert_eq!(count, 2);
    assert_eq!(out[0].seq, 6);
    assert_eq!(out[1].seq, 7);
    let count = ring.snapshot_after(&mut out, 2);
    assert_eq!(count, CAPACITY);
    assert_eq!(out[0].seq, 4);
    assert_eq!(out[3].seq, 7);
}

#[test]
fn ring_snapshot_after_streams_in_batches_on_wrapped_ring() {
    // Drain a wrapped ring with a seq cursor, the HTTP handler's pattern. Only
    // the last CAPACITY records survive the wrap, so the stream starts at 7.
    const CAPACITY: usize = 4;
    let mut ring = make_ring(CAPACITY);
    for code in 1u32..=10 {
        ring.push(code, Severity::Info, &[]);
    }
    let latest = ring.latest_seq();
    let mut cursor = 0u32;
    let mut seen = Vec::new();
    while cursor < latest {
        let mut batch = [EventRecord::EMPTY; 2];
        let count = ring.snapshot_after(&mut batch, cursor);
        if count == 0 {
            break;
        }
        for record in &batch[..count] {
            seen.push(record.seq);
            cursor = record.seq;
        }
    }
    assert_eq!(seen, (7u32..=10).collect::<Vec<_>>());
}

/// The codes that one read after `cursor` copies, and the cursor past
/// them.
fn read_codes(ring: &Ring, cursor: u32) -> (Vec<u32>, u32) {
    let mut out = [EventRecord::EMPTY; 8];
    let (count, cursor) = ring.read_after(&mut out, cursor);
    (
        out[..count].iter().map(|record| record.code).collect(),
        cursor,
    )
}

#[test]
fn read_after_moves_the_cursor_past_the_records_it_copies() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);
    ring.push(2, Severity::Info, &[]);

    assert_eq!(read_codes(&ring, 0), (vec![1, 2], 2));
    assert_eq!(read_codes(&ring, 1), (vec![2], 2));
    assert_eq!(read_codes(&ring, 2), (vec![], 2));
}

#[test]
fn read_after_takes_as_many_records_as_the_buffer_holds() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);
    ring.push(2, Severity::Info, &[]);

    let mut one = [EventRecord::EMPTY; 1];
    assert_eq!(ring.read_after(&mut one, 0), (1, 1));
    assert_eq!(one[0].code, 1);
}

#[test]
fn read_after_a_cursor_that_the_ring_passed_starts_at_the_oldest_record() {
    let mut ring = make_ring(4);
    for code in 1..=6 {
        ring.push(code, Severity::Info, &[]);
    }

    assert_eq!(read_codes(&ring, 0), (vec![3, 4, 5, 6], 6));
}

#[test]
fn read_after_a_cursor_ahead_of_the_ring_moves_to_the_newest_record() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);

    assert_eq!(read_codes(&ring, u32::MAX), (vec![], 1));
}

#[test]
fn header_is_valid_only_for_matching_build_and_ranges() {
    let mut header = RetainedHeader::FRESH;
    assert!(header.is_valid(8));
    header.set_head_len(3, 3);
    assert!(header.is_valid(8));

    let mut bad_magic = RetainedHeader::FRESH;
    bad_magic.magic = 0;
    assert!(!bad_magic.is_valid(8));

    let mut bad_layout = RetainedHeader::FRESH;
    bad_layout.layout = 999;
    assert!(!bad_layout.is_valid(8));

    let mut head_oob = RetainedHeader::FRESH;
    head_oob.set_head_len(8, 0);
    assert!(!head_oob.is_valid(8));

    let mut len_oob = RetainedHeader::FRESH;
    len_oob.set_head_len(0, 9);
    assert!(!len_oob.is_valid(8));
}

#[test]
fn retained_ring_adopts_a_valid_prior_session() {
    // A backing that survived a warm reset: valid header plus prior entries.
    let backing: &'static mut RetainedRing<8> = Box::leak(Box::new(RetainedRing::new()));
    backing.reset();
    for code in 1u32..=3 {
        backing.entries[(code - 1) as usize] = EventRecord {
            seq: code,
            ts: 0,
            code,
            severity: 0,
            args: [0u8; 11],
        };
    }
    backing.header.seq = 3;
    backing.header.set_head_len(3, 3);
    // init would see a valid header and adopt rather than reset.
    assert!(backing.header.is_valid(8));

    let RetainedRing { header, entries } = backing;
    let entries: &'static mut [EventRecord] = entries;
    let ring = Ring::new(header, entries, make_clock());
    let mut out = [EventRecord::EMPTY; 8];
    assert_eq!(ring.snapshot_after(&mut out, 0), 3);
    assert_eq!(out[0].seq, 1);
    assert_eq!(out[2].seq, 3);
    assert_eq!(ring.latest_seq(), 3);
}

#[test]
fn read_after_a_seq_that_no_record_took_moves_past_it() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);
    // A reset in a push leaves the `seq` of a record that the ring
    // does not hold.
    ring.header.seq = 2;

    assert_eq!(read_codes(&ring, 1), (vec![], 2));
}

#[test]
fn read_after_a_ring_that_a_reset_tore_moves_past_its_newest_record() {
    const CAPACITY: usize = 4;
    let mut ring = make_ring(CAPACITY);
    for code in 1..=4 {
        ring.push(code, Severity::Info, &[]);
    }
    // A reset in the next push wrote the record and not the new head.
    ring.header.seq = 5;
    ring.entries[0].seq = 5;
    ring.entries[0].code = 5;

    assert_eq!(read_codes(&ring, 1), (vec![5, 2, 3, 4], 5));
    assert_eq!(read_codes(&ring, 5), (vec![], 5));
}

#[test]
fn read_after_into_no_room_keeps_the_cursor() {
    let mut ring = make_ring(4);
    ring.push(1, Severity::Info, &[]);

    assert_eq!(ring.read_after(&mut [], 0), (0, 0));
}

#[test]
fn a_view_keeps_where_the_boot_before_ended() {
    const KEPT: u32 = 3;
    let header: &'static mut RetainedHeader = Box::leak(Box::new(RetainedHeader::FRESH));
    header.seq = KEPT;
    header.set_head_len(KEPT as usize, KEPT as usize);
    let entries: &'static mut [EventRecord] =
        Box::leak(vec![EventRecord::EMPTY; 8].into_boxed_slice());
    for (entry, seq) in entries.iter_mut().zip(1..=KEPT) {
        entry.seq = seq;
        entry.code = seq;
    }
    let mut ring = Ring::new(header, entries, make_clock());
    ring.push(7, Severity::Info, &[]);

    assert_eq!(read_codes(&ring, 0).0, [1, 2, 3, 7]);
    assert_eq!(read_codes(&ring, ring.before_boot).0, [7]);
}

#[test]
fn retained_ring_resets_garbage() {
    // Cold-boot-style garbage: nonzero indices but no valid magic.
    let backing: &'static mut RetainedRing<8> = Box::leak(Box::new(RetainedRing::new()));
    backing.header.seq = 999;
    backing.header.set_head_len(5, 5);
    assert!(!backing.header.is_valid(8));

    backing.reset();
    assert!(backing.header.is_valid(8));
    assert_eq!(backing.header.len(), 0);
    assert_eq!(backing.header.seq, 0);
}

#[test]
fn ring_zero_capacity_is_safe() {
    let mut ring = make_ring(0);
    ring.push(1, Severity::Info, &[]);
    let mut out = [EventRecord::EMPTY; 4];
    assert_eq!(ring.snapshot_after(&mut out, 0), 0);
}

#[test]
fn pre_init_record_does_not_panic() {
    // The tests share the global RING, and none of them installs it. A
    // test that installs it runs in a process of its own, or the tests
    // here that read the global fail.
    record(crate::const_fnv1a("test_event"), Severity::Info, &[]);
}

#[test]
fn pre_init_snapshot_returns_zero() {
    // See `pre_init_record_does_not_panic`.
    let mut out = [EventRecord::EMPTY; 4];
    assert_eq!(snapshot_after(&mut out, 0), 0);
}

#[test]
fn recorded_counts_the_records_that_the_ring_overwrote() {
    const CAPACITY: usize = 4;
    const INFO: u32 = 5;
    const WARN: u32 = 3;
    const ERROR: u32 = 2;
    let mut ring = make_ring(CAPACITY);
    for _ in 0..INFO {
        ring.push(1, Severity::Info, &[]);
    }
    for _ in 0..WARN {
        ring.push(2, Severity::Warn, &[]);
    }
    for _ in 0..ERROR {
        ring.push(3, Severity::Error, &[]);
    }

    assert_eq!(ring.recorded(Severity::Info), INFO);
    assert_eq!(ring.recorded(Severity::Warn), WARN);
    assert_eq!(ring.recorded(Severity::Error), ERROR);
}

#[test]
fn recorded_starts_at_zero_over_a_header_that_holds_records() {
    const KEPT: u32 = 3;
    let mut ring = make_ring(8);
    ring.header.seq = KEPT;
    ring.header.set_head_len(KEPT as usize, KEPT as usize);

    for severity in Severity::ALL {
        assert_eq!(ring.recorded(severity), 0);
    }

    ring.push(1, Severity::Warn, &[]);
    assert_eq!(ring.latest_seq(), KEPT + 1);
    assert_eq!(ring.recorded(Severity::Warn), 1);
    assert_eq!(ring.recorded(Severity::Info), 0);
}

#[test]
fn recorded_is_zero_before_init() {
    // See `pre_init_record_does_not_panic`: a record here has no ring
    // to count in.
    record(crate::const_fnv1a("test_event"), Severity::Error, &[]);
    for severity in Severity::ALL {
        assert_eq!(recorded(severity), 0);
    }
}
