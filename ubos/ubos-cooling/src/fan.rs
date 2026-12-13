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

//! What a board supplies for its fans: the PWM sink, the tachometer
//! reader, and the conversion of a pulse count to a speed.

use ubos_core::units::{FanPwm, FanRpm};

#[cfg(test)]
#[path = "tests/rpm.rs"]
mod tests;

/// Board-supplied fan PWM sink. `set_pwm` is async for the reason
/// [`TachReader::read_rpms`] is. [`crate::run_cooling`] drops a write that
/// takes more than 250 ms, warns once, and writes the duty again on its
/// next pass, so a write must leave the fan as it was when it is dropped.
#[allow(async_fn_in_trait)]
pub trait FanOutput {
    /// Drives every fan of the board at the duty `pwm`.
    async fn set_pwm(&mut self, pwm: FanPwm);
}

/// Board-supplied tachometer reader for `N` fans, returning each fan's
/// speed since the previous call. Called once per `CONTROL_INTERVAL`,
/// so the measurement window is nominally that interval rather than the
/// variable gap between loop wakes.
///
/// `LABELS[i]` is fan `i`'s `fan` label; `None` keeps the unlabelled
/// series a single-fan board has always published.
///
/// Async so a tach behind a bus can await its transfer.
/// [`crate::run_cooling`] drops a read that takes more than 250 ms and
/// takes the speeds as 0, so a read must leave the counter right for the
/// next call when it is dropped.
#[allow(async_fn_in_trait)]
pub trait TachReader<const N: usize> {
    /// The `fan` label of each fan, in the order of the speeds that
    /// [`Self::read_rpms`] returns.
    const LABELS: [Option<&'static str>; N];
    /// The speed of each fan over the window since the previous call.
    async fn read_rpms(&mut self) -> [FanRpm; N];
}

const SECONDS_PER_MINUTE: u64 = 60;
const MICROS_PER_SECOND: u64 = 1_000_000;

/// Pulses counted over `elapsed_us` as RPM. A zero window, which the
/// first read can see, and a zero `pulses_per_rev` both report 0 rather
/// than dividing; a result past `u32::MAX` saturates.
#[must_use]
pub fn pulses_to_rpm(pulses: u64, pulses_per_rev: u64, elapsed_us: u64) -> FanRpm {
    let rpm = (pulses * SECONDS_PER_MINUTE * MICROS_PER_SECOND)
        .checked_div(pulses_per_rev)
        .and_then(|per_rev| per_rev.checked_div(elapsed_us))
        .unwrap_or(0);
    FanRpm::from_rpm(u32::try_from(rpm).unwrap_or(u32::MAX))
}
