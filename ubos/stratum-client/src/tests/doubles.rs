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

//! Test doubles that the tests of several modules share.

use core::future::Future;
use core::pin::pin;
use core::task::Poll;
use embassy_time::{Duration, MockDriver};
use embedded_io_async::{Read, Write};
use mining_protocol::{DriveEvent, Error, MiningClient, MiningClientVisitor, Share};

/// How far the clock moves each time a future is still pending.
const CLOCK_STEP: Duration = Duration::from_millis(1);

/// Run a future on the mock clock.
pub(crate) trait BlockOnMock: Future + Sized {
    /// Poll `self` to completion, and move the mock clock by `CLOCK_STEP`
    /// each time it is pending, so a timer inside it ends with no real
    /// wait.
    fn block_on_mock(self) -> Self::Output {
        let mut future = pin!(self);
        loop {
            if let Poll::Ready(output) = embassy_futures::poll_once(future.as_mut()) {
                return output;
            }
            MockDriver::get().advance(CLOCK_STEP);
        }
    }
}

impl<F: Future> BlockOnMock for F {}

/// A transport that carries nothing, for a client that never uses it.
pub(crate) struct NullTransport;

impl embedded_io_async::ErrorType for NullTransport {
    type Error = core::convert::Infallible;
}

impl Read for NullTransport {
    async fn read(&mut self, _buf: &mut [u8]) -> Result<usize, Self::Error> {
        Ok(0)
    }
}

impl Write for NullTransport {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        Ok(buf.len())
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// A client whose handshake always fails with `error`, which ends the
/// session at once, and which counts how often a session reached it.
pub(crate) struct FailingClient {
    pub(crate) error: Error,
    pub(crate) handshakes: u32,
}

impl FailingClient {
    pub(crate) fn new(error: Error) -> Self {
        Self {
            error,
            handshakes: 0,
        }
    }
}

impl MiningClient for FailingClient {
    async fn connect<T: Read + Write>(&mut self, _transport: &mut T) -> Result<(), Error> {
        self.handshakes += 1;
        Err(self.error)
    }

    fn submit(&mut self, _share: &Share<'_>) -> Result<(), Error> {
        Ok(())
    }

    fn user(&self) -> &'static str {
        "failing"
    }

    async fn drive<T: Read + Write>(&mut self, _transport: &mut T) -> Result<DriveEvent, Error> {
        Err(Error::Transport)
    }

    fn accept<V: MiningClientVisitor>(&mut self, _visitor: &mut V) {}
}
