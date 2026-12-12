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

//! Response types for the `/api/info` and `/api/system/*` surface,
//! serialized with `serde-json-core`.
//!
//! `/api/system/*` response structs derive `serde::Serialize` with
//! `#[serde(rename_all = "camelCase")]`. The schemas this crate owns live
//! in their own modules under this one; `MiningInfo`,
//! `ThermalInfo`, and `CoolingInfo` live in [`ubos_config`] (alongside the
//! bounds they carry) and are served at `/api/system/asic`,
//! `/api/system/thermal`, and `/api/system/cooling`.
//! Each board builds its `ThermalInfo` from its hashboard descriptor. A
//! dangerous range in it is `null` for a kind of reading that the board
//! does not measure. The temperature sensors of the hashboard and the chip
//! descriptor tell which kinds the board measures.

pub mod ack;
pub mod events;
pub mod generic_response;
pub mod info;
pub mod state;
pub mod system_info;
pub mod system_network;
pub mod system_scoreboard;
pub mod system_statistics;
pub mod system_temperature;

pub use ack::{Ack, OtaChunkAck};
pub use generic_response::GenericResponse;
pub use info::ApiInfo;
pub use system_info::SystemInfo;
pub use system_network::SystemNetwork;
pub use system_scoreboard::SystemScoreboardEntry;
pub use system_statistics::SystemStatistics;
pub use system_temperature::SystemTemperature;

/// Schema discriminator on every versioned response, so a machine client
/// knows it is talking to a ubos device. Clients dispatch on this string
/// rather than treating ubos as a reference-device; the minor bumps on
/// each schema-breaking change while pre-1.0.
pub const API_VARIANT: &str = "ubos-0.5";
