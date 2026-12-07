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

//! Heartbeat of the `SLG46826G` supervisor.
//!
//! The part holds the board in reset unless it sees the virtual input
//! toggle. [`pulse`] is what stops that, so a caller that misses the
//! interval resets the board.
//!
//! [`pulse`] takes the bus as `&mut I` rather than hanging off a
//! handle, for the same reason as [`crate::sic45x`]: see its module
//! doc.

use embassy_time::{Duration, Timer};
use embedded_hal_async::i2c::{I2c, SevenBitAddress};

#[cfg(test)]
#[path = "tests/heartbeat.rs"]
pub(crate) mod tests;

pub(crate) const REG_VIRTUAL_INPUT: u8 = 0x7a;
pub(crate) const HEARTBEAT_HIGH_DURATION: Duration = Duration::from_millis(100);

/// Drive the part's virtual input low, pulse it high, then return it low.
///
/// The opening low write makes the high write a rising edge whatever a
/// warm reset or a cut pulse left the input at. The high level is held for
/// [`HEARTBEAT_HIGH_DURATION`] inside the call, so a caller budgets for it
/// within its interval.
///
/// # Errors
///
/// Returns the bus error when a write fails. A failed heartbeat leaves
/// the input wherever the failure left it, and the next call starts
/// again from the low write.
pub(crate) async fn pulse<I, E>(i2c: &mut I, address: SevenBitAddress) -> Result<(), E>
where
    I: I2c<Error = E>,
{
    i2c.write(address, &[REG_VIRTUAL_INPUT, 0x00]).await?;
    i2c.write(address, &[REG_VIRTUAL_INPUT, 0x01]).await?;
    Timer::after(HEARTBEAT_HIGH_DURATION).await;
    i2c.write(address, &[REG_VIRTUAL_INPUT, 0x00]).await
}
