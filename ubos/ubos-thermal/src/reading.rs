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

//! What a source hands to the thermal task: one reading, and what it
//! measures.

use embedded_hal_async::i2c::SevenBitAddress;
use ubos_config::Source;
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::Temperature;

/// What a [`Reading`] measures, and which one of its kind. A source that
/// can occur more than once carries its identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TempSource {
    /// The hashboard on `chain`, as the I2C sensor at `address`
    /// reads it.
    Hashboard {
        chain: HashboardIndex,
        address: SevenBitAddress,
    },
    /// The die of the chip `chip` on `chain`. The actor of a chain and a
    /// sensor that reads the die of a chip both submit it, and thermal
    /// treats the two the same way.
    Chip {
        chain: HashboardIndex,
        chip: ChipAddress,
    },
    /// The air around the board. The reading is for the operator and the
    /// metrics. Nothing in `ubos-thermal` decides on it: it gates no stop
    /// and drives no fan.
    Ambient,
    /// The thermometer on the die of the MCU.
    Mcu,
    ControlBoard,
    Psu,
}

impl TempSource {
    #[must_use]
    pub const fn hashboard(chain: HashboardIndex, address: SevenBitAddress) -> Self {
        Self::Hashboard { chain, address }
    }

    #[must_use]
    pub const fn chip(chain: HashboardIndex, chip: ChipAddress) -> Self {
        Self::Chip { chain, chip }
    }

    /// The kind that a reading of this source is judged as, or `None`
    /// for a source that no dangerous temperature judges.
    #[must_use]
    pub const fn kind(&self) -> Option<Source> {
        match self {
            Self::Chip { .. } => Some(Source::Chip),
            Self::Hashboard { .. } => Some(Source::Hashboard),
            Self::Ambient | Self::Mcu | Self::ControlBoard | Self::Psu => None,
        }
    }
}

/// The same shape from every driver and channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub source: TempSource,
    pub value: Temperature,
}
