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

//! Hardware reset for a chip chain.
//!
//! Active-low: backends drive the reset line LOW to assert reset and
//! HIGH to release it. A chain of [`ModeResetPin`] also hashes with
//! that line LOW, so the level alone tells that such a chain is in
//! reset only while its mode line is HIGH. Methods are infallible: a failed
//! toggle is unrecoverable from the caller, so the trait returns no
//! error and the next chip operation surfaces it. The two pin types
//! here drop the error, because a GPIO write is infallible on every
//! HAL this crate targets, and a backend over a bus logs it.
//!
//! The methods are `async` because some backends drive the line
//! through an I2C I/O expander — the esp32s3 carrier's TCA9554 on
//! EXIO5 — which needs an async bus transaction. GPIO-backed boards
//! implement them as plain non-awaiting bodies.

use embedded_hal::digital::OutputPin;

#[cfg(test)]
#[path = "tests/reset.rs"]
mod tests;

// async fn in a public trait: the only implementors are the per-board
// reset pins, consumed by `Chain` through a generic bound, never across
// an auto-trait boundary, so the Send-leakage caveat does not apply.
/// The reset line of one chain, which the chain task drives around each
/// enumeration.
#[allow(async_fn_in_trait)]
pub trait ResetPin {
    /// Hold the chips in reset.
    async fn enter_reset(&mut self);

    /// Release the chips from reset, in the state they are enumerated
    /// in.
    async fn exit_reset(&mut self);

    /// Called once the chain is enumerated, configured and clocked, and
    /// immediately before the first work is dispatched.
    ///
    /// The default does nothing; a chain whose mode line is held in one
    /// state across enumeration and configuration and must move to
    /// another to hash overrides it, since enumerating that chain
    /// already in the hashing state answers only after several
    /// attempts, if at all.
    ///
    /// [`Self::exit_reset`] is the other half of that pair: a board with
    /// a mode line leaves it in the configuring state there and moves it
    /// here, with the reset line when the chips hash at a level of it.
    async fn enter_work_mode(&mut self) {}
}

/// A reset line driven straight from one GPIO output.
///
/// The `ResetPin` trait carries no timings, so every board whose reset
/// line is a plain push-pull pad wraps its HAL output in this type. A
/// board with a mode line beside its reset line takes [`ModeResetPin`],
/// and a board whose lines fit neither writes its own impl.
pub struct OutputResetPin<P: OutputPin> {
    pin: P,
}

impl<P: OutputPin> OutputResetPin<P> {
    /// Takes the output as it is, with no level write, so the line
    /// holds its state until the first call.
    #[must_use]
    pub fn new(pin: P) -> Self {
        Self { pin }
    }
}

impl<P: OutputPin> ResetPin for OutputResetPin<P> {
    async fn enter_reset(&mut self) {
        let _ = self.pin.set_low();
    }

    async fn exit_reset(&mut self) {
        let _ = self.pin.set_high();
    }
}

/// A reset line and a mode line, each on one GPIO output.
///
/// A board builds the pair by field name, because both lines are often
/// one pin type and a swapped pair would compile.
pub struct ModeResetPin<Mode: OutputPin, Reset: OutputPin> {
    /// HIGH while the chain is in reset, enumerated and configured, and
    /// LOW while it hashes.
    pub mode: Mode,
    /// LOW while the chain is in reset and again while it hashes,
    /// because the chips of such a chain take that line as a level they
    /// hash at.
    pub reset: Reset,
}

impl<Mode: OutputPin, Reset: OutputPin> ResetPin for ModeResetPin<Mode, Reset> {
    async fn enter_reset(&mut self) {
        let _ = self.mode.set_high();
        let _ = self.reset.set_low();
    }

    async fn exit_reset(&mut self) {
        let _ = self.mode.set_high();
        let _ = self.reset.set_high();
    }

    async fn enter_work_mode(&mut self) {
        let _ = self.mode.set_low();
        let _ = self.reset.set_low();
    }
}
