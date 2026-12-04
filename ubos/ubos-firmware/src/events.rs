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
use ubos_events::EventDef;

/// Per-crate event catalogs of the open crates, which the events
/// `/catalog` endpoint serves so the browser can decode records into
/// text. One list for every board; a board adds its own through
/// [`Catalogs`].
const EVENT_REGISTRY: &[&[EventDef]] = &[
    ubos_config::events::CATALOG,
    ubos_thermal::events::CATALOG,
    ubos_temperature::events::CATALOG,
    ubos_eeprom::events::CATALOG,
    ubos_mining::events::CATALOG,
    ubos_metrics::events::CATALOG,
    ubos_psu::events::CATALOG,
    ubos_manager::events::CATALOG,
    ubos_api::events::CATALOG,
    ubos_auth::events::CATALOG,
    ubos_net::events::CATALOG,
    stratum_client::events::CATALOG,
    crate::boot::events::CATALOG,
];

// FNV-1a slug hashes must not collide across crates, or the decode table would
// silently merge two events. Checked here, where the full registry is visible.
const _: () = assert!(
    ubos_events::codes_unique(EVENT_REGISTRY),
    "duplicate event code across catalogs"
);

/// The event catalogs of one board, which its crates declare and the open
/// list does not hold.
///
/// `new` is the one constructor, so no board skips its code check.
pub struct Catalogs(&'static [&'static [EventDef]]);

impl Catalogs {
    /// Wraps the catalogs of a board.
    ///
    /// # Panics
    ///
    /// Panics when a code occurs twice in the open list and the board list
    /// together. In a `static` that stops the build.
    #[must_use]
    pub const fn new(board: &'static [&'static [EventDef]]) -> Self {
        assert!(
            ubos_events::codes_unique_with(EVENT_REGISTRY, board),
            "duplicate event code across catalogs"
        );
        Self(board)
    }
}

/// Install the event ring over `backing` and the decode table beside it,
/// and record `boot` as the first event of this boot.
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
    static NO_BOARD: Catalogs = Catalogs::new(&[]);
    install_with(backing, &NO_BOARD, boot);
}

/// [`install`] with the catalogs of the board added to the decode table.
pub fn install_with<const N: usize>(
    backing: &'static mut ubos_events::RetainedRing<N>,
    board: &'static Catalogs,
    boot: Boot,
) {
    ubos_events::set_catalogs(EVENT_REGISTRY, board.0);
    ubos_events::init(backing, ubos_net::wall_clock_secs);
    crate::boot::record(boot);
}
