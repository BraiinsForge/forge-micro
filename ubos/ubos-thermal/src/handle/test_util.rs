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

//! What the thermal task does to its statics, for a test that drives a
//! consumer of them with no thermal task of its own.
//!
//! These are methods of the runner because its holder is the one writer
//! of the watches.

use super::{ACKNOWLEDGE, FORGET_CHAINS, INPUT, Runner, WATCHES};
use crate::Reading;

impl Runner {
    /// Publish the dangerous temperature flag.
    pub fn publish_dangerous(&self, set: bool) {
        WATCHES.danger.sender().send(set);
    }

    /// Publish the missing control temperature flag.
    pub fn publish_missing_control(&self, set: bool) {
        WATCHES.missing_control.sender().send(set);
    }

    /// Take the operator's acknowledge as a tick does, and answer whether
    /// one waited.
    pub fn take_acknowledge(&self) -> bool {
        ACKNOWLEDGE.try_take().is_some()
    }

    /// Take the word that the rail is cut as a tick does, and answer
    /// whether one waited.
    pub fn take_forget_chains(&self) -> bool {
        FORGET_CHAINS.try_take().is_some()
    }

    /// The next reading that a producer submitted, as the loop would take
    /// it, or `None` when none waits.
    pub fn try_take_submitted(&self) -> Option<Reading> {
        INPUT.try_receive().ok()
    }
}
