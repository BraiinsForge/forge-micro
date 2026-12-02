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

//! Tests for `OtaEngine`: the order of the backend calls and breadcrumbs
//! across an upload session, and every exit path that ends one.
//!
//! Each engine gets its own park, and the backend records every call it
//! receives. A park with no serial worker on it takes the path where no
//! park wait is needed. The park-wait tests join a worker to the park and
//! let the backend's poll delay play the second core, so they can assert
//! the flash calls that a worker which is still running must prevent.

extern crate std;

use core::cell::{Cell, RefCell};
use std::boxed::Box;
use std::vec;
use std::vec::Vec;

use ubos_api::{OtaError, OtaTarget, OtaWritePhase};

use ubos_mining::Park;
use ubos_mining::test_util::TestWorker;

use super::{OtaBackend, OtaEngine, PARK_POLL_MAX_ATTEMPTS};

const VERSION: u32 = 42;
const MAX_IMAGE_BYTES: u64 = 1 << 20;

/// One call the engine made on the backend.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Prepare,
    Write(usize, Vec<u8>),
    Activate,
    Reboot,
    Breadcrumb(u32, OtaWritePhase),
    ClearBreadcrumb,
}

/// A serial worker on the second core, which runs only while the engine
/// spins in a park-poll delay. It exists so that a test decides when the
/// worker acknowledges the park, or that it never does.
struct SecondCore {
    worker: RefCell<TestWorker>,
    /// The poll delay, counted from one, in which the worker enters the
    /// park loop. `None` is a worker that never does.
    parks_at_poll: Option<u32>,
    /// How many poll delays the engine has spent.
    polls: Cell<u32>,
    /// How many of those delays found a wake sent since the one before.
    wakes: Cell<u32>,
}

impl SecondCore {
    /// Joins a running worker to `park`.
    fn join(park: &'static Park, parks_at_poll: Option<u32>) -> Self {
        Self {
            worker: RefCell::new(TestWorker::join(park)),
            parks_at_poll,
            polls: Cell::new(0),
            wakes: Cell::new(0),
        }
    }

    /// Runs the worker for one poll delay of the engine.
    fn poll(&self) {
        self.polls.set(self.polls.get() + 1);
        if self.worker.borrow_mut().take_wake().is_some() {
            self.wakes.set(self.wakes.get() + 1);
        }
        if self.parks_at_poll == Some(self.polls.get()) {
            self.park_now();
        }
    }

    /// Counts the worker as parked.
    fn park_now(&self) {
        self.worker.borrow().enter();
    }

    /// Retires the worker, which was not parked.
    fn leave(&self) {
        self.worker.borrow().leave(false);
    }
}

/// A backend that records its calls and fails where a test tells it to.
#[derive(Default)]
struct RecordingBackend {
    /// The worker that the poll delay runs, when a test joined one.
    second_core: Option<SecondCore>,
    calls: RefCell<Vec<Call>>,
    prepare_error: Option<OtaError>,
    activate_error: Option<OtaError>,
    /// The write with this index, counted from zero, fails.
    failing_write: Option<(usize, OtaError)>,
    writes: usize,
}

impl RecordingBackend {
    fn record(&self, call: Call) {
        self.calls.borrow_mut().push(call);
    }
}

impl OtaBackend for RecordingBackend {
    fn prepare(&mut self) -> Result<(), OtaError> {
        self.record(Call::Prepare);
        self.prepare_error.map_or(Ok(()), Err)
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), OtaError> {
        self.record(Call::Write(offset, data.to_vec()));
        let index = self.writes;
        self.writes += 1;
        match self.failing_write {
            Some((failing, error)) if failing == index => Err(error),
            _ => Ok(()),
        }
    }

    fn activate(&mut self) -> Result<(), OtaError> {
        self.record(Call::Activate);
        self.activate_error.map_or(Ok(()), Err)
    }

    /// Records the reset and unwinds, because a host test has no MCU to
    /// reset and the caller must still never see a return.
    fn reboot(&mut self) -> ! {
        self.record(Call::Reboot);
        panic!("the backend reset the board");
    }

