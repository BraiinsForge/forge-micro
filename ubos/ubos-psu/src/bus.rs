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

//! The bus of a PSU driver, with one limit on every transfer.
//!
//! No bus under a driver ends a transfer that a stuck part holds, so a
//! driver wraps its bus in [`Bounded`] and every transfer of every part
//! ends inside [`TRANSFER_TIMEOUT`]. A driver call is a short run of
//! transfers, so it ends too, and the PSU task awaits it with no timeout
//! of its own.

use embassy_time::{Duration, with_timeout};
use embedded_hal_async::i2c::{ErrorKind, ErrorType, I2c, Operation, SevenBitAddress};

use crate::BusFault;

#[cfg(test)]
#[path = "tests/bus.rs"]
mod tests;

/// How long one transfer may run. A transfer ends well inside it, and so
/// does the wait for the bus behind a transfer of another part on a bus
/// that the board shares.
pub const TRANSFER_TIMEOUT: Duration = Duration::from_millis(250);

/// A bus whose every transfer ends inside [`TRANSFER_TIMEOUT`].
pub struct Bounded<I>(I);

impl<I> Bounded<I> {
    /// Wraps `bus`, which the driver owns from then on.
    pub const fn new(bus: I) -> Self {
        Self(bus)
    }
}

/// The error of a [`Bounded`] bus: the error of the bus under it, or a
/// transfer that ran out of its time.
#[derive(Debug)]
pub enum Timed<E> {
    /// The bus under the wrapper ended the transfer with this error.
    Bus(E),
    /// The transfer did not end inside [`TRANSFER_TIMEOUT`].
    Timeout,
}

impl<E: embedded_hal_async::i2c::Error> embedded_hal_async::i2c::Error for Timed<E> {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::Bus(error) => error.kind(),
            Self::Timeout => ErrorKind::Other,
        }
    }
}

impl<E: embedded_hal_async::i2c::Error> BusFault for Timed<E> {
    fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout)
    }
}

impl<I: I2c> ErrorType for Bounded<I> {
    type Error = Timed<I::Error>;
}

/// The answer of a transfer that had [`TRANSFER_TIMEOUT`] to end.
async fn bounded<E>(transfer: impl Future<Output = Result<(), E>>) -> Result<(), Timed<E>> {
    match with_timeout(TRANSFER_TIMEOUT, transfer).await {
        Ok(result) => result.map_err(Timed::Bus),
        Err(embassy_time::TimeoutError) => Err(Timed::Timeout),
    }
}

// Every method is forwarded and none is left to the default body of the
// trait, so the bus under this one sees the call that the part made.
impl<I: I2c> I2c for Bounded<I> {
    async fn read(&mut self, address: SevenBitAddress, read: &mut [u8]) -> Result<(), Self::Error> {
        bounded(self.0.read(address, read)).await
    }

    async fn write(&mut self, address: SevenBitAddress, write: &[u8]) -> Result<(), Self::Error> {
        bounded(self.0.write(address, write)).await
    }

    async fn write_read(
        &mut self,
        address: SevenBitAddress,
        write: &[u8],
        read: &mut [u8],
    ) -> Result<(), Self::Error> {
        bounded(self.0.write_read(address, write, read)).await
    }

    async fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        bounded(self.0.transaction(address, operations)).await
    }
}
