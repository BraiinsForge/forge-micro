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

//! Watchdog reset-reason and OTA-breadcrumb capture.

use defmt::info;
use embassy_rp::pac;
use ubos_api::{Boot, BootReason, Crash, OtaWritePhase, ResetReason};

/// The value of SCRATCH3 after a `HardFault`. No other code writes that
/// register, and the chip clears it only at a power-on.
const FAULT_MARK: u32 = 0x4641_554C;

/// Marks SCRATCH3 from the `HardFault` handler, so the boot after the
/// watchdog reset can tell the fault from a stall.
pub(crate) fn record_fault_mark() {
    pac::WATCHDOG.scratch3().write_value(FAULT_MARK);
}

/// Capture the watchdog reset reason, the OTA breadcrumb and the mark of a
/// crash before anything else touches the watchdog registers. Call this
/// first in `boot`, before `crate::ota::mark_booted`, because `mark_booted`
/// performs a flash op that feeds the watchdog and the reason register is
/// read-once: a debugger warm reset clears it.
///
/// A brownout, a power-on and `sys_reset` set no reason bit, so all three
/// read as `Clean`.
#[must_use]
pub fn capture_reset_diag() -> Boot {
    let watchdog = pac::WATCHDOG;
    let reason_reg = watchdog.reason().read();
    let scratch0 = watchdog.scratch0().read();
    let scratch1 = watchdog.scratch1().read();
    let scratch2 = watchdog.scratch2().read();
    let scratch3 = watchdog.scratch3().read();

    let boot_reason = if reason_reg.timer() {
        BootReason::Watchdog
    } else if reason_reg.force() {
        BootReason::WatchdogForced
    } else {
        BootReason::Clean
    };
    let reason = ResetReason::from(boot_reason);

    let ota_was_active = scratch0 == crate::ota::OTA_BREADCRUMB_MAGIC;
    let ota_offset = if ota_was_active { scratch1 } else { 0 };

    let write_phase = OtaWritePhase::from_u32(scratch2);
    let crash = if write_phase == OtaWritePhase::Panic {
        Some(Crash::Panic)
    } else if scratch3 == FAULT_MARK {
        Some(Crash::Fault)
    } else {
        None
    };

    info!(
        "reset reason: {:?}, ota_active={}, ota_offset={}, write_phase={:?}",
        reason as u8, ota_was_active, ota_offset, write_phase as u8,
    );

    ubos_api::publish_reset_diag(reason, ota_was_active, ota_offset, write_phase);

    // Clear SCRATCH0, SCRATCH2 and SCRATCH3 so a subsequent clean reset does
    // not re-report stale state from this boot cycle.
    watchdog.scratch0().write_value(0u32);
    watchdog.scratch2().write_value(0u32);
    watchdog.scratch3().write_value(0u32);

    Boot {
        reason: boot_reason,
        crash,
    }
}
