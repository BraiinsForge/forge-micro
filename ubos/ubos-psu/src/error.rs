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

//! The errors a supply's driver and its handle answer with.

use embedded_hal_async::i2c::ErrorKind;

use crate::StatusFlags;

#[cfg(test)]
#[path = "tests/error.rs"]
mod tests;

/// The error of the bus of a PSU driver, which says whether it is a
/// transfer that ran out of its time. An event and a command answer name
/// that case apart from a fault of the bus.
pub trait BusFault: embedded_hal_async::i2c::Error {
    /// Whether the transfer ran out of its time. A bus with no limit of
    /// its own never does.
    fn is_timeout(&self) -> bool {
        false
    }
}

impl BusFault for ErrorKind {}

impl BusFault for core::convert::Infallible {}

/// Errors surfaced by the [`crate::PsuDriver`] trait. `E` is the underlying I2C
/// bus error type.
#[derive(Debug)]
pub enum Error<E> {
    /// A transfer on the bus of the supply failed with this error.
    Bus(E),
    /// Init failed; only the standardized kind is bubbled up
    /// because there is no `Clone` bound on `E`. The concrete
    /// error is logged at the call site that first observed it.
    InitFailed(embedded_hal_async::i2c::ErrorKind),
    /// The supply cannot produce the requested voltage. The driver made
    /// no transfer for the request.
    OutOfRange,
    /// The supply reports the fault flags that are set in the value.
    Fault(StatusFlags),
    /// A bounded retry or poll loop exhausted its budget without ever
    /// observing the expected device state. Distinct from `Bus`: every
    /// individual transaction in the loop completed without a bus
    /// error, but the loop's expected condition never became true. A
    /// command answers with it too for a transfer that ran out of its
    /// time.
    Timeout,
}

ubos_events::cause! {
    /// Why a call to the supply failed, as the word an event records.
    pub enum PsuFailure {
        Bus = "bus",
        NoAcknowledge = "no_acknowledge",
        InitFailed = "init_failed",
        OutOfRange = "out_of_range",
        Fault = "fault",
        Timeout = "timeout",
    }
}

/// The error a [`crate::Handle`] command answers with: the driver's error with
/// its bus error reduced to the standard kind, so no consumer is generic
/// over the board's bus.
pub type CommandError = Error<ErrorKind>;

/// The cause an event records for an error. A device that does not
/// acknowledge has its own word, because it tells a missing or unpowered
/// supply from a disturbed bus.
impl<E: BusFault> From<&Error<E>> for PsuFailure {
    fn from(error: &Error<E>) -> Self {
        match error {
            Error::Bus(bus) if bus.is_timeout() => PsuFailure::Timeout,
            Error::Bus(bus) => match bus.kind() {
                ErrorKind::NoAcknowledge(_) => PsuFailure::NoAcknowledge,
                _ => PsuFailure::Bus,
            },
            Error::InitFailed(_) => PsuFailure::InitFailed,
            Error::OutOfRange => PsuFailure::OutOfRange,
            Error::Fault(_) => PsuFailure::Fault,
            Error::Timeout => PsuFailure::Timeout,
        }
    }
}

impl<E: BusFault> Error<E> {
    /// Reduce a driver error to the standard bus error kind, with a
    /// transfer that ran out of its time as [`Error::Timeout`].
    pub(crate) fn reduce(self) -> CommandError {
        match self {
            Error::Bus(bus) if bus.is_timeout() => Error::Timeout,
            Error::Bus(bus) => Error::Bus(bus.kind()),
            Error::InitFailed(kind) => Error::InitFailed(kind),
            Error::OutOfRange => Error::OutOfRange,
            Error::Fault(flags) => Error::Fault(flags),
            Error::Timeout => Error::Timeout,
        }
    }
}
