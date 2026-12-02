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

//! Tests for the flash-backed store, over a NOR flash in memory.
//!
//! The flash is a synchronous one behind [`SyncFlash`], as on every
//! board, so the tests cover the adapter with the store. The flash has
//! no suspend points, so `embassy_futures::block_on` resolves each
//! future on the first poll.

extern crate std;

use std::vec;
use std::vec::Vec;

use embassy_futures::block_on;
use embedded_storage::nor_flash::{ErrorType, NorFlash, NorFlashErrorKind, ReadNorFlash};

use super::FlashStorage;
use crate::SyncFlash;
use crate::storage::{CONFIG_KEY, SEED_KEY, Storage};
use crate::storage::{LOAD_BUFFER_SIZE, TAKEN_BUFFER_SIZE};

/// The erase page of the flash in memory, which holds the widest record
/// with room to spare.
const PAGE: usize = 4096;

/// The write word of the flash in memory, wider than a byte so the
/// store has to pad its items to it.
const WORD: usize = 4;

/// The value of an erased byte of a NOR flash.
const ERASED: u8 = 0xFF;

/// The pages the store may use in most tests, the fewest the map takes.
const STORE_PAGES: usize = 2;

/// A NOR flash over borrowed memory, so a test keeps the bytes when the
/// store over them is dropped and can boot a second store on them.
struct Ram<'a> {
    bytes: &'a mut [u8],
    /// Whether every write fails, as on a flash that has worn out.
    refuse_writes: bool,
}

impl ErrorType for Ram<'_> {
    type Error = NorFlashErrorKind;
}

impl ReadNorFlash for Ram<'_> {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        let start = offset as usize;
        let source = self
            .bytes
            .get(start..start + bytes.len())
            .ok_or(NorFlashErrorKind::OutOfBounds)?;
        bytes.copy_from_slice(source);
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.bytes.len()
    }
}

impl NorFlash for Ram<'_> {
    const WRITE_SIZE: usize = WORD;
    const ERASE_SIZE: usize = PAGE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        let (from, to) = (from as usize, to as usize);
        if !from.is_multiple_of(PAGE) || !to.is_multiple_of(PAGE) {
            return Err(NorFlashErrorKind::NotAligned);
        }
        self.bytes
            .get_mut(from..to)
            .ok_or(NorFlashErrorKind::OutOfBounds)?
            .fill(ERASED);
        Ok(())
    }

    /// Clears the bits that `bytes` clears and sets none, as a NOR flash
    /// does, so a write over a page the store did not erase reads back
    /// damaged and fails the test.
    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        if self.refuse_writes {
            return Err(NorFlashErrorKind::Other);
        }
        let start = offset as usize;
        if !start.is_multiple_of(WORD) || !bytes.len().is_multiple_of(WORD) {
            return Err(NorFlashErrorKind::NotAligned);
        }
        let target = self
            .bytes
            .get_mut(start..start + bytes.len())
            .ok_or(NorFlashErrorKind::OutOfBounds)?;
        for (cell, byte) in target.iter_mut().zip(bytes) {
            *cell &= byte;
        }
        Ok(())
    }
}

/// The memory of an erased flash of `pages` pages.
fn erased(pages: usize) -> Vec<u8> {
    vec![ERASED; pages * PAGE]
}

/// A store over the whole of `bytes`.
fn store_over(bytes: &mut [u8]) -> FlashStorage<SyncFlash<Ram<'_>>> {
    let end = u32::try_from(bytes.len()).expect("BUG: the test flash fits in u32");
    let flash = Ram {
        bytes,
        refuse_writes: false,
    };
    FlashStorage::new(SyncFlash(flash), 0..end)
}

/// The record under `key`, or `None` when the store holds none.
fn load(storage: &mut FlashStorage<SyncFlash<Ram<'_>>>, key: u8) -> Option<Vec<u8>> {
    let mut buffer = [0u8; LOAD_BUFFER_SIZE];
    block_on(storage.load(key, &mut buffer))
        .expect("BUG: the load failed in test")
        .map(<[u8]>::to_vec)
}

/// Store `record` under `key`.
fn store(storage: &mut FlashStorage<SyncFlash<Ram<'_>>>, key: u8, record: &[u8]) {
    block_on(storage.store(key, record)).expect("BUG: the store failed in test");
}

/// A record of `length` bytes that start at `first` and count up, so two
/// records differ and a shifted or a mixed read shows.
fn record(first: u8, length: usize) -> Vec<u8> {
    (0..=u8::MAX)
        .cycle()
        .take(length)
        .map(|index| first.wrapping_add(index))
        .collect()
}

// A record survives a reboot: a second store over the same flash reads
// what the first one stored.
#[test]
fn record_survives_a_reboot() {
    let mut bytes = erased(STORE_PAGES);
    let saved = record(1, 300);
    store(&mut store_over(&mut bytes), CONFIG_KEY, &saved);

    assert_eq!(load(&mut store_over(&mut bytes), CONFIG_KEY), Some(saved));
}

