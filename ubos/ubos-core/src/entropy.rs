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

//! The seeds a board draws at boot, in one shape for every platform crate
//! that builds it. The consumers are platform-neutral, so a platform
//! crate only fills the fields in from whatever entropy source the chip
//! has.

/// The seeds a board draws at boot: the embassy-net stack, the session
/// CSPRNG and the SV2 noise handshake take one field each.
pub struct Seeds {
    /// Seed the embassy-net stack takes when the board builds it.
    pub net: u64,
    /// Seed of the session CSPRNG, 256 bits from the entropy source of the
    /// chip.
    pub csprng: [u8; 32],
    /// Seed of the SV2 noise handshake, 256 bits drawn apart from `csprng`.
    pub sv2: [u8; 32],
}