    fn running_slot_label(&self) -> &'static str {
        "A"
    }

    fn has_previous_image(&self) -> bool {
        true
    }

    fn previous_version(&self) -> Option<u32> {
        Some(VERSION - 1)
    }

    fn write_breadcrumb(&self, offset: u32, phase: OtaWritePhase) {
        self.record(Call::Breadcrumb(offset, phase));
    }

    fn clear_breadcrumb(&self) {
        self.record(Call::ClearBreadcrumb);
    }

    fn park_poll_delay(&self) {
        if let Some(second_core) = &self.second_core {
            second_core.poll();
        }
    }
}

fn engine(backend: RecordingBackend) -> OtaEngine<RecordingBackend> {
    let park = Box::leak(Box::new(ubos_mining::Park::new()));
    OtaEngine::new(backend, park, VERSION, MAX_IMAGE_BYTES)
}

/// Joins a worker to the park of `engine`, for the poll delay to run.
fn join_worker(engine: &mut OtaEngine<RecordingBackend>, parks_at_poll: Option<u32>) {
    engine.backend.second_core = Some(SecondCore::join(engine.park, parks_at_poll));
}

/// The worker that [`join_worker`] joined.
fn worker(engine: &OtaEngine<RecordingBackend>) -> &SecondCore {
    engine
        .backend
        .second_core
        .as_ref()
        .expect("the test joined a worker")
}

/// Takes the calls recorded so far, so a test can check one phase at a
/// time.
fn take_calls(engine: &OtaEngine<RecordingBackend>) -> Vec<Call> {
    engine.backend.calls.take()
}

#[test]
fn a_session_brackets_each_write_with_breadcrumbs_and_clears_them_at_the_end() {
    let mut engine = engine(RecordingBackend::default());

    engine.begin().expect("begin");
    assert_eq!(
        take_calls(&engine),
        vec![Call::Prepare, Call::Breadcrumb(0, OtaWritePhase::None)]
    );
    assert_eq!(engine.bytes_written(), Some(0));

    engine.write_chunk(&[1, 2, 3]).expect("first chunk");
    engine.write_chunk(&[4, 5]).expect("second chunk");
    assert_eq!(
        take_calls(&engine),
        vec![
            Call::Breadcrumb(0, OtaWritePhase::InFlash),
            Call::Write(0, vec![1, 2, 3]),
            Call::Breadcrumb(3, OtaWritePhase::FlashDone),
            Call::Breadcrumb(3, OtaWritePhase::InFlash),
            Call::Write(3, vec![4, 5]),
            Call::Breadcrumb(5, OtaWritePhase::FlashDone),
        ]
    );
    assert_eq!(engine.bytes_written(), Some(5));

    engine.finish().expect("finish");
    assert_eq!(
        take_calls(&engine),
        vec![Call::Activate, Call::ClearBreadcrumb]
    );
    assert_eq!(engine.bytes_written(), None);
}

#[test]
fn a_failed_prepare_ends_begin_before_any_breadcrumb() {
    let mut engine = engine(RecordingBackend {
        prepare_error: Some(OtaError::NoPartitionTable),
        ..RecordingBackend::default()
    });

    assert_eq!(engine.begin(), Err(OtaError::NoPartitionTable));
    assert_eq!(take_calls(&engine), vec![Call::Prepare]);
    assert_eq!(engine.bytes_written(), None);
}

#[test]
fn a_chunk_before_begin_is_refused_without_a_write() {
    let mut engine = engine(RecordingBackend::default());

    assert_eq!(engine.write_chunk(&[1]), Err(OtaError::Flash));
    assert_eq!(take_calls(&engine), vec![]);
}

#[test]
fn a_failed_write_keeps_the_offset_and_leaves_the_breadcrumb_in_flash() {
    let mut engine = engine(RecordingBackend {
        failing_write: Some((1, OtaError::SlotOverflow)),
        ..RecordingBackend::default()
    });
    engine.begin().expect("begin");
    engine.write_chunk(&[1, 2]).expect("first chunk");
    take_calls(&engine);

    assert_eq!(engine.write_chunk(&[3]), Err(OtaError::SlotOverflow));
    assert_eq!(
        take_calls(&engine),
        vec![
            Call::Breadcrumb(2, OtaWritePhase::InFlash),
            Call::Write(2, vec![3]),
        ]
    );
    assert_eq!(engine.bytes_written(), Some(2));
}

#[test]
fn finish_before_begin_is_refused_without_activating() {
    let mut engine = engine(RecordingBackend::default());

    assert_eq!(engine.finish(), Err(OtaError::Flash));
    assert_eq!(take_calls(&engine), vec![]);
}

