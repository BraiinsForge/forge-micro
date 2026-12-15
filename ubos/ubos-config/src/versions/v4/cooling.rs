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

//! The cooling config of version 4, whose automatic fan mode follows the
//! hottest reading of one kind.

use ubos_core::units::Temperature;

use super::super::v3;
use super::{FanMode, Source};

/// What the fan control holds: the hottest reading of one kind, at one
/// temperature. That kind is the only reading the fan control follows.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ControlTarget {
    /// The kind of reading the fan control follows.
    pub source: Source,
    /// The setpoint the fan control holds the hottest reading of that
    /// kind at, in millidegrees Celsius on the wire.
    pub temp: Temperature,
}

/// The statistic of the record is dropped, so a record that followed the
/// mean follows the hottest reading at the same setpoint.
impl From<v3::ControlTarget> for ControlTarget {
    fn from(target: v3::ControlTarget) -> Self {
        let v3::ControlTarget {
            source,
            statistic: _,
            temp,
        } = target;
        Self { source, temp }
    }
}

impl From<ControlTarget> for v3::ControlTarget {
    fn from(target: ControlTarget) -> Self {
        let ControlTarget { source, temp } = target;
        Self {
            source,
            statistic: v3::Statistic::Max,
            temp,
        }
    }
}

/// The stored cooling section. The heat balance holds no number of a
/// machine, so the section stores no gain.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoolingConfig {
    /// What decides the fan duty while the hashboard rail is on.
    pub mode: FanMode,
    /// The only reading the balance follows, so a sample that lacks its
    /// kind gives it nothing to follow. Ignored in [`FanMode::Fixed`].
    pub target: ControlTarget,
    /// Duty held in [`FanMode::Fixed`] while the hashboard rail is on.
    /// Not floored by [`min_fan_pwm`](Self::min_fan_pwm) then; a board
    /// that needs a minimum duty clamps it in its own `FanOutput`.
    pub fixed_fan_pwm: u8,
    /// Floor on the duty of the balance, and the duty of the fan in every
    /// mode while the hashboard rail stays off. The percent flows
    /// straight through, so a floor of 0 stops the fan of a board whose
    /// rail is off; a board that needs a minimum duty clamps it in its
    /// own `FanOutput`.
    pub min_fan_pwm: u8,
}

impl From<v3::CoolingConfig> for CoolingConfig {
    fn from(cooling: v3::CoolingConfig) -> Self {
        let v3::CoolingConfig {
            mode,
            target,
            fixed_fan_pwm,
            min_fan_pwm,
        } = cooling;
        Self {
            mode,
            target: target.into(),
            fixed_fan_pwm,
            min_fan_pwm,
        }
    }
}

impl From<CoolingConfig> for v3::CoolingConfig {
    fn from(cooling: CoolingConfig) -> Self {
        let CoolingConfig {
            mode,
            target,
            fixed_fan_pwm,
            min_fan_pwm,
        } = cooling;
        Self {
            mode,
            target: target.into(),
            fixed_fan_pwm,
            min_fan_pwm,
        }
    }
}
