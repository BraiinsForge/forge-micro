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

//! The `defmt` logger of the test binary.
//!
//! An event of severity error stays in the build at the default log
//! level, and no board's logger is reachable from a host build, so the
//! binary carries one that discards every frame.

use defmt as _;

#[defmt::global_logger]
struct TestLogger;

// `defmt` needs a timestamp source next to the logger, and nothing
// decodes the frames.
defmt::timestamp!("{=u32}", 0);

// Safety: the logger keeps no state and drops every byte, so no two
// contexts reach anything in common.
unsafe impl defmt::Logger for TestLogger {
    fn acquire() {}

    unsafe fn flush() {}

    unsafe fn release() {}

    unsafe fn write(_bytes: &[u8]) {}
}
