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

//! The cooling config of version 1.

use ubos_core::units::Temperature;

use super::thermal::Source;

/// Which reduction of one kind's readings the cooling PID follows.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Statistic {
    /// The hottest reading.
    Max,
    /// The mean of the readings.
    Mean,
}

/// What the cooling PID holds: one statistic of one kind of reading, at
/// one temperature. That kind is the only reading the PID follows.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PidTarget {
    /// The kind of reading the PID follows.
    pub source: Source,
    /// How the readings of that kind become one value.
    pub statistic: Statistic,
    /// The setpoint the PID holds that value at, in millidegrees Celsius on
    /// the wire.
    pub temp: Temperature,
}

/// How the cooling loop decides the fan duty.
///
/// `Auto` runs the PID against `target`; `Fixed` holds the fan at
/// `fixed_fan_pwm` and ignores the temperature. Neither mode disables
/// the dangerous temperature flag, which forces the fan to full in both
/// while the hashboard rail is on. A rail that stays off puts the fan at
/// the floor, `min_fan_pwm`, in both.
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
}

/// The stored PID section. The cooling loop reads `min_fan_pwm` alone:
/// it takes the gains and both smoothers from the `cooling_pid` of the
/// machine descriptor, so the other fields are stored values that hold
/// the layout of this version.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PidConfig {
    /// Floor on the PID's output duty, and the duty of the fan in both
    /// modes while the hashboard rail stays off. The percent flows
    /// straight through, so a floor of 0 stops the fan of a board whose
    /// rail is off; a board that needs a minimum duty clamps it in its
    /// own `FanOutput`.
    pub min_fan_pwm: u8,
    pub p_gain: f64,
    pub i_gain: f64,
    pub d_gain: f64,
    /// Half-decay time of the derivative smoother, in seconds.
    pub smoother_half_decay_secs: u32,
    /// Half-decay time of the smoother on the temperature the PID reads,
    /// counted in thermal samples, which are seconds at the default
    /// one-second sample interval. Zero passes the reading through.
    pub input_smoother_half_decay_secs: u32,
}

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
    /// Not floored by [`PidConfig::min_fan_pwm`] then; a board
    /// that needs a minimum duty clamps it in its own `FanOutput`.
    pub fixed_fan_pwm: u8,
    pub pid: PidConfig,
}
