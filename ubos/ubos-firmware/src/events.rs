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

//! The user-facing event ring and the decode table that reads it back.

use ubos_api::Boot;

/// Install the event ring over `backing` and record `boot` as the first
/// event of this boot. The decode table needs no install, because
/// [`ubos_events::catalog`] reads it from the image.
///
/// Call this once at boot, before any task that records an event runs. The
/// backing store stays in the board crate, because its size follows that
/// board's capacity and its section placement follows what that MCU retains
/// across a warm reset. `boot` is what `capture_reset_diag` of the platform
/// returned.
///
/// The clock is [`ubos_net::wall_clock_secs`], which returns uptime before
/// NTP sync and Unix time after; the ring stores whichever it gets, without
/// recording which it was.
pub fn install<const N: usize>(backing: &'static mut ubos_events::RetainedRing<N>, boot: Boot) {
    ubos_events::init(backing, ubos_net::wall_clock_secs);
    crate::boot::record(boot);
    // The link stops two events of one name, so what is left is two names
    // with one hash. The decode table shows them as one event, which costs
    // a wrong text and is no reason to stop the board.
    if let Some(code) = ubos_events::duplicate_code(ubos_events::catalog()) {
        crate::boot::events::event_code_shared(code);
    }
}
