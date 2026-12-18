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

//! ESP backend for the OTA engine.
//!
//! [`EspBackend`] implements [`ubos_ota::OtaBackend`] over the esp-idf OTA
//! partition scheme via `esp-bootloader-esp-idf`'s [`OtaUpdater`]. The incoming
//! image is written into the inactive `ota_N` app slot; [`activate`] flips the
//! `otadata` partition to boot it and marks it [`OtaImageState::New`], so the
//! rollback-enabled bootloader boots it once as `PendingVerify` and reverts on
//! the next reset unless the firmware confirms it. [`confirm_running`] performs
//! that confirmation at boot.
//!
//! Every chunk but the last covers exactly one erase sector, which
//! `ubos-api` enforces, so [`write`] erases the sector of the chunk and then
//! programs it. The driver takes whole words, so the last chunk is padded to
//! a word with erased bytes.
//!
//! The writer takes the flash driver through [`EspSharedFlash`], because
//! [`OtaUpdater`] accepts no other type; [`crate::flash`] says how the
//! config store shares that driver.
//!
//! Core 1 runs the ubos-mining serial worker; the [`OtaEngine`]
//! parks it before any flash access, polling [`EspBackend::park_poll_delay`]
//! between park-ack checks.
//!
//! [`activate`]: EspBackend::activate
//! [`write`]: EspBackend::write

use defmt::{info, warn};
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::{
    AppPartitionSubType, Error as PtError, PARTITION_TABLE_MAX_LEN,
};
use esp_hal::flash::Flash;
use ubos_api::{ConfirmOutcome, OtaError as ApiError, OtaWritePhase, record_confirm};
use ubos_ota::{OtaBackend, OtaEngine};

use crate::flash::EspSharedFlash;

/// Microseconds spun per core-1 park-ack poll, matching the per-poll delay
/// `PARK_POLL_MAX_ATTEMPTS`'s budget assumes.
const PARK_POLL_DELAY_US: u32 = 100;

/// Bytes in one word of the flash driver.
const WORD_BYTES: usize = 4;

/// The value of an erased flash byte.
const ERASED_BYTE: u8 = 0xFF;

// `EspBackend::write` erases one sector for each chunk.
const _: () = assert!(ubos_api::system::OTA_CHUNK_SIZE == Flash::SECTOR_SIZE as usize);

/// Maps an `esp-bootloader-esp-idf` partition error to the coarser
/// [`ubos_api::OtaError`].
///
/// A missing or malformed partition table (or one without two OTA slots)
/// surfaces as [`ApiError::NoPartitionTable`]; an out-of-bounds write past the
/// slot is the overflow case; everything else is a generic flash failure.
fn map_error(error: PtError) -> ApiError {
    match error {
        PtError::OutOfBounds => ApiError::SlotOverflow,
        PtError::Invalid | PtError::InvalidPartition { .. } | PtError::InvalidArgument => {
            ApiError::NoPartitionTable
        }
        other => {
            warn!("OTA esp error: {:?}", defmt::Debug2Format(&other));
            ApiError::Flash
        }
    }
}

/// Human-readable label for an app slot, reported in the OTA info endpoint.
fn slot_label(slot: AppPartitionSubType) -> &'static str {
    match slot {
        AppPartitionSubType::Factory => "factory",
        AppPartitionSubType::Ota0 => "ota_0",
        AppPartitionSubType::Ota1 => "ota_1",
        _ => "ota_n",
    }
}

/// ESP OTA backend over the esp-idf `otadata` two-slot scheme.
///
/// Holds the shared flash handle, the label of the slot the running image
/// booted from (queried once at construction), and the partition-table scratch
/// buffer the [`OtaUpdater`] reads into.
pub struct EspBackend {
    flash: EspSharedFlash,
    running_slot: &'static str,
    buffer: [u8; PARTITION_TABLE_MAX_LEN],
}

impl EspBackend {
    /// Creates a backend over the shared flash, recording which slot the
    /// running image booted from. A read failure leaves the label `"unknown"`
    /// rather than failing construction.
    #[must_use]
    pub fn new(flash: EspSharedFlash) -> Self {
        let mut buffer = [0u8; PARTITION_TABLE_MAX_LEN];
        let running_slot = flash
            .with_partition_driver(|driver| {
                OtaUpdater::new(driver, &mut buffer)?.selected_partition()
            })
            .map_or("unknown", slot_label);
        Self {
            flash,
            running_slot,
            buffer,
        }
    }
}

impl OtaBackend for EspBackend {
    /// Validates the partition table (otadata plus at least two OTA slots) by
    /// constructing the updater. An update that starts in an unconfirmed
    /// `PendingVerify` boot is accepted, because the esp-idf two-slot scheme
    /// always writes the new image into the inactive slot.
    fn prepare(&mut self) -> Result<(), ApiError> {
        let buffer = &mut self.buffer;
        self.flash
            .with_partition_driver(|driver| OtaUpdater::new(driver, buffer).map(drop))
            .map_err(map_error)
    }

