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
//! The miner is modeled as composed `const` data: every physical
//! component — asic chip, hashboard, PSU, temperature sensor,
//! control board, platform/MCU, machine — is described by a data
//! descriptor, and a [`MachineDescriptor`] composes them into the single
//! source of truth a firmware binary builds from. It ties the component
//! descriptors owned by the subsystem crates to the
//! [`ControlBoardDescriptor`] and [`PlatformDescriptor`] for the board
//! the firmware runs on.
//!
//! The descriptors are pure `const` data with no hardware dependency, so
//! the firmware binaries and the host runner build from the same
//! definitions. The one runtime value is the [`hardware::Identity`] that
//! a board reads at boot, which is data too and drives no hardware.
//! The firmware binary supplies only the typed peripheral bindings that
//! data cannot express; see
//! [The data / binding boundary](#the-data--binding-boundary).
//!
//! # Where each descriptor lives
//!
//! | Descriptor | Crate | Constants |
//! |------------|-------|-----------|
//! | [`HashboardDescriptor`] | this crate | [`BMM101_HASHBOARD`], [`BFMX4_HASHBOARD`], [`FORGE_AXE_HASHBOARD`] |
//! | [`PlatformDescriptor`] | this crate | [`RP2040`], [`RP2350`], [`ESP32S3`] |
//! | [`ControlBoardDescriptor`] | this crate | `CONTROL_BOARD_*` |
//! | [`MachineDescriptor`] | this crate | `MINIMINER_*`, [`HASHNODE`] |
//! | [`FrontPanelDescriptor`] | this crate | [`FRONT_PANEL_FORGE_AXE`] |
//! | [`hardware::Identity`] | this crate | [`hardware::Identity::EMPTY`], and the one each board builds at boot |
//! | [`ubos_psu::PsuDescriptor`] | `ubos-psu` | [`ubos_psu::BMM_PSU`], [`ubos_psu::BFM_PSU`], and the one that [`forge_axe::forge_axe_psu`] returns for the PSU an EEPROM names |
//! | [`ubos_asic::ChipDescriptor`] | `ubos-asic` | one for each chip model, from [`ubos_asic::Chip::chip_descriptor`] |
//! | [`ubos_temperature::SensorDescriptor`] | `ubos-temperature` | none: the `temp` field of a hashboard lists the sensors |
//!
//! A chip, a sensor and a PSU each have a driver, and the descriptor is
//! the input of that driver, so it lives in the driver crate. The
//! descriptor of a PSU also names the builder of its driver, which is the
//! one way to a driver. The type of that builder is the type parameter of
//! a [`MachineDescriptor`], because each supply builds a driver of its own
//! type, so a firmware builds the driver that its machine names and no
//! other: a firmware that pairs a machine with the driver of another
//! supply does not compile. A hashboard, a control board, a platform and
//! a front panel are parts of a machine with no driver of their own, so
//! they live here. This crate depends on those driver crates, so a chip
//! driver cannot name a hashboard, and it takes a
//! [`ubos_asic::ChainTopology`] in its place.
//!
//! The LCD is the other way around. `ubos-display` holds the display task
//! beside the drivers, and that task reads the state of the miner, which
//! `ubos-mining` builds from this crate. So `ubos-display` depends on this
//! crate, and a front panel names its controller with an [`LcdController`]
//! and holds no descriptor of it. `ubos-display` maps the name to what
//! its driver sends.
//!
//! The fan has no descriptor, because the output and tachometer traits
//! of `ubos-cooling` hold all that a binary configures. Mining identity
//! has none either, because [`HashboardDescriptor::mining_info`] builds
//! it for each board.
//!
//! # Contracts
//!
//! The items hold the contracts:
//!
//! - [`MAX_CHAINS`] is the ceiling on the chains of a machine.
//!   Its rustdoc says which tables take their size from it.
//! - [`MachineDescriptor`] says what `num_chains` counts.
//! - [`ubos_psu::PsuDescriptor`] says what the supply of a machine can do
//!   and names the builder of its driver. Its rustdoc holds the fields
//!   and what reads them.
//! - [`MachineDescriptor::psu_bus_frequency`] is the clock of the I2C bus
//!   that the PSU is on. The firmware builds the bus at it.
//! - [`MachineDescriptor::rail_fits_psu`] says whether the hashboard mines
//!   inside the output range of the PSU. One machine of each pair of
//!   hashboard and PSU asserts it at build time.
//! - A PSU reads its own temperature through its driver, and the PSU task
//!   submits the reading to thermal. The path is in `docs/METRICS.md`.
//!
//! # The data / binding boundary
//!
//! Embassy peripherals are singleton types (`Peri<'static, PIN_6>`) and
//! tasks are monomorphized, so pin and peripheral wiring is inherently
//! compile-time and type-level. What a descriptor field can be splits
//! three ways:
//!
//! - **Tier 1 — genuinely data (the descriptor):** i2c addresses (they
//!   go on the wire, never into a type), voltage/frequency bounds,
//!   chip/domain/chain counts, MAC family, HTTP pool sizes, event-log
//!   capacity, names. A chain count is data even though `ubos/` still
//!   sizes its per-chain tables to the fixed [`MAX_CHAINS`]
//!   ceiling rather than reading `num_chains` directly; see
//!   [Follow-up work](#follow-up-work-not-in-this-model-yet).
//! - **Tier 2 — data-shaped but the mechanism stays code:** GPIO can be
//!   type-erased (`p.PIN_6.degrade()`), so a descriptor could hold
//!   "reset = pin index 3", but the index only resolves through a
//!   board-authored table that names each singleton. Bus instances
//!   (`I2C0`/`I2C1`, PWM slices, DMA channels) are distinct types with
//!   no erased constructor and must be named in code.
//! - **Tier 3 — cannot be data under any scheme:** which HAL, which MCU,
//!   and driver types — e.g. the W6100 and W5500 Ethernet PHYs are
//!   different Rust types. Selecting between them by data means
//!   compiling both drivers into every image behind an `enum`/`dyn`
//!   plus a per-board table: more code and runtime dispatch for nothing.
//!
//! # One binary crate per control board
//!
//! Binaries stay one-per-control-board, not one-per-MCU, even where
//! boards share an MCU (rp2350 and bmm-pico are both RP2350A; hashnode's
//! RP2350B is the same Cortex-M33 core and target and reuses the same
//! [`PlatformDescriptor`] const). Same-MCU boards differ in Tier 2 (pins)
//! and Tier 3 (PHY type), so their difference lives in the binding/type
//! layer, not in data; two thin binaries are less code than one binary
//! carrying both PHY drivers.
//!
//! Each binary crate is a thin composition root — the irreducible "how"
//! that names types and singletons, and nothing else:
//!
//! ```text
//! // 1. init the HAL, extract peripherals                  (per MCU)
//! // 2. impl the hardware bindings: pins, buses, PHY, reset (per board)
//! // 3. name the machine it builds (the Forge Axe composes it at boot):
//! const MACHINE: MachineDescriptor<BmmPsu> = ubos_machine::MINIMINER_RP2350;
//! // 4. build the PSU driver that the machine names, over the board's bus:
//! ubos_psu::psu!(ubos_psu::BmmPsu, Device);
//! let psu = psu::init(&MACHINE.psu, I2cDevice::new(bus));
//! ```
//!
//! The descriptor declares *what* the machine is; the binding supplies
//! the typed handles. Everything expressible as data is data; the
//! binding is the small honest residue.
//!
//! # Follow-up work (not in this model yet)
//!
//! - **Runtime auto-detection** of attached hashboards / PSU / control
//!   board, and a **generic machine builder** that spawns tasks from a
//!   [`MachineDescriptor`] plus a `HardwareBindings` trait — the
//!   formalized binding seam. The per-platform support crates now hold the
//!   shareable per-MCU work: `ubos-rp`, `ubos-esp32` and
//!   `ubos-build`. The builder no longer has to hoist it. The Forge Axe
//!   picks its hashboard, PSU and control board from their EEPROMs at
//!   boot: see "Forge Axe boards" in [`ubos_eeprom::forge`].
//! - **`MAX_CHAINS` is a fixed ceiling, not a per-machine size.** Every
//!   per-chain table in `ubos/` — the chain accounting in `ubos-mining`,
//!   the hashboard serial vector in `ubos-api`, the work receiver budget
//!   in `stratum-client` — is sized to [`MAX_CHAINS`] rather
//!   than to a given machine's own `num_chains` count, so a one-chain machine
//!   still carries the three-chain tables. Sizing each table from the
//!   descriptor's `num_chains` field instead, so a board pays only for the
//!   chains it has, is the remaining refactor.
//! - **New control boards.** The [`PlatformDescriptor`] shape
//!   anticipates them.

#![no_std]

pub mod control_board;
pub mod forge_axe;
pub mod front_panel;
pub mod hardware;
pub mod hashboard;
pub mod machine;
pub mod platform;

pub use control_board::*;
pub use front_panel::*;
pub use hashboard::*;
pub use machine::*;
pub use platform::*;
