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

//! The clock of the tests. The tests of this crate wait on the mock clock
//! of `embassy-time`, so a wait ends when a test moves the clock and
//! takes no real time.

use core::future::Future;
use core::pin::pin;
use core::task::Poll;
use embassy_time::{Duration, MockDriver};

/// How far the clock moves each time a future is still pending.
const STEP: Duration = Duration::from_millis(1);

/// Run a future on the mock clock.
pub(crate) trait BlockOnMock: Future + Sized {
    /// Poll `self` to completion, and move the mock clock by `STEP` each
    /// time it is pending, so a timer inside it expires with no real wait.
    fn block_on_mock(self) -> Self::Output {
        let mut future = pin!(self);
        loop {
            if let Poll::Ready(output) = embassy_futures::poll_once(future.as_mut()) {
                return output;
            }
            MockDriver::get().advance(STEP);
        }
    }
}

impl<F: Future> BlockOnMock for F {}
