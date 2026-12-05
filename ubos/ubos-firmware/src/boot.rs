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

//! The events that open the log of each boot.

use ubos_api::{Boot, BootReason, Crash};

ubos_events::events! {
    boot(reason: BootReason)     info  = "Boot after reset: {}",
    previous_boot_panicked()     error = "The firmware panicked before this boot",
    previous_boot_faulted()      error = "A hardware fault stopped the firmware before this boot",
    event_code_shared(code: u32) error = "Two events share the code {}",
}

/// Records `boot`, and then the crash of the run before it. `boot` comes
/// first, so a reader can split the ring into boots at that record.
pub(crate) fn record(boot: Boot) {
    events::boot(boot.reason);
    match boot.crash {
        None => {}
        Some(Crash::Panic) => events::previous_boot_panicked(),
        Some(Crash::Fault) => events::previous_boot_faulted(),
    }
}
