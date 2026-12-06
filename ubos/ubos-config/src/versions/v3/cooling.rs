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

//! The cooling config of version 3, which holds the fan floor beside the
//! other duties and has no PID section.

use super::{FanMode, PidTarget};

/// The cooling loop takes the gains and both smoothers of the PID from the
/// `cooling_pid` of the machine descriptor, so none is stored.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoolingConfig {
    pub mode: FanMode,
    /// The only reading the PID follows, so a sample that lacks its kind
    /// gives the PID nothing to follow. Ignored in [`FanMode::Fixed`].
    pub target: PidTarget,
    /// Duty held in [`FanMode::Fixed`] while the hashboard rail is on.
    /// Not floored by [`min_fan_pwm`](Self::min_fan_pwm) then; a board
    /// that needs a minimum duty clamps it in its own `FanOutput`.
    pub fixed_fan_pwm: u8,
    /// Floor on the PID's output duty, and the duty of the fan in both
    /// modes while the hashboard rail stays off. The percent flows
    /// straight through, so a floor of 0 stops the fan of a board whose
    /// rail is off; a board that needs a minimum duty clamps it in its
    /// own `FanOutput`.
    pub min_fan_pwm: u8,
}
