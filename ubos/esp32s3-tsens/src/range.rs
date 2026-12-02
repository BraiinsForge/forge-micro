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

//! The measurement range of the sensor and the DAC trim it selects.

/// Temperature range and calibration offset for the TSENS DAC trim.
///
/// A wider range trades accuracy for coverage, so the variant that covers
/// the expected die temperature reads most precisely.
#[derive(Clone, Copy, Default, defmt::Format)]
pub enum Range {
    /// -40..20 °C, ±3 °C accuracy.
    Cold,
    /// -30..50 °C, ±2 °C accuracy.
    Cool,
    /// -10..80 °C, ±1 °C accuracy.
    #[default]
    Standard,
    /// 20..100 °C, ±2 °C accuracy.
    Warm,
    /// 50..125 °C, ±3 °C accuracy.
    Hot,
}

impl Range {
    /// DAC trim value written to the `I2C_SARADC_TSENS_DAC` field.
    pub(crate) fn reg_value(self) -> u8 {
        match self {
            Self::Cold => 10,
            Self::Cool => 11,
            Self::Standard => 15,
            Self::Warm => 7,
            Self::Hot => 5,
        }
    }

    /// Offset coefficient used in the Celsius conversion formula.
    pub(crate) fn offset(self) -> i8 {
        match self {
            Self::Cold => 2,
            Self::Cool => 1,
            Self::Standard => 0,
            Self::Warm => -1,
            Self::Hot => -2,
        }
    }
}
