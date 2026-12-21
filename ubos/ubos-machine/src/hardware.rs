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

//! The hardware identity of a machine: what its board reads once at
//! boot from the flash, the EEPROMs and the chip.
//!
//! The boot function fills one [`Identity`] before it starts the API,
//! and passes the same `&'static` value to it and to every product task
//! that reports the hardware. Nothing writes it after boot, so it needs
//! no lock. A fact that a board does not read is `None`.

use ubos_core::index::MAX_CHAINS;
use ubos_core::units::Hashrate;

#[cfg(test)]
#[path = "tests/hardware.rs"]
mod tests;

/// The capacity of each text, sized to the largest producer, a
/// hashboard EEPROM serial.
pub const TEXT_BYTES: usize = 40;

/// One text of the identity.
pub type Text = heapless::String<TEXT_BYTES>;

/// The capacity of the product name, sized to the longest one a board
/// reads.
pub const PRODUCT_NAME_BYTES: usize = 96;

/// The capacity of the hardware type and of the software type, sized to
/// the longest one a board reads.
pub const TYPE_BYTES: usize = 64;

/// The serial of a hashboard whose EEPROM record read back but fails
/// validation, which tells a present board from an absent one.
pub const INVALID_SERIAL: &str = "INVALID";

/// The capacity of the raw window of a hashboard EEPROM, sized to the
/// largest window a board reads.
pub const EEPROM_BYTES: usize = 64;

/// What a board read about its machine at boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The brand the machine ships under.
    pub brand_name: Option<Text>,
    /// The product name, as its maker names the model on the machine.
    pub product_name: Option<heapless::String<PRODUCT_NAME_BYTES>>,
    /// The hashrate the maker rates the machine at.
    pub nominal_hashrate: Option<Hashrate>,
    /// The model the maker wrote, which can name the hashrate variant of
    /// the product.
    pub model: Option<Text>,
    /// The hardware type the maker gave the machine.
    pub hw_type: Option<heapless::String<TYPE_BYTES>>,
    /// The revision of the hardware type.
    pub hw_version: Option<Text>,
    /// The software type the maker gave the machine.
    pub sw_type: Option<heapless::String<TYPE_BYTES>>,
    /// The ID the control board carries from its factory, which no
    /// configuration and no reflash changes.
    pub hardware_id: Option<Text>,
    /// What names the bootloader image of the control board.
    pub bootloader_version: Option<Text>,
    /// The version the fan controller co-processor reports.
    pub fan_controller_version: Option<Text>,
    /// One element for each chain the board probed, in chain order. An
    /// element is `None` when no hashboard answered or its EEPROM read
    /// failed.
    pub hashboards: heapless::Vec<Option<Hashboard>, MAX_CHAINS>,
}

/// What the EEPROM of one hashboard holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hashboard {
    /// The serial number, or [`INVALID_SERIAL`].
    pub serial: Text,
    /// The geometry the EEPROM records, or `None` when its record of it
    /// fails validation or the format holds none.
    pub geometry: Option<Geometry>,
    /// The bytes of the window as the read returned them, so a reader
    /// gets the fields that no parser names. Empty when the board keeps
    /// no window.
    pub eeprom: heapless::Vec<u8, EEPROM_BYTES>,
}

/// The chips of a hashboard, as the domains its rail stacks in series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// The voltage domains in series on the rail.
    pub voltage_domains: u8,
    /// The chips in parallel in each domain.
    pub chips_per_domain: u8,
}

impl Identity {
    /// The identity of a board that reads nothing at boot.
    pub const EMPTY: Self = Self {
        brand_name: None,
        product_name: None,
        nominal_hashrate: None,
        model: None,
        hw_type: None,
        hw_version: None,
        sw_type: None,
        hardware_id: None,
        bootloader_version: None,
        fan_controller_version: None,
        hashboards: heapless::Vec::new(),
    };

    /// The identity of a single-chain board that reads only the EEPROM
    /// of its hashboard, which returned `serial`.
    #[must_use]
    pub fn single_hashboard(serial: Option<Text>) -> Self {
        const _: () = assert!(MAX_CHAINS >= 1, "one slot must fit the one serial");
        let mut hashboards = heapless::Vec::new();
        let _ = hashboards.push(serial.map(|serial| Hashboard {
            serial,
            geometry: None,
            eeprom: heapless::Vec::new(),
        }));
        Self {
            hashboards,
            ..Self::EMPTY
        }
    }
}
