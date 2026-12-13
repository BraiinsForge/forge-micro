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

//! Compile-time service-advertisement entries.
//!
//! The crate that owns a network-visible port declares its entry beside
//! that port, and the firmware composes its own list of references at the
//! [`run_mdns`](crate::run_mdns) call site. So the firmware alone decides
//! what the board advertises, with no linker contract and no startup copy.

/// One mDNS SRV + TXT advertisement.
///
/// Only strings fixed at build time belong here; the per-board `board`
/// and `mcu` pairs are appended by the responder at runtime.
pub struct ServiceEntry {
    /// DNS-SD service label; the responder appends the transport and the
    /// `.local.` suffix.
    pub service: &'static str,
    /// Port advertised in the SRV record.
    pub port: u16,
    /// TXT record keys, paired one-to-one with `txt_values`.
    pub txt_keys: &'static [&'static str],
    /// TXT record values, paired one-to-one with `txt_keys`.
    pub txt_values: &'static [&'static str],
}

/// Declare an mDNS service entry from the crate that owns the port.
///
/// Expands to a plain `const ServiceEntry` for the firmware to reference
/// in the slice it passes to [`run_mdns`](crate::run_mdns). The
/// constant takes the doc comment and the attributes that stand before
/// its visibility.
///
/// # Example
///
/// ```rust
/// const HTTP_PORT: u16 = 80;
///
/// ubos_mdns::declare_service!(
///     /// The dashboard, which a browser finds as an HTTP service.
///     pub HTTP_API_SERVICE = ubos_mdns::ServiceEntry {
///         service: "_http",
///         port: HTTP_PORT,
///         txt_keys: &["path"],
///         txt_values: &["/"],
///     }
/// );
/// ```
#[macro_export]
macro_rules! declare_service {
    ($(#[$meta:meta])* $vis:vis $name:ident = $value:expr) => {
        $(#[$meta])*
        $vis const $name: $crate::ServiceEntry = $value;
    };
}