    /// Erases the sector at `offset` (relative to the slot start) in the
    /// inactive OTA slot and writes the chunk into it; see the module doc
    /// for why one chunk is one sector.
    ///
    /// Rebuilding the `OtaUpdater` per chunk is safe: `next_partition` only
    /// reads the partition table and `otadata` to locate the inactive slot,
    /// and the slot is not selected until [`activate`](Self::activate), so
    /// every chunk targets the same slot.
    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), ApiError> {
        // A longer chunk would be programmed past the one erased sector.
        if data.len() > Flash::SECTOR_SIZE as usize {
            warn!("OTA chunk of {} bytes is longer than a sector", data.len());
            return Err(ApiError::Flash);
        }
        // The region borrows the driver through the updater, so one lock
        // spans the partition lookup and the write.
        let buffer = &mut self.buffer;
        self.flash
            .with_partition_driver(|driver| {
                let mut updater = OtaUpdater::new(driver, buffer)?;
                let (mut region, _slot) = updater.next_partition()?;
                let start = u32::try_from(offset).map_err(|_| PtError::OutOfBounds)?;
                let (words, rest) = data.as_chunks::<WORD_BYTES>();
                let whole = words.as_flattened();
                // The offsets below stay in one sector, which `start` is in.
                #[allow(clippy::cast_possible_truncation)]
                let rest_start = start + whole.len() as u32;
                region.erase(start, start + Flash::SECTOR_SIZE)?;
                region.write(start, whole)?;
                if !rest.is_empty() {
                    let mut word = [ERASED_BYTE; WORD_BYTES];
                    word[..rest.len()].copy_from_slice(rest);
                    region.write(rest_start, &word)?;
                }
                Ok(())
            })
            .map_err(map_error)
    }

    /// Flips `otadata` to the freshly written slot and marks it
    /// [`OtaImageState::New`] so the bootloader boots it as `PendingVerify`,
    /// arming rollback until [`confirm_running`] confirms it.
    ///
    /// The `esp-bootloader-esp-idf` API exposes no atomic seq+state write, so
    /// this is two sector writes: the slot becomes bootable after the first and
    /// is marked `New` by the second. A power failure in that window leaves the
    /// new slot selected with a stale `ota_state`; the bootloader's two-slot
    /// fallback still boots a valid image, but rollback arming for this update
    /// is lost.
    fn activate(&mut self) -> Result<(), ApiError> {
        // Each write builds an updater of its own, because an updater
        // borrows the driver and the buffer.
        let buffer = &mut self.buffer;
        self.flash
            .with_partition_driver(|driver| {
                OtaUpdater::new(driver, buffer)?.activate_next_partition()
            })
            .map_err(map_error)?;
        self.flash
            .with_partition_driver(|driver| {
                OtaUpdater::new(driver, buffer)?.set_current_ota_state(OtaImageState::New)
            })
            .map_err(map_error)
    }

    /// Resets the chip; the bootloader boots the newly activated slot. Never
    /// returns.
    fn reboot(&mut self) -> ! {
        esp_hal::system::software_reset()
    }

    fn running_slot_label(&self) -> &'static str {
        self.running_slot
    }

    /// Always `false`: rollback is driven by the bootloader, not the app, and
    /// the esp-idf scheme records no app-visible previous-image marker.
    fn has_previous_image(&self) -> bool {
        false
    }

    /// No-op: the ESP32-S3 has no reset-surviving scratch registers like the
    /// RP watchdog block, and the two-slot otadata scheme is self-healing, so
    /// no breadcrumb is recorded. Reset diagnostics fall back to the chip's
    /// reset reason.
    fn write_breadcrumb(&self, _offset: u32, _phase: OtaWritePhase) {}

    fn clear_breadcrumb(&self) {}

    fn park_poll_delay(&self) {
        esp_hal::delay::Delay::new().delay_micros(PARK_POLL_DELAY_US);
    }
}

/// Confirms the running image at boot so the bootloader stops arming rollback.
///
/// Call once early in boot. If the bootloader booted a freshly activated slot
/// it is in [`OtaImageState::PendingVerify`]; marking it [`OtaImageState::Valid`]
/// cancels the pending revert. Any other state (a normal boot of an already
/// confirmed image) is left untouched. Best-effort: a read failure is logged,
/// not propagated.
pub fn confirm_running(flash: EspSharedFlash) {
    let mut buffer = [0u8; PARTITION_TABLE_MAX_LEN];
    let outcome = flash.with_driver(|driver| {
        let mut updater =
            OtaUpdater::new(driver, &mut buffer).map_err(|error| ("updater init", error))?;
        let state = updater
            .current_ota_state()
            .map_err(|error| ("get state", error))?;
        if matches!(state, OtaImageState::New | OtaImageState::PendingVerify) {
            updater
                .set_current_ota_state(OtaImageState::Valid)
                .map_err(|error| ("confirm", error))?;
        }
        Ok::<_, (&str, PtError)>(state)
    });
    let outcome = outcome.unwrap_or(Err(("flash lock", PtError::StorageError)));
    match outcome {
        Ok(OtaImageState::New | OtaImageState::PendingVerify) => {
            info!("OTA boot: image was pending verify, confirmed");
            record_confirm(ConfirmOutcome::Confirmed);
        }
        Ok(state) => {
            info!("OTA boot: image state {:?}", defmt::Debug2Format(&state));
            if state == OtaImageState::Aborted {
                record_confirm(ConfirmOutcome::Reverted);
            }
        }
        Err((step, error)) => {
            warn!(
                "OTA boot: {} failed: {:?}",
                step,
                defmt::Debug2Format(&error)
            );
            record_confirm(ConfirmOutcome::Failed);
        }
    }
}

/// The ESP OTA target: the board-agnostic [`OtaEngine`] over the esp-idf
/// [`EspBackend`].
pub type EspOtaTarget = OtaEngine<EspBackend>;
