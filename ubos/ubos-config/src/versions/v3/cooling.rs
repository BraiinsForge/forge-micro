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
//! other duties and has no PID section. Its fan mode has the heat balance
//! beside the PID and the fixed duty.

use super::super::v2;
use super::PidTarget;

/// How the cooling loop decides the fan duty.
///
/// `Auto` runs the PID against `target`. `Balance` takes the duty that
/// carries the measured power away at `target`, from a heat balance
/// that the loop estimates as it runs. `Fixed` holds the fan at
/// `fixed_fan_pwm` and ignores the temperature. No mode disables the
/// dangerous temperature flag, which forces the fan to full in each
/// while the hashboard rail is on. A rail that stays off puts the fan at
/// the floor, `min_fan_pwm`, in each.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum FanMode {
    /// PID control against the thermal setpoint.
    Auto,
    /// Operator-selected constant duty.
    Fixed,
    /// The duty of the heat balance at the thermal setpoint, on a supply
    /// that measures its output: the fan runs at full until the supply
    /// measures a power above zero. The temperature can pass the setpoint
    /// for some minutes after a boot or a change of it, so a setpoint
    /// within 10 C of a dangerous limit can stop the mining.
    Balance,
}

impl From<v2::FanMode> for FanMode {
    fn from(mode: v2::FanMode) -> Self {
        match mode {
            v2::FanMode::Auto => Self::Auto,
            v2::FanMode::Fixed => Self::Fixed,
        }
    }
}

impl From<FanMode> for v2::FanMode {
    /// The balance goes down as the PID, because both follow the
    /// setpoint and version 2 has no other mode that does.
    fn from(mode: FanMode) -> Self {
        match mode {
            FanMode::Auto | FanMode::Balance => Self::Auto,
            FanMode::Fixed => Self::Fixed,
        }
    }
}

/// The cooling loop takes the gains and both smoothers of the PID from the
/// `cooling_pid` of the machine descriptor, so none is stored.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoolingConfig {
    /// What decides the fan duty while the hashboard rail is on.
    pub mode: FanMode,
    /// The only reading the PID and the balance follow, so a sample that
    /// lacks its kind gives them nothing to follow. Ignored in
    /// [`FanMode::Fixed`].
    pub target: PidTarget,
    /// Duty held in [`FanMode::Fixed`] while the hashboard rail is on.
    /// Not floored by [`min_fan_pwm`](Self::min_fan_pwm) then; a board
    /// that needs a minimum duty clamps it in its own `FanOutput`.
    pub fixed_fan_pwm: u8,
    /// Floor on the duty of the PID and of the balance, and the duty of
    /// the fan in every mode while the hashboard rail stays off. The
    /// percent flows straight through, so a floor of 0 stops the fan of a
    /// board whose rail is off; a board that needs a minimum duty clamps
    /// it in its own `FanOutput`.
    pub min_fan_pwm: u8,
}
