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

//! The power target of version 4, whose wall power is exchanged under
//! `wall_power_mw`.

use ubos_core::units::{Efficiency, Power};

use super::super::v3;

/// The power a power tuner holds the machine at.
///
/// The wall power, so it is the figure a site meters and bills, not
/// the hashboard draw. What range a machine accepts follows from its
/// supply and its boards, and the tuner that reads this is the only
/// thing that knows it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, postcard_schema::Schema,
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PowerTarget {
    /// Target wall power, stored and exchanged as integer mW under
    /// `wall_power_mw`.
    #[serde(rename = "wall_power_mw")]
    pub wall_power: Power,
    /// Target wall power per theoretical hashrate, which caps the clock
    /// the tuner ramps to. It is stored and exchanged as integer mJ/TH
    /// under `efficiency_mj_per_th`.
    #[serde(rename = "efficiency_mj_per_th")]
    pub efficiency: Efficiency,
}

impl From<v3::PowerTarget> for PowerTarget {
    fn from(target: v3::PowerTarget) -> Self {
        let v3::PowerTarget {
            wall_power,
            efficiency,
        } = target;
        Self {
            wall_power,
            efficiency,
        }
    }
}

impl From<PowerTarget> for v3::PowerTarget {
    fn from(target: PowerTarget) -> Self {
        let PowerTarget {
            wall_power,
            efficiency,
        } = target;
        Self {
            wall_power,
            efficiency,
        }
    }
}
