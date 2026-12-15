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

//! Unit tests for the hold.

use ubos_core::units::Temperature;

use super::*;

/// A fold of one sensor that reads `celsius` degrees.
const fn fold(celsius: i32) -> TempStats {
    let value = Temperature::from_celsius(celsius);
    TempStats {
        min: value,
        max: value,
        mean: value,
    }
}

#[test]
fn the_value_is_the_fold_of_the_newest_tick() {
    let mut filter = TempFilter::new();
    filter.hold(fold(70));
    filter.end_sample();
    filter.hold(fold(66));
    assert_eq!(filter.value(), Some(fold(66)));
}

#[test]
fn the_hottest_falls_on_the_tick_after_a_lower_fold() {
    let mut filter = TempFilter::new();
    for celsius in (40..100).rev() {
        filter.hold(fold(celsius));
        assert_eq!(filter.value(), Some(fold(celsius)));
        filter.end_sample();
    }
}

#[test]
fn a_silent_source_gives_none_after_the_hold() {
    let mut filter = TempFilter::new();
    filter.hold(fold(60));
    filter.end_sample();
    assert!(
        filter.value().is_some(),
        "one missed read keeps the reading"
    );
    filter.end_sample();
    assert!(filter.value().is_some(), "and so does a second");
    filter.end_sample();
    assert_eq!(filter.value(), None, "the third sample leaves it behind");
}

#[test]
fn a_fold_after_a_silence_is_the_value() {
    let mut filter = TempFilter::new();
    filter.hold(fold(90));
    for _ in 0..SAMPLES {
        filter.end_sample();
    }
    filter.hold(fold(50));
    assert_eq!(filter.value(), Some(fold(50)));
}
