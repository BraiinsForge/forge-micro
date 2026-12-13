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

//! Unit tests for the missing control temperature flag.

use super::*;

fn flag(watch: &FlagWatch) -> bool {
    watch.try_get().expect("the flag was published")
}

#[test]
fn the_flag_starts_set_and_a_reading_clears_it() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut missing = Missing::new(&WATCH);
    missing.publish();
    assert!(flag(&WATCH));
    missing.on_tick(true);
    assert!(!flag(&WATCH));
}

#[test]
fn an_empty_tick_sets_the_flag() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut missing = Missing::new(&WATCH);
    missing.on_tick(true);
    assert!(!flag(&WATCH));
    missing.on_tick(false);
    assert!(flag(&WATCH));
}

#[test]
fn a_subscriber_wakes_once_for_each_edge() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut missing = Missing::new(&WATCH);
    let mut receiver = WATCH.receiver().expect("a free receiver");
    missing.publish();
    assert_eq!(receiver.try_changed(), Some(true));
    missing.on_tick(false);
    assert_eq!(receiver.try_changed(), None);
    missing.on_tick(true);
    assert_eq!(receiver.try_changed(), Some(false));
    missing.on_tick(true);
    assert_eq!(receiver.try_changed(), None);
    missing.on_tick(false);
    assert_eq!(receiver.try_changed(), Some(true));
}
