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

//! Tests for `parse_version`, which turns the build-time version string
//! into the number the OTA status reports.

use super::parse_version;

#[test]
fn parses_a_decimal_version() {
    assert_eq!(parse_version("0"), 0);
    assert_eq!(parse_version("20261029"), 20_261_029);
    assert_eq!(parse_version("4294967295"), u32::MAX);
}

#[test]
#[should_panic(expected = "must not be empty")]
fn refuses_an_empty_version() {
    let _ = parse_version("");
}

#[test]
#[should_panic(expected = "must be decimal")]
fn refuses_a_version_that_is_not_decimal() {
    let _ = parse_version("1.2");
}