// The widest record the config task stores reads back whole, so the
// scratch buffer holds a full item.
#[test]
fn widest_record_reads_back_whole() {
    let mut bytes = erased(STORE_PAGES);
    let mut storage = store_over(&mut bytes);
    let saved = record(7, LOAD_BUFFER_SIZE);
    store(&mut storage, CONFIG_KEY, &saved);

    assert_eq!(load(&mut storage, CONFIG_KEY), Some(saved));
}

// The latest record and the record of the other key survive more
// writes than the flash holds, so the page the store reclaims never
// takes a live record with it.
#[test]
fn records_survive_the_reclaim_of_a_full_page() {
    /// More widest records than the store pages hold at once.
    const WRITES: u8 = 16;
    let mut bytes = erased(STORE_PAGES);
    let mut storage = store_over(&mut bytes);
    let fingerprints = record(200, TAKEN_BUFFER_SIZE);
    store(&mut storage, SEED_KEY, &fingerprints);

    for write in 0..WRITES {
        let saved = record(write, LOAD_BUFFER_SIZE);
        store(&mut storage, CONFIG_KEY, &saved);
        assert_eq!(load(&mut storage, CONFIG_KEY), Some(saved));
    }
    assert_eq!(load(&mut storage, SEED_KEY), Some(fingerprints));
}

// A second store under a key replaces the record, and the record of
// the other key stays.
#[test]
fn store_replaces_the_record_of_its_key_alone() {
    let mut bytes = erased(STORE_PAGES);
    let mut storage = store_over(&mut bytes);
    store(&mut storage, CONFIG_KEY, &record(1, 300));
    store(&mut storage, SEED_KEY, &record(50, TAKEN_BUFFER_SIZE));
    store(&mut storage, CONFIG_KEY, &record(9, 120));

    assert_eq!(load(&mut storage, CONFIG_KEY), Some(record(9, 120)));
    assert_eq!(
        load(&mut storage, SEED_KEY),
        Some(record(50, TAKEN_BUFFER_SIZE))
    );
}

// An erased flash holds no record, so a first boot starts from the
// defaults.
#[test]
fn erased_flash_holds_no_record() {
    let mut bytes = erased(STORE_PAGES);

    assert_eq!(load(&mut store_over(&mut bytes), CONFIG_KEY), None);
}

// A write the flash refuses reaches the caller as an error, so the
// config task knows the record did not reach the flash.
#[test]
fn refused_write_is_an_error() {
    let mut bytes = erased(STORE_PAGES);
    let end = u32::try_from(bytes.len()).expect("BUG: the test flash fits in u32");
    let flash = Ram {
        bytes: &mut bytes,
        refuse_writes: true,
    };
    let mut storage = FlashStorage::new(SyncFlash(flash), 0..end);

    assert!(block_on(storage.store(CONFIG_KEY, &record(1, 300))).is_err());
}

// The store keeps to its range: the pages before and after it hold
// what they held, so the firmware image beside the store is safe.
#[test]
fn store_writes_inside_its_range_alone() {
    /// The value of every byte outside the range of the store.
    const OUTSIDE: u8 = 0x5A;
    let mut bytes = vec![OUTSIDE; (STORE_PAGES + 2) * PAGE];
    let range = PAGE..(STORE_PAGES + 1) * PAGE;
    bytes[range.clone()].fill(ERASED);
    {
        let flash = Ram {
            bytes: &mut bytes,
            refuse_writes: false,
        };
        let start = u32::try_from(range.start).expect("BUG: the test flash fits in u32");
        let end = u32::try_from(range.end).expect("BUG: the test flash fits in u32");
        let mut storage = FlashStorage::new(SyncFlash(flash), start..end);
        for write in 0..8 {
            store(&mut storage, CONFIG_KEY, &record(write, LOAD_BUFFER_SIZE));
        }
        assert_eq!(
            load(&mut storage, CONFIG_KEY),
            Some(record(7, LOAD_BUFFER_SIZE))
        );
    }

    assert!(bytes[..range.start].iter().all(|byte| *byte == OUTSIDE));
    assert!(bytes[range.end..].iter().all(|byte| *byte == OUTSIDE));
}

// A record longer than the caller's buffer comes back cut to the
// buffer, which the decode above the store then reports as damaged.
#[test]
fn record_longer_than_the_buffer_is_cut_to_it() {
    let mut bytes = erased(STORE_PAGES);
    let mut storage = store_over(&mut bytes);
    let saved = record(3, 64);
    store(&mut storage, CONFIG_KEY, &saved);

    let mut buffer = [0u8; 16];
    let loaded = block_on(storage.load(CONFIG_KEY, &mut buffer))
        .expect("BUG: the load failed in test")
        .map(<[u8]>::to_vec);
    assert_eq!(loaded, Some(saved[..16].to_vec()));
}
