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

//! The one flash driver of the chip and the lock that shares it.
//!
//! The chip has one flash peripheral, so the config store and the OTA writer
//! share one driver, [`EspFlashMutex`]. The driver parks core 1 for each
//! operation by a request that core 1 must answer, and core 1 cannot answer
//! while it waits for a critical section. So the lock is not a critical
//! section: [`EspSharedFlash`] takes it without waiting and holds it with
//! interrupts on. Its users are the boot path of the board, the config task
//! and the HTTP workers that drive the OTA target. Each runs on the core-0
//! executor and holds the lock across no `await`, so the lock is free when a
//! user asks for it; a user that finds it taken gets an error rather than a
//! wait.
//!
//! The OTA writer in [`crate::ota`] takes the driver itself. The config
//! store takes [`EspConfigFlash`], which holds it to one partition.

use defmt::warn;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};
use esp_bootloader_esp_idf::partitions::{
    Error as PartitionError, FlashRegion, PARTITION_TABLE_MAX_LEN, PartitionEntry,
    read_partition_table,
};
use esp_hal::Blocking;
use esp_hal::flash::Flash;

/// The one flash driver of the chip.
pub(crate) type Driver = Flash<'static, Blocking>;

/// The `'static` lock on the one flash driver, which `main` declares.
///
/// The raw mutex is the cross-core one because `ubos_ota::OtaBackend` is
/// `Send`, which a handle to a `NoopRawMutex` lock is not.
pub type EspFlashMutex = Mutex<CriticalSectionRawMutex, Driver>;

/// `Copy` handle to the shared flash driver.
#[derive(Clone, Copy)]
pub struct EspSharedFlash {
    mutex: &'static EspFlashMutex,
}

impl EspSharedFlash {
    /// Wraps the `'static` flash lock in a fresh `Copy` handle.
    #[must_use]
    pub const fn new(mutex: &'static EspFlashMutex) -> Self {
        Self { mutex }
    }

    /// Runs `operation` on the flash driver with the lock held, or returns
    /// `None` when another user holds the lock.
    ///
    /// One OTA step reads the partition table and then writes, and the
    /// updater borrows the driver for both, so the lock spans the whole step.
    pub(crate) fn with_driver<R>(self, operation: impl FnOnce(&mut Driver) -> R) -> Option<R> {
        let mut driver = self.mutex.try_lock().ok()?;
        Some(operation(&mut driver))
    }

    /// Runs one step that reads the partition table on the flash driver.
    pub(crate) fn with_partition_driver<R>(
        self,
        operation: impl FnOnce(&mut Driver) -> Result<R, PartitionError>,
    ) -> Result<R, PartitionError> {
        self.with_driver(operation).unwrap_or_else(|| {
            warn!("The flash driver is in use");
            Err(PartitionError::StorageError)
        })
    }
}

/// The flash of the config store: the shared driver, held to one partition.
///
/// Implements [`embedded_storage::nor_flash::NorFlash`] with offsets from
/// the start of the partition. Each operation goes through a
/// [`FlashRegion`], which checks the bounds and the alignment and refuses
/// the partition of the running image.
pub struct EspConfigFlash {
    flash: EspSharedFlash,
    partition: PartitionEntry,
}

impl EspConfigFlash {
    /// Makes the flash of the config store over the partition named `label`.
    ///
    /// # Errors
    ///
    /// Returns [`PartitionError::Invalid`] if the partition table has no
    /// partition named `label`, or the error of the read of the table.
    pub fn new(flash: EspSharedFlash, label: &str) -> Result<Self, PartitionError> {
        let mut buffer = [0u8; PARTITION_TABLE_MAX_LEN];
        let partition = flash.with_partition_driver(|driver| {
            read_partition_table(driver, &mut buffer)?
                .iter()
                .find(|entry| entry.label_as_str() == label)
                .ok_or(PartitionError::Invalid)
        })?;
        Ok(Self { flash, partition })
    }

    /// Runs `operation` on the partition of the config store.
    fn with_region<R>(
        &self,
        operation: impl FnOnce(&mut FlashRegion<'_, 'static>) -> Result<R, PartitionError>,
    ) -> Result<R, PartitionError> {
        let partition = self.partition;
        self.flash
            .with_partition_driver(|driver| operation(&mut partition.as_flash_region(driver)?))
    }
}

impl ErrorType for EspConfigFlash {
    type Error = PartitionError;
}

impl ReadNorFlash for EspConfigFlash {
    const READ_SIZE: usize = <FlashRegion<'static, 'static> as ReadNorFlash>::READ_SIZE;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.with_region(|region| region.read(offset, bytes))
    }

    fn capacity(&self) -> usize {
        self.partition.len() as usize
    }
}

impl NorFlash for EspConfigFlash {
    const WRITE_SIZE: usize = <FlashRegion<'static, 'static> as NorFlash>::WRITE_SIZE;
    const ERASE_SIZE: usize = <FlashRegion<'static, 'static> as NorFlash>::ERASE_SIZE;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        self.with_region(|region| region.write(offset, bytes))
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        self.with_region(|region| region.erase(from, to))
    }
}
