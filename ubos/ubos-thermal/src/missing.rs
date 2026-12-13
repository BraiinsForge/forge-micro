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

//! The missing control temperature flag.
//!
//! [`Missing`] sets the flag on a tick in which the kind that the fan
//! control follows has no reading inside the window of its filter, and clears
//! it on a tick with a reading. Nothing else moves it, so a clear flag
//! means that a reading exists.
//! The flag states that the filter is empty and nothing more: it is also
//! set while the rail of a board whose chips measure the temperature is
//! off, so the consumer decides when it is a fault.

use crate::temps::FlagWatch;
use ubos_logging::{info, warn};

#[cfg(test)]
#[path = "tests/missing.rs"]
mod tests;

/// The state of the missing control temperature flag.
pub(crate) struct Missing {
    /// Whether the flag is set. The watch takes it on each edge only, so
    /// a subscriber wakes once for each.
    is_set: bool,
    watch: &'static FlagWatch,
}

impl Missing {
    /// A set flag that publishes into `watch`, because thermal has no
    /// reading when it starts.
    #[must_use]
    pub(crate) const fn new(watch: &'static FlagWatch) -> Self {
        Self {
            is_set: true,
            watch,
        }
    }

    /// Publish the flag as it stands, so a consumer that starts later
    /// reads a value.
    pub(crate) fn publish(&self) {
        self.watch.sender().send(self.is_set);
    }

    /// Set the flag and publish the edge.
    fn set(&mut self) {
        if self.is_set {
            return;
        }
        warn!("thermal: the control temperature is missing");
        self.is_set = true;
        self.watch.sender().send(true);
    }

    /// Clear the flag and publish the edge.
    fn clear(&mut self) {
        if !self.is_set {
            return;
        }
        info!("thermal: the control temperature is not missing");
        self.is_set = false;
        self.watch.sender().send(false);
    }

    /// Take the result of a tick: `has_reading` is whether the control kind
    /// has a reading inside the window of its filter. The window already
    /// outlasts a late reading, so the first empty tick sets the flag.
    pub(crate) fn on_tick(&mut self, has_reading: bool) {
        if has_reading {
            self.clear();
        } else {
            self.set();
        }
    }
}
