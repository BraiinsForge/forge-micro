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

//! Machine descriptors: the miner modeled as composed data.
//!
//! A [`MachineDescriptor`] ties the component descriptors owned by the
//! subsystem crates to the [`ControlBoardDescriptor`] and
//! [`PlatformDescriptor`] for the board the firmware runs on.
//!
//! The crate is pure `const` data with no hardware dependency, so the
//! firmware binaries and the host runner build from the same definitions.
//! The firmware binary supplies the typed peripheral bindings this data
//! cannot express; see `docs/MACHINE.md`.
//!
//! # Where each descriptor lives
//!
//! | Descriptor | Crate | Constants |
//! |------------|-------|-----------|
//! | [`HashboardDescriptor`] | this crate | [`BMM101_HASHBOARD`], [`BFMX4_HASHBOARD`], [`FORGE_AXE_HASHBOARD`] |
//! | [`PlatformDescriptor`] | this crate | [`RP2040`], [`RP2350`], [`ESP32S3`] |
//! | [`ControlBoardDescriptor`] | this crate | `CONTROL_BOARD_*` |
//! | [`MachineDescriptor`] | this crate | `MINIMINER_*`, [`HASHNODE`] |
//! | [`ubos_psu::PsuDescriptor`] | `ubos-psu` | [`ubos_psu::BMM_PSU`], [`ubos_psu::BFM_PSU`], and the one that [`forge_axe::forge_axe_psu`] returns for the PSU an EEPROM names |
//! | [`ubos_asic::ChipDescriptor`] | `ubos-asic` | one for each chip model, from [`ubos_asic::Chip::chip_descriptor`] |
//! | [`ubos_temperature::SensorDescriptor`] | `ubos-temperature` | none: the `temp` field of a hashboard lists the sensors |
//!
//! A chip, a sensor and a PSU each have a driver, and the descriptor is
//! the input of that driver, so it lives in the driver crate. The
//! descriptor of a PSU also names the builder of its driver, which is the
//! type parameter of a [`MachineDescriptor`], so a firmware builds the
//! driver that its machine names and no other. A hashboard, a control
//! board and a platform are parts of a machine with no driver of their
//! own, so they live here. This crate depends on the
//! driver crates, so a chip driver cannot name a hashboard, and it takes
//! a [`ubos_asic::ChainTopology`] in its place.
//!
//! The fan has no descriptor, because the output and tachometer traits
//! of `ubos-cooling` hold all that a binary configures. Mining identity
//! has none either, because [`HashboardDescriptor::mining_info`] builds
//! it for each board.

#![no_std]

pub mod control_board;
pub mod forge_axe;
pub mod front_panel;
pub mod hashboard;
pub mod machine;
pub mod platform;

pub use control_board::*;
pub use front_panel::*;
pub use hashboard::*;
pub use machine::*;
pub use platform::*;
