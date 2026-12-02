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

//! The gzipped pages and wordmarks that `build.rs` leaves in `OUT_DIR`,
//! embedded for the dashboard handler to serve.

/// Gzipped dashboard payload, built by `build.rs` from the Preact
/// project's `index` entry.
pub const INDEX_HTML_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz"));

/// Gzipped login-page payload, built by `build.rs` from the Preact
/// project's `login` entry.
pub const LOGIN_HTML_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/login.html.gz"));

/// Gzipped wordmark SVG of the dashboard, served at
/// `/dashboard-logo.svg` and taken from the brand directory the tree
/// declares as `UBOS_BRAND`.
pub const DASHBOARD_LOGO_SVG_GZ: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/dashboard-logo.svg.gz"));

/// Gzipped wordmark SVG of the login page, served at `/login-logo.svg`
/// and taken from the same brand directory.
pub const LOGIN_LOGO_SVG_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/login-logo.svg.gz"));
