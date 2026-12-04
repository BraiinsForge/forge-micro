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

//! Tests of the cause that the runner gives a failed connect.

use super::*;

#[test]
fn a_failed_connect_maps_to_the_cause_of_its_stage() {
    assert_eq!(
        connect_error(&net::StratumConnectError::DnsQueryFailed),
        ConnectError::Dns
    );
    assert_eq!(
        connect_error(&net::StratumConnectError::ConnectFailed),
        ConnectError::Tcp
    );
}
