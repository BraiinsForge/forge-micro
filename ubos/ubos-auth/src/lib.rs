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

//! HTTP middleware shared by every handler crate, so the credential
//! store, the sessions and the CSRF tokens are one per firmware.

#![no_std]

// The host test binary links std for the `rusty-fork` macro.
#[cfg(test)]
extern crate std;

pub mod allow_list;
pub mod auth;
pub mod csprng;
pub mod csrf;
pub mod gate;
pub mod session;

pub use gate::{Policy, Rejection, check_csrf, gate_identity};

ubos_events::events! {
    default_credentials_used() warn = "Default credentials are in use. Change them",
    user_logged_in()           info = "User logged in",
    user_logged_out()          info = "User logged out",
    login_failed(count: u32)   warn = "{} logins failed",
    api_auth_failed(count: u32) warn = "{} requests failed to authenticate",
}

#[cfg(test)]
#[path = "tests/time_stubs.rs"]
mod test_time_stubs;
