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

//! The worker side of the park and of the command queue, and the publisher
//! of the lifecycle status, for the tests of the crates that drive mining.
//!
//! The library keeps both sides to its own tasks, because a second taker
//! steals the commands of the miner. The `test-util` feature opens them
//! to a test, which plays that task itself.

use crate::park::WakeReceiver;
use crate::{Message, MiningState, Park, Runner};

/// Takes the next stop or start, as the miner does.
pub async fn next_message(runner: &Runner) -> Message {
    runner.next_message().await
}

/// Publishes `state` as the lifecycle status, as the miner does.
pub fn publish(runner: &Runner, state: MiningState) {
    runner.publish(state);
}

/// A stand-in for a serial worker, for the tests of a crate that requests
/// the park. It reaches the worker side of the park, which the library
/// keeps to its own serial workers.
pub struct TestWorker {
    park: &'static Park,
    wake: WakeReceiver,
}

impl TestWorker {
    /// Joins a worker to `park`, so a requester waits for it to park.
    #[must_use]
    pub fn join(park: &'static Park) -> Self {
        Self {
            park,
            wake: park.join(),
        }
    }

    /// Counts the worker as parked.
    pub fn enter(&self) {
        self.park.enter();
    }

    /// Retires the worker, as `Park::leave` does for a real one. A test
    /// must call it before it ends, or the park keeps counting the worker.
    pub fn leave(&self, was_parked: bool) {
        self.park.leave(was_parked);
    }

    /// Takes the request count of the wake sent since the last call, or
    /// `None` when no wake came.
    pub fn take_wake(&mut self) -> Option<u32> {
        self.wake.try_changed()
    }
}
