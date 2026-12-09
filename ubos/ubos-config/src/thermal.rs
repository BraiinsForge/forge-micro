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

//! Thermal monitor configuration, from the live schema version.

use core::ops::RangeInclusive;

use ubos_core::units::Temperature;

use crate::HashboardDefaults;
pub use crate::versions::live::{Source, TemperatureDescriptor, ThermalConfig};

#[cfg(test)]
#[path = "tests/thermal.rs"]
mod tests;

impl Source {
    /// The `source` label of this kind in the metrics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hashboard => "hashboard",
            Self::Chip => "chip",
        }
    }
}

impl TemperatureDescriptor {
    /// The limit of `source`, or `None` when it is off or the machine
    /// does not read that kind.
    #[must_use]
    pub const fn temp(&self, source: Source) -> Option<Temperature> {
        match source {
            Source::Chip => self.chip,
            Source::Hashboard => self.hashboard,
        }
    }

    /// The highest of the temperatures, or `None` when there is none.
    #[must_use]
    pub fn max(&self) -> Option<Temperature> {
        self.chip.max(self.hashboard)
    }
}

/// Resume threshold a board starts with. It is the same on every board,
/// so it lives here rather than in the hashboard defaults.
pub(crate) const DEFAULT_COOLDOWN_TEMP: Temperature = Temperature::from_celsius(45);

impl ThermalConfig {
    /// The thresholds of a board that hands in `defaults`, with each limit
    /// on.
    #[must_use]
    pub(crate) const fn for_board(defaults: &HashboardDefaults) -> Self {
        Self {
            dangerous: defaults.dangerous,
            cooldown_temp: DEFAULT_COOLDOWN_TEMP,
        }
    }

    /// Checks the section against `bounds`, which name the kinds of
    /// temperature that the machine reads.
    ///
    /// # Errors
    ///
    /// A limit of a kind that the machine does not read, a field outside
    /// its accepted range, or a cooldown not below the highest dangerous
    /// temperature.
    pub fn validate(&self, bounds: &ThermalBounds) -> Result<(), &'static str> {
        if self.dangerous.hashboard.is_some() && !bounds.reads(Source::Hashboard) {
            return Err(
                "thermal.dangerous_hashboard_temp must be null on a machine that reads no hashboard temperature",
            );
        }
        if self.dangerous.chip.is_some() && !bounds.reads(Source::Chip) {
            return Err(
                "thermal.dangerous_chip_temp must be null on a machine that reads no chip temperature",
            );
        }
        if let Some(hashboard) = self.dangerous.hashboard
            && !DANGEROUS_HASHBOARD_TEMP.contains(&hashboard)
        {
            return Err("thermal.dangerous_hashboard_temp must be between 50000 and 110000");
        }
        if let Some(chip) = self.dangerous.chip
            && !DANGEROUS_CHIP_TEMP.contains(&chip)
        {
            return Err("thermal.dangerous_chip_temp must be between 50000 and 115000");
        }
        if !COOLDOWN_TEMP.contains(&self.cooldown_temp) {
            return Err("thermal.cooldown_temp must be between 20000 and 90000");
        }
        // Nothing reads the cooldown yet: the flag clears only on an
        // acknowledge. The check keeps the stored value usable by the
        // work that will read it.
        if let Some(highest) = self.dangerous.max()
            && self.cooldown_temp >= highest
        {
            return Err(
                "thermal.cooldown_temp must be less than the highest dangerous temperature",
            );
        }
        Ok(())
    }
}

const DANGEROUS_HASHBOARD_TEMP: RangeInclusive<Temperature> =
    Temperature::from_celsius(50)..=Temperature::from_celsius(110);
const DANGEROUS_CHIP_TEMP: RangeInclusive<Temperature> =
    Temperature::from_celsius(50)..=Temperature::from_celsius(115);
const COOLDOWN_TEMP: RangeInclusive<Temperature> =
    Temperature::from_celsius(20)..=Temperature::from_celsius(90);

/// Accepted ranges for each thermal field. The API reports them beside
/// the current config.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThermalBounds {
    /// Accepted range for `dangerous_hashboard_temp`, or `null` on a
    /// machine that reads no hashboard temperature.
    pub dangerous_hashboard_temp: Option<RangeInclusive<Temperature>>,
    /// Accepted range for `dangerous_chip_temp`, or `null` on a machine
    /// that reads no die temperature.
    pub dangerous_chip_temp: Option<RangeInclusive<Temperature>>,
    /// Accepted range for `cooldown_temp`.
    pub cooldown_temp: RangeInclusive<Temperature>,
}

impl ThermalBounds {
    /// Whether the machine reads a temperature of the kind `source`.
    #[must_use]
    pub const fn reads(&self, source: Source) -> bool {
        match source {
            Source::Hashboard => self.dangerous_hashboard_temp.is_some(),
            Source::Chip => self.dangerous_chip_temp.is_some(),
        }
    }
}

/// Static bounds metadata for the thermal config section.
///
/// Carries the accepted ranges of the thermal fields so a client can
/// take its input limits from the same source the firmware validates
/// against.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThermalInfo {
    /// Accepted ranges for the thermal fields.
    pub bounds: ThermalBounds,
}

/// The thermal info of a machine that reads a hashboard temperature, a
/// chip temperature, or both. A dangerous range is `None` for a kind
/// that the machine does not read.
#[must_use]
pub const fn thermal_info(hashboard_temp_present: bool, chip_temp_present: bool) -> ThermalInfo {
    ThermalInfo {
        bounds: ThermalBounds {
            dangerous_hashboard_temp: if hashboard_temp_present {
                Some(DANGEROUS_HASHBOARD_TEMP)
            } else {
                None
            },
            dangerous_chip_temp: if chip_temp_present {
                Some(DANGEROUS_CHIP_TEMP)
            } else {
                None
            },
            cooldown_temp: COOLDOWN_TEMP,
        },
    }
}
