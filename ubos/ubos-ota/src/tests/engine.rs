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
//! Each engine gets its own park with no serial worker on it, so the
//! engine takes the path where no park wait is needed, and the backend
//! records every call it receives.

extern crate std;

use core::cell::RefCell;
use std::boxed::Box;
use std::vec;
use std::vec::Vec;

use ubos_api::{OtaError, OtaTarget, OtaWritePhase};

use super::{OtaBackend, OtaEngine};

const VERSION: u32 = 42;
const MAX_IMAGE_BYTES: u64 = 1 << 20;

/// One call the engine made on the backend.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Prepare,
    Write(usize, Vec<u8>),
    Activate,
    Breadcrumb(u32, OtaWritePhase),
    ClearBreadcrumb,
}

/// A backend that records its calls and fails where a test tells it to.
#[derive(Default)]
struct RecordingBackend {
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

    fn reboot(&mut self) -> ! {
        panic!("the tests never reboot");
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

    fn park_poll_delay(&self) {}
}

fn engine(backend: RecordingBackend) -> OtaEngine<RecordingBackend> {
    let park = Box::leak(Box::new(ubos_mining::Park::new()));
    OtaEngine::new(backend, park, VERSION, MAX_IMAGE_BYTES)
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
fn reports_the_running_image_and_the_backend_slots() {
    let engine = engine(RecordingBackend::default());

    assert_eq!(engine.running_version(), VERSION);
    assert_eq!(engine.max_image_bytes(), MAX_IMAGE_BYTES);
    assert_eq!(engine.running_slot_label(), "A");
    assert!(engine.has_previous_image());
    assert_eq!(engine.previous_version(), Some(VERSION - 1));
}