#[test]
fn a_failed_activate_still_clears_the_breadcrumb_and_ends_the_session() {
    let mut engine = engine(RecordingBackend {
        activate_error: Some(OtaError::Flash),
        ..RecordingBackend::default()
    });
    engine.begin().expect("begin");
    take_calls(&engine);

    assert_eq!(engine.finish(), Err(OtaError::Flash));
    assert_eq!(
        take_calls(&engine),
        vec![Call::Activate, Call::ClearBreadcrumb]
    );
    assert_eq!(engine.bytes_written(), None);
}

#[test]
fn abort_ends_the_session_and_can_repeat() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    engine.write_chunk(&[1]).expect("chunk");
    take_calls(&engine);

    engine.abort();
    engine.abort();
    assert_eq!(
        take_calls(&engine),
        vec![Call::ClearBreadcrumb, Call::ClearBreadcrumb]
    );
    assert_eq!(engine.bytes_written(), None);
    assert_eq!(engine.write_chunk(&[2]), Err(OtaError::Flash));
}

#[test]
fn a_session_begun_after_an_abort_writes_from_offset_zero() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("first begin");
    engine
        .write_chunk(&[1, 2, 3])
        .expect("chunk of the abandoned upload");
    engine.abort();
    take_calls(&engine);

    engine.begin().expect("second begin");
    engine.write_chunk(&[9]).expect("chunk of the new upload");
    assert_eq!(
        take_calls(&engine),
        vec![
            Call::Prepare,
            Call::Breadcrumb(0, OtaWritePhase::None),
            Call::Breadcrumb(0, OtaWritePhase::InFlash),
            Call::Write(0, vec![9]),
            Call::Breadcrumb(1, OtaWritePhase::FlashDone),
        ]
    );
    assert_eq!(engine.bytes_written(), Some(1));
}

#[test]
fn a_finished_session_refuses_a_second_finish_without_activating_again() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    engine.finish().expect("finish");
    take_calls(&engine);

    assert_eq!(engine.finish(), Err(OtaError::Flash));
    assert_eq!(take_calls(&engine), vec![]);
}

#[test]
fn reboot_into_new_resets_through_the_backend_and_touches_nothing_else() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    engine.finish().expect("finish");
    take_calls(&engine);

    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        engine.reboot_into_new();
    }));

    assert!(unwound.is_err(), "the reset must never return");
    assert_eq!(take_calls(&engine), vec![Call::Reboot]);
}

#[test]
fn a_staged_image_declares_no_config_before_or_during_a_session() {
    let mut engine = engine(RecordingBackend::default());
    assert!(engine.staged_config().is_none());

    engine.begin().expect("begin");
    engine.write_chunk(&[1, 2, 3]).expect("chunk");
    assert!(engine.staged_config().is_none());
}

#[test]
fn reports_the_running_image_and_the_backend_slots() {
    let engine = engine(RecordingBackend::default());

    assert_eq!(engine.running_version(), VERSION);
    assert_eq!(engine.max_image_bytes(), MAX_IMAGE_BYTES);
    assert_eq!(engine.running_slot_label(), "A");
    assert!(engine.has_previous_image());
    assert_eq!(engine.previous_version(), Some(VERSION - 1));
}

/// The poll delay in which the slow worker of these tests parks.
const PARKS_AT_POLL: u32 = 3;

#[test]
fn begin_polls_and_wakes_the_worker_again_until_it_parks() {
    let mut engine = engine(RecordingBackend::default());
    join_worker(&mut engine, Some(PARKS_AT_POLL));

    engine.begin().expect("begin");

    let worker = worker(&engine);
    assert_eq!(worker.polls.get(), PARKS_AT_POLL);
    assert_eq!(
        worker.wakes.get(),
        PARKS_AT_POLL,
        "the request wakes the worker once and each later poll finds a new wake"
    );
    assert_eq!(
        worker.worker.borrow_mut().take_wake(),
        Some(1),
        "a repeated wake carries the one request and adds none"
    );
    assert_eq!(
        take_calls(&engine),
        vec![Call::Prepare, Call::Breadcrumb(0, OtaWritePhase::None)]
    );
    assert!(engine.park.is_requested());
}

