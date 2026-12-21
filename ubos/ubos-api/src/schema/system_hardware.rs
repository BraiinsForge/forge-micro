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

//! Response shape for `GET /api/system/hardware`.
//!
//! The hardware of a machine must be known when the API starts, so that
//! a client reads this body once. `psuModel` breaks that rule: the board
//! detects the model at the first successful init of the supply, which
//! can be seconds after the API starts, or never. Until then the field
//! is `null`, the same value that a supply with no model gives, so a
//! client cannot tell the two apart and must read the body again for a
//! limited time, as the web UI does.
//!
//! The body has a buffer of its own, `HARDWARE_BUFFER_SIZE` in
//! `rest.rs`, because its worst case is larger than the scratch the
//! other handlers share.

use heapless::String;
use serde::Serialize;
use ubos_core::units::Hashrate;
use ubos_machine::hardware::{PRODUCT_NAME_BYTES, TYPE_BYTES, Text};

/// The hex digits of the largest raw EEPROM window, two for each byte.
pub const EEPROM_HEX_BYTES: usize = 2 * ubos_machine::hardware::EEPROM_BYTES;

/// The hashboard of each chain, indexed by physical chain.
pub type Hashboards = heapless::Vec<Option<HashboardInfo>, { ubos_mining::stats::MAX_CHAINS }>;

/// The body of `GET /api/system/hardware`: what identifies the machine.
///
/// `psuModel` is detected at runtime, at the PSU driver's first
/// successful init, and reads `null` where the supply is not
/// identifiable. Every other field is what the board read at boot,
/// before the API starts, and is `null` on a board that reads none.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemHardware {
    /// The brand the machine ships under, or `null` on a board that
    /// reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub brand_name: Option<Text>,
    /// The machine's product name as its maker names the model, or
    /// `null` on a board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = PRODUCT_NAME_BYTES)))]
    pub product_name: Option<String<PRODUCT_NAME_BYTES>>,
    /// The hashrate the machine's maker rates it at, in hashes per
    /// second, or `null` on a board that reads none.
    pub nominal_hashrate: Option<Hashrate>,
    /// The model the maker wrote, which can name the hashrate variant,
    /// or `null` on a board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub model: Option<Text>,
    /// The hardware type the maker gave the machine, or `null` on a
    /// board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = TYPE_BYTES)))]
    pub hw_type: Option<String<TYPE_BYTES>>,
    /// The revision of the hardware type, or `null` on a board that
    /// reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub hw_version: Option<Text>,
    /// The software type the maker gave the machine, or `null` on a
    /// board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = TYPE_BYTES)))]
    pub sw_type: Option<String<TYPE_BYTES>>,
    /// The factory-unique ID of the control board, or `null` on a board
    /// that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub hardware_id: Option<Text>,
    /// Bootloader CRC-32 fingerprint as 8-char lowercase hex, or `null`
    /// on a board that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub bootloader_version: Option<Text>,
    /// Fan-controller co-processor version string, or `null` on a board
    /// that reads none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub fan_controller_version: Option<Text>,
    /// PSU model name, detected at the PSU driver's first successful
    /// init. A driver whose protocol exposes one reports the part
    /// together with its revision letter. `null` where the supply is
    /// not identifiable.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub psu_model: Option<Text>,
    /// The hashboard of each chain, index-positional: element N is what
    /// the EEPROM of physical chain N holds. An element is `null` when
    /// that chain's boot-time probe or read failed — an absent board and
    /// an unreadable one both report `null`. The whole field is `null`
    /// on a board that probes no hashboard EEPROM.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<&[Option<HashboardInfo>]>", length(max = ubos_mining::stats::MAX_CHAINS))
    )]
    pub hashboards: Option<Hashboards>,
}

/// What the EEPROM of one hashboard holds, in `hashboards` of `GET /api/system/hardware`.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HashboardInfo {
    /// The serial number, or `"INVALID"` for a record that read back but
    /// fails validation.
    #[cfg_attr(feature = "schema", schemars(with = "&str", length(max = ubos_machine::hardware::TEXT_BYTES)))]
    pub serial: Text,
    /// The voltage domains in series on the rail, or `null` when the
    /// EEPROM records no valid geometry.
    pub voltage_domains: Option<u8>,
    /// The chips in parallel in each voltage domain, or `null` when the
    /// EEPROM records no valid geometry.
    pub chips_per_domain: Option<u8>,
    /// The raw EEPROM window in lowercase hex, two digits for each byte,
    /// or `null` on a board that keeps no window.
    #[cfg_attr(feature = "schema", schemars(with = "Option<&str>", length(max = EEPROM_HEX_BYTES)))]
    pub eeprom: Option<String<EEPROM_HEX_BYTES>>,
}

impl SystemHardware {
    /// The body of what `identity` holds, with the PSU model that the
    /// PSU task detected.
    pub(crate) fn new(
        identity: &ubos_machine::hardware::Identity,
        psu_model: Option<Text>,
    ) -> Self {
        Self {
            brand_name: identity.brand_name.clone(),
            product_name: identity.product_name.clone(),
            nominal_hashrate: identity.nominal_hashrate,
            model: identity.model.clone(),
            hw_type: identity.hw_type.clone(),
            hw_version: identity.hw_version.clone(),
            sw_type: identity.sw_type.clone(),
            hardware_id: identity.hardware_id.clone(),
            bootloader_version: identity.bootloader_version.clone(),
            fan_controller_version: identity.fan_controller_version.clone(),
            psu_model,
            hashboards: (!identity.hashboards.is_empty()).then(|| {
                identity
                    .hashboards
                    .iter()
                    .map(|hashboard| hashboard.as_ref().map(HashboardInfo::new))
                    .collect()
            }),
        }
    }
}

impl HashboardInfo {
    /// The body of what the EEPROM of `hashboard` holds.
    pub(crate) fn new(hashboard: &ubos_machine::hardware::Hashboard) -> Self {
        let geometry = hashboard.geometry;
        Self {
            serial: hashboard.serial.clone(),
            voltage_domains: geometry.map(|geometry| geometry.voltage_domains),
            chips_per_domain: geometry.map(|geometry| geometry.chips_per_domain),
            eeprom: (!hashboard.eeprom.is_empty()).then(|| hex(&hashboard.eeprom)),
        }
    }
}

/// `bytes` as lowercase hex, two digits for each byte.
fn hex(bytes: &[u8]) -> String<EEPROM_HEX_BYTES> {
    let mut text = String::new();
    for byte in bytes {
        // Cannot fail: the text holds two digits for each byte of the
        // largest window.
        let _ = core::fmt::Write::write_fmt(&mut text, format_args!("{byte:02x}"));
    }
    text
}
