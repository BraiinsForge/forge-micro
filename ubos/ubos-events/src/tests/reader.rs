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

//! Tests of the reader of the global ring. Each runs in a process of
//! its own, because the ring is installed once. The tests of the cursor
//! are those of `Ring::read_after`.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use rusty_fork::rusty_fork_test;

use super::Reader;
use crate::{EventRecord, RetainedRing, Severity, record};

const CAPACITY: usize = 4;

fn install() {
    crate::init(Box::leak(Box::new(RetainedRing::<CAPACITY>::new())), || 0);
}

fn codes(reader: &mut Reader) -> Vec<u32> {
    let mut out = [EventRecord::EMPTY; CAPACITY];
    let count = reader.read(&mut out);
    out[..count].iter().map(|record| record.code).collect()
}

#[derive(Default)]
struct Wakes(AtomicU32);

impl Wake for Wakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

rusty_fork_test! {
    #[test]
    fn a_reader_reads_each_record_once() {
        install();
        let mut reader = Reader::after(0);
        record(1, Severity::Info, &[]);
        record(2, Severity::Info, &[]);

        assert_eq!(codes(&mut reader), [1, 2]);
        assert_eq!(codes(&mut reader), []);

        record(3, Severity::Info, &[]);
        assert_eq!(codes(&mut reader), [3]);
    }

    #[test]
    fn a_reader_ahead_of_the_ring_parks_and_reads_the_next_record() {
        install();
        let waker = Waker::from(Arc::new(Wakes::default()));
        let mut context = Context::from_waker(&waker);
        record(1, Severity::Info, &[]);
        let mut reader = Reader::after(u32::MAX);

        assert_eq!(codes(&mut reader), []);
        assert_eq!(pin!(reader.wait()).poll(&mut context), Poll::Pending);

        record(2, Severity::Info, &[]);
        assert_eq!(codes(&mut reader), [2]);
    }

    #[test]
    fn a_reader_keeps_its_place_until_the_ring_is_installed() {
        let waker = Waker::from(Arc::new(Wakes::default()));
        let mut context = Context::from_waker(&waker);
        let mut reader = Reader::after(1);

        assert_eq!(codes(&mut reader), []);
        assert_eq!(pin!(reader.wait()).poll(&mut context), Poll::Pending);

        install();
        record(1, Severity::Info, &[]);
        record(2, Severity::Info, &[]);
        assert_eq!(codes(&mut reader), [2]);
    }

    #[test]
    fn a_wait_ends_when_a_record_is_written() {
        install();
        let wakes = Arc::new(Wakes::default());
        let waker = Waker::from(wakes.clone());
        let mut context = Context::from_waker(&waker);
        let mut reader = Reader::after(0);

        {
            let mut wait = pin!(reader.wait());
            assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(wakes.0.load(Ordering::Relaxed), 0);

            record(1, Severity::Info, &[]);
            assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
            assert_eq!(wait.as_mut().poll(&mut context), Poll::Ready(()));
        }

        // The record is still to read, so the next wait ends at once.
        assert_eq!(pin!(reader.wait()).poll(&mut context), Poll::Ready(()));
        assert_eq!(codes(&mut reader), [1]);
        assert_eq!(pin!(reader.wait()).poll(&mut context), Poll::Pending);
    }
}
