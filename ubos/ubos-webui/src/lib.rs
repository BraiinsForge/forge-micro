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

//! Web-UI handler for the firmware (Preact build).
//!
//! Owns the dashboard SPA HTML, login form, and logout handler. The REST
//! API surface (`/api/*`) shares the listener and lives in `ubos-api`,
//! and the listener's own tuning lives in `ubos-http`. mDNS announces
//! `_http._tcp` via `WEBUI_SERVICE`.
//!
//! This crate owns the pages and the logos. The module doc of `build.rs`
//! describes how the build compresses the pages, and its `icon_data_uri`
//! why the tab icon rides inside each page. The module doc of
//! [`dashboard`] lists the routes. `brand/README.md` at the workspace
//! root gives the cost that the Forge brand accepts on Safari.
#![no_std]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

mod assets;
pub mod dashboard;

pub use assets::{DASHBOARD_LOGO_SVG_GZ, INDEX_HTML_GZ, LOGIN_HTML_GZ, LOGIN_LOGO_SVG_GZ};
pub use dashboard::{DashboardService, WEBUI_SERVICE, seed_webui_credentials};

#[cfg(test)]
#[path = "tests/time_stubs.rs"]
mod test_time_stubs;
