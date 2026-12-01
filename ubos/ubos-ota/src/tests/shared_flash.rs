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

//! Tests for `SharedFlash`: every handle reaches the one driver, each write
//! and erase runs inside the guard, and a guard that gives up keeps the
//! operation away from the flash.
//!
//! Each test leaks a mutex of its own over a flash held in memory, so the
//! handles are `'static` as the firmware's are and no test sees another's
//! flash. The flash and the guard write to one log, so a test reads the
//! order in which they ran.

extern crate std;

use core::cell::RefCell;
use std::boxed::Box;
use std::vec;
use std::vec::Vec;

use embassy_sync::blocking_mutex::Mutex;
use embedded_storage::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
};

use super::{FlashGuard, NoGuard, SharedFlash, SharedFlashMutex};

/// The flash geometry, in the `u32` that the flash offsets use.
const CAPACITY: u32 = 64;
const ERASE_SIZE: u32 = 16;
const ERASED: u8 = 0xFF;

/// One step the flash or the guard took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    GuardEntered,
    GuardLeft,
    GuardRefused,
    Read,
    Write,
    Erase,
}

/// The log that the flash and the guard of one test share.
type Log = RefCell<Vec<Event>>;

/// The failure of the flash held in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryFlashError {
    /// The operation runs past the end of the flash.
    OutOfBounds,
    /// The guard gave up before the operation ran.
    GuardGaveUp,
}

impl NorFlashError for MemoryFlashError {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Self::OutOfBounds => NorFlashErrorKind::OutOfBounds,
            Self::GuardGaveUp => NorFlashErrorKind::Other,
        }
    }
}

/// A flash held in memory that logs each operation it runs.
struct MemoryFlash {
    bytes: [u8; CAPACITY as usize],
    log: &'static Log,
}

impl MemoryFlash {
    /// The range of `len` bytes at `offset`, or the error of a range that
    /// leaves the flash.
    fn range(offset: u32, len: usize) -> Result<core::ops::Range<usize>, MemoryFlashError> {
        let start = offset as usize;
        let end = start + len;
        if end > CAPACITY as usize {
            return Err(MemoryFlashError::OutOfBounds);
        }
        Ok(start..end)
    }
}

impl ErrorType for MemoryFlash {
    type Error = MemoryFlashError;
}

impl ReadNorFlash for MemoryFlash {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.log.borrow_mut().push(Event::Read);
        bytes.copy_from_slice(&self.bytes[Self::range(offset, bytes.len())?]);
        Ok(())
    }

    fn capacity(&self) -> usize {
        CAPACITY as usize
    }
}

impl NorFlash for MemoryFlash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = ERASE_SIZE as usize;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        self.log.borrow_mut().push(Event::Write);
        self.bytes[Self::range(offset, bytes.len())?].copy_from_slice(bytes);
        Ok(())
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        self.log.borrow_mut().push(Event::Erase);
        self.bytes[Self::range(from, (to - from) as usize)?].fill(ERASED);
        Ok(())
    }
}

/// A guard that logs its bracket around the operation, or refuses the
/// operation when a test tells it to.
#[derive(Clone, Copy)]
struct LoggingGuard {
    log: &'static Log,
    refuses: bool,
}

impl FlashGuard<MemoryFlashError> for LoggingGuard {
    fn guard<R>(
        &self,
        op: impl FnOnce() -> Result<R, MemoryFlashError>,
    ) -> Result<R, MemoryFlashError> {
        if self.refuses {
            self.log.borrow_mut().push(Event::GuardRefused);
            return Err(MemoryFlashError::GuardGaveUp);
        }
        self.log.borrow_mut().push(Event::GuardEntered);
        let result = op();
        self.log.borrow_mut().push(Event::GuardLeft);
        result
    }
}

/// A leaked log and a leaked mutex over an erased flash that writes to it.
fn flash() -> (&'static SharedFlashMutex<MemoryFlash>, &'static Log) {
    let log: &'static Log = Box::leak(Box::new(RefCell::new(Vec::new())));
    let mutex = Box::leak(Box::new(Mutex::new(RefCell::new(MemoryFlash {
        bytes: [ERASED; CAPACITY as usize],
        log,
    }))));
    (mutex, log)
}

/// Reads `N` bytes at `offset` through `handle`.
fn read<const N: usize, G: FlashGuard<MemoryFlashError>>(
    handle: &mut SharedFlash<MemoryFlash, G>,
    offset: u32,
) -> [u8; N] {
    let mut bytes = [0u8; N];
    handle.read(offset, &mut bytes).expect("read");
    bytes
}

