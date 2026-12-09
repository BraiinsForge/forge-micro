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

//! The thermal config of version 3, in which a dangerous limit that is
//! absent is a limit that the operator turned off.

use ubos_core::units::Temperature;

pub use super::super::v2::{Source, TemperatureDescriptor};

/// Tunable parameters for the thermal monitor loop. Temperatures are
/// in millidegrees Celsius.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ThermalConfigJson", into = "ThermalConfigJson")]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThermalConfig {
    /// Temperatures above which mining is stopped, one for each kind of
    /// reading that the operator left on. The die threshold is the
    /// junction ceiling of the chip family. `Config::for_board` takes
    /// them from the hashboard defaults.
    pub dangerous: TemperatureDescriptor,
    /// A stored value that nothing reads yet. The dangerous temperature
    /// flag clears on an acknowledge alone, however far the board cools.
    /// The config keeps the value because the work that follows the limit
    /// switches needs it.
    pub cooldown_temp: Temperature,
}

/// The stored and the JSON shape of [`ThermalConfig`], which keeps the
/// field names the API has always carried.
#[derive(Clone, serde::Serialize, serde::Deserialize, postcard_schema::Schema)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
// The field names are the keys of the API, which the postfix does not
// change.
#[expect(clippy::struct_field_names)]
pub struct ThermalConfigJson {
    /// Temperature above which mining is stopped when the safety reading is
    /// a hashboard reading. It is `null` while the operator has this limit
    /// off, and on a machine that reads no hashboard temperature. The
    /// board descriptor sets the first value.
    #[serde(deserialize_with = "present")]
    dangerous_hashboard_temp: Option<Temperature>,
    /// Temperature above which mining is stopped when the safety reading is
    /// a real die temperature. It is `null` while the operator has this
    /// limit off, and on a machine that reads no die temperature. The
    /// first value is the junction ceiling of the chip family, which the
    /// board descriptor sets.
    #[serde(deserialize_with = "present")]
    dangerous_chip_temp: Option<Temperature>,
    /// A stored value that nothing reads yet. The dangerous temperature
    /// flag clears on an acknowledge alone, however far the board cools.
    /// The config keeps the value because the work that follows the limit
    /// switches needs it.
    cooldown_temp: Temperature,
}

/// A dangerous limit as its key holds it. A field that names this function
/// fails to decode without its key, so only a `null` turns a limit off and
/// a body that leaves the key out does not. Serde fixes the signature.
fn present<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Temperature>, D::Error> {
    serde::Deserialize::deserialize(deserializer)
}

/// The schema of the bytes stored, which are those of [`ThermalConfigJson`].
impl postcard_schema::Schema for ThermalConfig {
    const SCHEMA: &'static postcard_schema::schema::NamedType = ThermalConfigJson::SCHEMA;
}

impl TryFrom<ThermalConfigJson> for ThermalConfig {
    type Error = &'static str;

    fn try_from(json: ThermalConfigJson) -> Result<Self, Self::Error> {
        let dangerous = TemperatureDescriptor {
            chip: json.dangerous_chip_temp,
            hashboard: json.dangerous_hashboard_temp,
        };
        if dangerous.chip.is_none() && dangerous.hashboard.is_none() {
            return Err("thermal must set dangerous_chip_temp, dangerous_hashboard_temp, or both");
        }
        Ok(Self {
            dangerous,
            cooldown_temp: json.cooldown_temp,
        })
    }
}

impl From<ThermalConfig> for ThermalConfigJson {
    fn from(config: ThermalConfig) -> Self {
        Self {
            dangerous_hashboard_temp: config.dangerous.hashboard,
            dangerous_chip_temp: config.dangerous.chip,
            cooldown_temp: config.cooldown_temp,
        }
    }
}