#[test]
fn begin_with_a_parked_worker_spends_no_poll() {
    let mut engine = engine(RecordingBackend::default());
    join_worker(&mut engine, None);
    worker(&engine).park_now();

    engine.begin().expect("begin");

    assert_eq!(worker(&engine).polls.get(), 0);
    assert_eq!(engine.bytes_written(), Some(0));
}

#[test]
fn begin_fails_closed_and_releases_the_park_when_the_worker_never_parks() {
    let mut engine = engine(RecordingBackend::default());
    join_worker(&mut engine, None);

    assert_eq!(engine.begin(), Err(OtaError::Flash));

    assert_eq!(worker(&engine).polls.get(), PARK_POLL_MAX_ATTEMPTS);
    assert_eq!(worker(&engine).wakes.get(), PARK_POLL_MAX_ATTEMPTS);
    assert_eq!(
        take_calls(&engine),
        vec![Call::Prepare],
        "no breadcrumb is armed for a session that did not start"
    );
    assert_eq!(engine.bytes_written(), None);
    assert!(
        !engine.park.is_requested(),
        "a failed begin must leave the worker free to run"
    );
    assert_eq!(engine.write_chunk(&[1]), Err(OtaError::Flash));
    assert_eq!(take_calls(&engine), vec![], "no write without a session");
}

#[test]
fn a_chunk_is_refused_without_a_write_while_a_worker_is_not_parked() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    engine
        .write_chunk(&[1, 2])
        .expect("chunk before the worker");
    take_calls(&engine);
    join_worker(&mut engine, None);

    assert_eq!(engine.write_chunk(&[3]), Err(OtaError::Flash));

    assert_eq!(worker(&engine).polls.get(), PARK_POLL_MAX_ATTEMPTS);
    assert_eq!(
        take_calls(&engine),
        vec![],
        "neither the flash nor the breadcrumb is touched beside a running worker"
    );
    assert_eq!(engine.bytes_written(), Some(2));
    assert!(
        engine.park.is_requested(),
        "the session still holds its park until it is aborted"
    );
}

#[test]
fn a_chunk_waits_for_a_worker_that_joined_during_the_upload() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    take_calls(&engine);
    join_worker(&mut engine, Some(PARKS_AT_POLL));

    engine.write_chunk(&[1]).expect("chunk");

    assert_eq!(worker(&engine).polls.get(), PARKS_AT_POLL);
    assert_eq!(
        take_calls(&engine),
        vec![
            Call::Breadcrumb(0, OtaWritePhase::InFlash),
            Call::Write(0, vec![1]),
            Call::Breadcrumb(1, OtaWritePhase::FlashDone),
        ]
    );
}

#[test]
fn a_chunk_does_not_wait_for_a_worker_that_left() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    join_worker(&mut engine, None);
    worker(&engine).leave();

    engine.write_chunk(&[1]).expect("chunk");

    assert_eq!(worker(&engine).polls.get(), 0);
}

#[test]
fn finish_does_not_activate_while_a_worker_is_not_parked() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    engine.write_chunk(&[1]).expect("chunk");
    take_calls(&engine);
    join_worker(&mut engine, None);

    assert_eq!(engine.finish(), Err(OtaError::Flash));

    assert_eq!(
        take_calls(&engine),
        vec![Call::ClearBreadcrumb],
        "the image must not be committed beside a running worker"
    );
    assert_eq!(engine.bytes_written(), None);
    assert!(!engine.park.is_requested());
}

#[test]
fn finish_activates_under_the_park_and_then_releases_it() {
    let mut engine = engine(RecordingBackend::default());
    join_worker(&mut engine, Some(PARKS_AT_POLL));
    engine.begin().expect("begin");
    take_calls(&engine);

    engine.finish().expect("finish");

    assert_eq!(
        take_calls(&engine),
        vec![Call::Activate, Call::ClearBreadcrumb]
    );
    assert!(!engine.park.is_requested());
}

#[test]
fn abort_releases_the_park() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    assert!(engine.park.is_requested());

    engine.abort();

    assert!(!engine.park.is_requested());
}

#[test]
fn reboot_into_new_releases_the_park_before_the_reset() {
    let mut engine = engine(RecordingBackend::default());
    engine.begin().expect("begin");
    assert!(engine.park.is_requested());

    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        engine.reboot_into_new();
    }));

    assert!(unwound.is_err(), "the reset must never return");
    assert!(!engine.park.is_requested());
}
