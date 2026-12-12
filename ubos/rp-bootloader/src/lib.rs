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

//! Shared `embassy-boot-rp` swap sequence for the RP2040 and RP2350
//! bootloaders.
//!
//! The partition offsets come from linker symbols, so the calling crate
//! keeps its own `memory.x`, picks the flash size and chip feature, and
//! wraps `boot` in a `#[entry]` `main`.
//!
//! # The sequence
//!
//! `boot` does four things in order:
//!
//! 1. It wraps the flash in a `WatchdogFlash`, which starts the hardware
//!    watchdog.
//! 2. It reads the partition offsets from the `__bootloader_*` linker
//!    symbols that `memory.x` gives the binary.
//! 3. It calls `BootLoader::prepare`, which reads the STATE partition
//!    and does a pending swap. If STATE holds the swap magic, it copies
//!    the blocks between ACTIVE and DFU and writes its progress into
//!    STATE after each block, so a swap that lost power goes on from
//!    there. An erased STATE means a boot with no swap.
//! 4. It jumps to ACTIVE through the reset vector of the image there,
//!    and control never returns.
//!
//! # The revert
//!
//! The watchdog stays armed after the jump. If the new image crashes or
//! hangs before it marks itself booted, the watchdog resets the board
//! and the bootloader runs again. STATE still holds the swap magic, so
//! the bootloader swaps ACTIVE and DFU back, and the image from before
//! the update boots.

#![no_std]

mod boot;

pub use boot::boot;
