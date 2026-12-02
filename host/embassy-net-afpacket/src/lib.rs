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

//! `embassy-net` driver over a Linux `AF_PACKET`/`SOCK_RAW` socket bound
//! to an existing interface, so a host-side stack sends and receives raw
//! Ethernet frames on a real NIC.
//!
//! The host kernel keeps processing ingress frames on that interface in
//! parallel with this driver, so point it at a NIC with no IPv4
//! configured, or at one end of a veth pair.

#![warn(missing_docs)]
// libc FFI: every `as` cast below is bounded by the kernel ABI.
// Module-scope allow keeps the call sites readable.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod device;
mod socket;

pub use device::{AfPacketDevice, RxToken, TxToken};
pub use socket::AfPacket;