#[test]
fn a_refusing_guard_keeps_a_write_and_an_erase_away_from_the_flash() {
    let (mutex, log) = flash();
    let mut open = SharedFlash::new(mutex);
    open.write(0, &[1, 2, 3, 4])
        .expect("write before the refusal");
    log.take();
    let mut refused = SharedFlash::with_guard(mutex, LoggingGuard { log, refuses: true });

    assert_eq!(
        refused.write(0, &[5, 6, 7, 8]),
        Err(MemoryFlashError::GuardGaveUp)
    );
    assert_eq!(
        refused.erase(0, ERASE_SIZE),
        Err(MemoryFlashError::GuardGaveUp)
    );

    assert_eq!(log.take(), vec![Event::GuardRefused, Event::GuardRefused]);
    assert_eq!(read::<4, _>(&mut refused, 0), [1, 2, 3, 4]);
}

#[test]
fn a_write_and_an_erase_run_inside_the_guard_and_a_read_runs_outside_it() {
    let (mutex, log) = flash();
    let mut handle = SharedFlash::with_guard(
        mutex,
        LoggingGuard {
            log,
            refuses: false,
        },
    );

    handle.write(16, &[1, 2, 3, 4]).expect("write");
    assert_eq!(
        log.take(),
        vec![Event::GuardEntered, Event::Write, Event::GuardLeft]
    );

    assert_eq!(read::<4, _>(&mut handle, 16), [1, 2, 3, 4]);
    assert_eq!(log.take(), vec![Event::Read]);

    handle.erase(16, 32).expect("erase");
    assert_eq!(
        log.take(),
        vec![Event::GuardEntered, Event::Erase, Event::GuardLeft]
    );
    assert_eq!(read::<4, _>(&mut handle, 16), [ERASED; 4]);
}

#[test]
fn a_copy_of_a_handle_reads_what_the_original_wrote() {
    let (mutex, _log) = flash();
    let mut config = SharedFlash::new(mutex);
    let mut ota = config;
    #[allow(clippy::clone_on_copy)]
    let mut cloned = config.clone();

    config.write(0, &[1, 2, 3, 4]).expect("write by the first");
    ota.write(4, &[5, 6, 7, 8]).expect("write by the copy");

    assert_eq!(read::<8, _>(&mut config, 0), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(read::<8, _>(&mut ota, 0), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(read::<8, _>(&mut cloned, 0), [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn an_erase_through_one_handle_clears_only_its_range_for_every_handle() {
    let (mutex, _log) = flash();
    let mut config = SharedFlash::new(mutex);
    let mut ota = config;
    config.write(12, &[1, 2, 3, 4]).expect("write below");
    config.write(16, &[5, 6, 7, 8]).expect("write inside");

    ota.erase(16, 32).expect("erase");

    assert_eq!(read::<4, _>(&mut config, 12), [1, 2, 3, 4]);
    assert_eq!(read::<4, _>(&mut config, 16), [ERASED; 4]);
}

#[test]
fn a_flash_error_reaches_the_caller_unchanged_through_the_guard() {
    let (mutex, log) = flash();
    let mut handle = SharedFlash::with_guard(
        mutex,
        LoggingGuard {
            log,
            refuses: false,
        },
    );
    let past_the_end = CAPACITY;

    assert_eq!(
        handle.write(past_the_end, &[1, 2, 3, 4]),
        Err(MemoryFlashError::OutOfBounds)
    );
    assert_eq!(
        handle.erase(past_the_end, past_the_end + ERASE_SIZE),
        Err(MemoryFlashError::OutOfBounds)
    );
    let mut bytes = [0u8; 4];
    assert_eq!(
        handle.read(past_the_end, &mut bytes),
        Err(MemoryFlashError::OutOfBounds)
    );
    assert_eq!(
        log.take(),
        vec![
            Event::GuardEntered,
            Event::Write,
            Event::GuardLeft,
            Event::GuardEntered,
            Event::Erase,
            Event::GuardLeft,
            Event::Read,
        ]
    );
}

#[test]
fn a_handle_reports_the_geometry_of_its_driver() {
    let (mutex, _log) = flash();
    let handle = SharedFlash::new(mutex);

    assert_eq!(handle.capacity(), CAPACITY as usize);
    assert_eq!(<SharedFlash<MemoryFlash> as ReadNorFlash>::READ_SIZE, 1);
    assert_eq!(<SharedFlash<MemoryFlash> as NorFlash>::WRITE_SIZE, 4);
    assert_eq!(
        <SharedFlash<MemoryFlash> as NorFlash>::ERASE_SIZE,
        ERASE_SIZE as usize
    );
}

#[test]
fn the_default_guard_returns_what_the_operation_returns() {
    assert_eq!(NoGuard.guard(|| Ok::<u8, MemoryFlashError>(7)), Ok(7));
    assert_eq!(
        NoGuard.guard(|| Err::<u8, _>(MemoryFlashError::OutOfBounds)),
        Err(MemoryFlashError::OutOfBounds)
    );
}
