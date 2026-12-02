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

//! Mining-pause manager: aggregates pause reasons and drives
//! `MiningHandle::halt`/`resume` on the empty/non-empty edge of the
//! pause mask. The manager task is the sole caller of either, and the
//! sole writer of the mask; senders push a [`Message`] and never spell a
//! [`PauseReason`].

#![no_std]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]

// The host test binary links std for the `rusty-fork` macro and for the
// event ring the `run_manager` tests read.
#[cfg(test)]
extern crate std;

mod handle;
pub(crate) mod manager;
pub(crate) mod message;
pub mod pause;

pub use handle::{Handle, PauseSubscription, Runner};
pub use manager::run_manager;
pub use message::Message;
pub use pause::{PauseReason, PauseReasons};

#[cfg(test)]
#[path = "tests/pause.rs"]
mod tests_pause;

ubos_events::events! {
    mining_halted_broken_fan()             warn = "Mining halted: broken fan",
    mining_halted_user_request()           warn = "Mining halted: user request",
    mining_halted_ota_update()             warn = "Mining halted: OTA update",
    mining_halted_tuner_fault()            warn = "Mining halted: tuner fault",
    mining_resumed()                       info = "Mining resumed",
}
