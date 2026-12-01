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

//! A mock OTA target and its registration, for the tests of the upload
//! handlers and of the session watchdog.

extern crate std;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ota::{OtaError, StagedConfig};

/// An `OtaTarget` whose `begin`, `write_chunk` and `finish` answer what
/// the test set, so each test picks the exit of the handler it drives.
pub(crate) struct MockOtaTarget {
    pub(crate) begin_result: Result<(), OtaError>,
    pub(crate) write_result: Result<(), OtaError>,
    pub(crate) finish_result: Result<(), OtaError>,
    /// What `bytes_written` reports: `None` with no session open.
    pub(crate) current_bytes_written: Option<usize>,
    /// Counts the calls to `abort`. The test keeps a clone, because the
    /// mock itself is leaked into the target static.
    pub(crate) aborts: Arc<AtomicUsize>,
}

impl MockOtaTarget {
    /// Mock that always succeeds and starts with no active session.
    pub(crate) fn succeeds() -> Self {
        Self {
            begin_result: Ok(()),
            write_result: Ok(()),
            finish_result: Ok(()),
            current_bytes_written: None,
            aborts: Arc::default(),
        }
    }

    /// Mock that always succeeds and has a session open with `written`
    /// bytes in it, so the next chunk must carry that offset.
    pub(crate) fn with_bytes_written(written: usize) -> Self {
        Self {
            current_bytes_written: Some(written),
            ..Self::succeeds()
        }
    }

    /// Mock that refuses to start a session with `error`.
    pub(crate) fn fails_begin(error: OtaError) -> Self {
        Self {
            begin_result: Err(error),
            ..Self::succeeds()
        }
    }

    /// Mock that takes the image and fails `finish` with `error`.
    pub(crate) fn fails_finish(error: OtaError) -> Self {
        Self {
            finish_result: Err(error),
            ..Self::succeeds()
        }
    }

    /// Mock that starts a session and fails every `write_chunk` with `error`.
    pub(crate) fn fails_writes(error: OtaError) -> Self {
        Self {
            write_result: Err(error),
            ..Self::succeeds()
        }
    }
}

impl crate::ota::OtaTarget for MockOtaTarget {
    fn bytes_written(&self) -> Option<usize> {
        self.current_bytes_written
    }

    fn running_version(&self) -> u32 {
        0
    }

    fn running_slot_label(&self) -> &'static str {
        "MOCK"
    }

    fn has_previous_image(&self) -> bool {
        false
    }

    fn previous_version(&self) -> Option<u32> {
        None
    }

    fn begin(&mut self) -> Result<(), OtaError> {
        if self.begin_result.is_ok() {
            self.current_bytes_written = Some(0);
        }
        self.begin_result
    }

    fn write_chunk(&mut self, data: &[u8]) -> Result<(), OtaError> {
        if self.write_result.is_ok() {
            self.current_bytes_written = Some(self.current_bytes_written.unwrap_or(0) + data.len());
        }
        self.write_result
    }

    fn finish(&mut self) -> Result<(), OtaError> {
        self.finish_result
    }

    fn staged_config(&self) -> Option<StagedConfig> {
        None
    }

    fn abort(&mut self) {
        self.aborts.fetch_add(1, Ordering::Relaxed);
        self.current_bytes_written = None;
    }

    fn reboot_into_new(&mut self) -> ! {
        panic!("BUG: reboot_into_new reached in test — final chunk without guard");
    }
}

/// Registers `mock` as the OTA target, as a firmware does at boot.
///
/// Each test that registers a target runs in a process of its own, so the
/// static starts empty and needs no reset. The target must be `'static`,
/// so the mock is leaked.
pub(crate) fn register(mock: MockOtaTarget) {
    let target: &'static mut dyn crate::ota::OtaTarget =
        std::boxed::Box::leak(std::boxed::Box::new(mock));
    embassy_futures::block_on(crate::ota::register_ota_target(target));
}
