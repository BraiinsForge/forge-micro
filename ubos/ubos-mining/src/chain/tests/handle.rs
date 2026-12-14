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

use super::*;
use ubos_metrics::value::Value;

#[test]
fn the_chips_found_are_a_constant_of_the_chain() {
    for found in [0, 1, 84] {
        let metric = chips_discovered(2, found);
        assert_eq!(metric.name(), "chips_discovered");
        assert!(matches!(metric.value(), Value::Count(count) if count == u64::from(found)));
    }
}

#[test]
fn a_park_counts_as_now_for_the_longest_hold_and_no_longer() {
    static CHAIN: Handle = Handle::new(HashboardIndex(0), 1);
    let unbounded = Duration::from_secs(3600);
    assert_eq!(CHAIN.last_parked(unbounded), None, "the chain had no park");
    let before = Instant::now();
    CHAIN.set_parked(true);
    let began = CHAIN
        .last_parked(Duration::from_ticks(0))
        .expect("the chain is parked");
    assert!(before <= began && began <= Instant::now());
    let hold = Duration::from_secs(60);
    assert!(
        CHAIN.last_parked(hold) >= Some(began),
        "a young park is now"
    );
    assert!(CHAIN.last_parked(hold) < Some(began + hold));
    // A park older than the hold stays at the end of the hold.
    assert_eq!(CHAIN.last_parked(Duration::from_ticks(0)), Some(began));
    CHAIN.set_parked(false);
    let ended = CHAIN.last_parked(unbounded).expect("the chain had a park");
    assert!(began <= ended && ended <= Instant::now());
    assert_eq!(CHAIN.last_parked(Duration::from_ticks(0)), Some(ended));
}
