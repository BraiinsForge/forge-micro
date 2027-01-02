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

use core::cell::Cell;
use core::net::Ipv4Addr;
use core::pin::pin;

use embassy_futures::poll_once;
use embassy_time::MockDriver;
use static_cell::StaticCell;

use super::{
    ADDRESS_POLL_INTERVAL, HOSTNAME_SUFFIX_LEN, address_changed, compose_hostname_configured,
};

const BASE: &str = "ab";
const BASE_LEN: usize = 2;
const CAP: usize = BASE_LEN + HOSTNAME_SUFFIX_LEN;

#[test]
fn empty_configured_returns_composed() {
    static CELL: StaticCell<heapless::String<CAP>> = StaticCell::new();
    let hostname = compose_hostname_configured::<CAP, BASE_LEN>("", BASE, 0xef, &CELL);
    assert!(
        hostname.contains(BASE),
        "expected base in hostname, got {hostname}"
    );
    assert!(
        hostname.contains("ef"),
        "expected hex suffix in hostname, got {hostname}"
    );
}

#[test]
fn short_configured_returned_verbatim() {
    static CELL: StaticCell<heapless::String<CAP>> = StaticCell::new();
    let hostname = compose_hostname_configured::<CAP, BASE_LEN>("hello", BASE, 0x01, &CELL);
    assert_eq!(hostname, "hello");
}

#[test]
fn over_long_configured_falls_back_to_composed() {
    static CELL: StaticCell<heapless::String<CAP>> = StaticCell::new();
    let hostname = compose_hostname_configured::<CAP, BASE_LEN>("toolong", BASE, 0xab, &CELL);
    assert!(
        hostname.contains(BASE),
        "expected fallback to composed hostname, got {hostname}",
    );
    assert!(
        hostname.contains("ab"),
        "expected hex suffix in fallback hostname, got {hostname}"
    );
}

// One test holds every step, because the tests of this binary share the
// mock clock.
#[test]
fn a_run_ends_only_when_the_announced_address_is_gone() {
    const ANNOUNCED: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);
    const OTHER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 50);

    for next in [Some(OTHER), None] {
        let current = Cell::new(Some(ANNOUNCED));
        let mut changed = pin!(address_changed(ANNOUNCED, || current.get()));
        assert!(poll_once(changed.as_mut()).is_pending());

        MockDriver::get().advance(ADDRESS_POLL_INTERVAL);
        assert!(
            poll_once(changed.as_mut()).is_pending(),
            "the same address must not end the run"
        );

        current.set(next);
        MockDriver::get().advance(ADDRESS_POLL_INTERVAL);
        assert!(
            poll_once(changed.as_mut()).is_ready(),
            "{next:?} must end the run"
        );
    }
}
