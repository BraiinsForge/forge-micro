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
    /// The temperature of `source`, when the machine reads it.
    #[must_use]
    pub const fn temp(&self, source: Source) -> Option<Temperature> {
        match source {
            Source::Chip => self.chip,
            Source::Hashboard => self.hashboard,
        }
    }

    /// Whether `other` names the same kinds of reading, whatever its
    /// temperatures.
    #[must_use]
    pub const fn same_kinds(&self, other: &Self) -> bool {
        self.chip.is_some() == other.chip.is_some()
            && self.hashboard.is_some() == other.hashboard.is_some()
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
    /// # Errors
    ///
    /// A field outside its accepted range, a cooldown not below the highest
    /// dangerous temperature, or a hashboard threshold above the chip one.
    pub fn validate(&self) -> Result<(), &'static str> {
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
        if let (Some(chip), Some(hashboard)) = (self.dangerous.chip, self.dangerous.hashboard)
            && hashboard > chip
        {
            return Err(
                "thermal.dangerous_hashboard_temp must not exceed thermal.dangerous_chip_temp",
            );
        }
        if !COOLDOWN_TEMP.contains(&self.cooldown_temp) {
            return Err("thermal.cooldown_temp must be between 20000 and 90000");
        }
        // TODO: UBOS-380. Nothing reads the cooldown: the flag clears only
        // on an acknowledge. The setting and this check go away with it.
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

/// The ranges of a machine that reads both kinds.
pub const BOUNDS: ThermalBounds = ThermalBounds {
    dangerous_hashboard_temp: Some(DANGEROUS_HASHBOARD_TEMP),
    dangerous_chip_temp: Some(DANGEROUS_CHIP_TEMP),
    cooldown_temp: COOLDOWN_TEMP,
};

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

pub const INFO: ThermalInfo = ThermalInfo { bounds: BOUNDS };

/// The thermal info of a machine that reads `kinds`. A dangerous range
/// is `None` for a kind that the machine does not read.
#[must_use]
pub const fn thermal_info(kinds: &TemperatureDescriptor) -> ThermalInfo {
    ThermalInfo {
        bounds: ThermalBounds {
            dangerous_hashboard_temp: match kinds.hashboard {
                Some(_) => Some(DANGEROUS_HASHBOARD_TEMP),
                None => None,
            },
            dangerous_chip_temp: match kinds.chip {
                Some(_) => Some(DANGEROUS_CHIP_TEMP),
                None => None,
            },
            cooldown_temp: COOLDOWN_TEMP,
        },
    }
}
