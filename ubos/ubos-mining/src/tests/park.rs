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

//! The counters of the park: a request that a scope holds, and a worker
//! that leaves while it is parked.

use crate::fixture::park;

#[test]
fn a_held_park_lasts_until_its_last_request_drops() {
    let park = park();

    let outer = park.hold();
    let inner = park.hold();
    assert!(park.is_requested());

    // A config flash write inside an upload must not end the park of
    // the upload.
    drop(inner);
    assert!(park.is_requested());

    drop(outer);
    assert!(!park.is_requested());
}

#[test]
fn a_release_with_no_request_does_not_hide_the_next_request() {
    let park = park();

    park.release();
    park.request();

    assert!(park.is_requested());
}

#[test]
fn a_worker_that_leaves_while_parked_is_not_counted_as_parked() {
    let park = park();
    let _running = park.join();
    let _parked = park.join();
    park.enter();
    assert_eq!(park.parked_count(), 1);

    park.leave(true);

    // A count that stayed would report the worker that still runs as
    // parked, and a flash operation would start under it.
    assert_eq!(park.parked_count(), 0);
    assert!(park.has_workers());
    assert!(!park.is_parked());

    park.leave(false);
    assert!(!park.has_workers());
}
