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

//! The one init of a PSU, which the first call that needs the device runs.
//!
//! A driver holds an [`InitGate`] beside its bus and its config, and opens
//! each method that needs the device with [`InitGate::ensure`]. The init
//! sequence and the register protocol are the driver's own; the gate holds
//! what every driver would otherwise repeat: one attempt that the device
//! answered, its outcome for every later call, and the event of a failure.

use embedded_hal_async::i2c::ErrorKind;

use crate::Error;

#[cfg(test)]
#[path = "tests/init.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InitStatus {
    NotInit,
    Initialized,
    Failed(ErrorKind),
}

/// Whether the init of a device has run, and how it ended.
pub struct InitGate(InitStatus);

impl Default for InitGate {
    fn default() -> Self {
        Self::new()
    }
}

impl InitGate {
    /// The gate of a device that no call has reached yet.
    #[must_use]
    pub const fn new() -> Self {
        Self(InitStatus::NotInit)
    }

    /// Whether the init has run and succeeded. A heartbeat reads it,
    /// because it keeps a running device alive and must never be what
    /// brings one up.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.0 == InitStatus::Initialized
    }

    /// Run `init` when no attempt has ended yet, and answer the outcome of
    /// the one attempt otherwise. `init` is not polled when an attempt
    /// has already ended. An attempt whose transfer ran out of its time
    /// has not ended, because a bus that another part held says nothing
    /// of this device, so the next call runs `init` again.
    ///
    /// # Errors
    ///
    /// Whatever `init` returned on the attempt that ran it, or
    /// [`Error::InitFailed`] for every call after an attempt that failed.
    pub async fn ensure<E: crate::BusFault>(
        &mut self,
        init: impl Future<Output = Result<(), Error<E>>>,
    ) -> Result<(), Error<E>> {
        match self.0 {
            InitStatus::Initialized => return Ok(()),
            InitStatus::Failed(kind) => return Err(Error::InitFailed(kind)),
            InitStatus::NotInit => {}
        }
        let result = init.await;
        self.0 = match &result {
            Ok(()) => InitStatus::Initialized,
            Err(Error::Bus(bus)) if bus.is_timeout() => return result,
            Err(Error::Bus(bus)) => InitStatus::Failed(bus.kind()),
            // An init answers a bus error, or a config that is out of
            // range, which has no kind of its own.
            Err(_) => InitStatus::Failed(ErrorKind::Other),
        };
        // Here and not at a caller, because the stored failure answers
        // every later call and this attempt is the one that saw it.
        if let Err(error) = &result {
            crate::events::psu_init_failed(error.into());
        }
        result
    }
}
