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

//! What a platform reads about a boot before the event ring exists.
//!
//! The types are here because every platform crate and the assembly
//! crate already depend on this one, and a platform crate cannot name a
//! type of the assembly layer.

use crate::ota::ResetReason;

ubos_events::cause! {
    /// Why the board booted, as the `boot` event records it. A platform
    /// maps what its chip reports to these words. The words only grow at
    /// the end, because a record stores the number of its word.
    pub enum BootReason {
        /// The platform did not read a reason.
        Unknown = "unknown",
        /// The chip cannot tell a power-on from a software reset.
        Clean = "clean",
        PowerOn = "power_on",
        /// The reset pin.
        Pin = "pin",
        Software = "software",
        /// A watchdog ran out.
        Watchdog = "watchdog",
        /// The firmware reset the board through the watchdog.
        WatchdogForced = "watchdog_forced",
        Brownout = "brownout",
    }
}

/// The reset reason of `/api/info` holds fewer words than the cause of the
/// event, so a platform reads its chip once, into a [`BootReason`].
impl From<BootReason> for ResetReason {
    fn from(reason: BootReason) -> Self {
        match reason {
            BootReason::Unknown | BootReason::Brownout => Self::Unknown,
            BootReason::Clean | BootReason::PowerOn | BootReason::Pin | BootReason::Software => {
                Self::Clean
            }
            BootReason::Watchdog => Self::WatchdogTimeout,
            BootReason::WatchdogForced => Self::WatchdogForced,
        }
    }
}

/// What ended the run before a boot, as the mark of a handler that
/// survived the reset tells it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Crash {
    /// The panic handler ran and left its mark.
    Panic,
    /// A hardware fault that no panic reported.
    Fault,
}

/// What a platform learns about a boot before the event ring exists. A
/// board passes it to the install of the ring, which records it first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Boot {
    /// What the chip reports as the cause of the reset before this boot.
    pub reason: BootReason,
    /// The crash of the run before this boot, or `None` when no handler
    /// left a mark.
    pub crash: Option<Crash>,
}
