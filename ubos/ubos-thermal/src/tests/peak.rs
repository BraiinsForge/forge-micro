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

//! Unit tests for [`super::Peak`].

use ubos_core::units::Temperature;

use super::{Peak, RELEASE_DIVISOR};
use crate::TempStats;

fn celsius(celsius: i32) -> Temperature {
    Temperature::from_celsius(celsius)
}

/// Read every member of `peak` once, in key order.
fn pass(peak: &mut Peak, readings: &[i32]) {
    for (key, &reading) in (0..).zip(readings) {
        peak.record(key, celsius(reading));
    }
}

fn max(peak: &Peak) -> Temperature {
    peak.stats().expect("a member answered").max
}

#[test]
fn a_group_with_no_reading_answers_nothing() {
    assert_eq!(Peak::new().stats(), None);
}

#[test]
fn the_first_pass_answers_its_hottest_and_its_mean_so_far() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    assert_eq!(
        peak.stats(),
        Some(TempStats {
            min: celsius(60),
            max: celsius(80),
            mean: celsius(70),
        })
    );
}

#[test]
fn a_hotter_reading_raises_the_peak_at_once() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    peak.record(0, celsius(95));
    assert_eq!(max(&peak), celsius(95));
}

#[test]
fn cooler_readings_inside_a_pass_do_not_lower_the_peak() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80, 70]);
    // The next pass reads the cool members first.
    peak.record(0, celsius(50));
    peak.record(1, celsius(50));
    assert_eq!(max(&peak), celsius(80));
}

#[test]
fn a_cooler_pass_lowers_the_peak_by_part_of_the_drop() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    pass(&mut peak, &[60, 72]);
    // The second pass ends when its first member answers again.
    peak.record(0, celsius(60));
    let fallen = celsius(80).millicelsius() - max(&peak).millicelsius();
    assert_eq!(
        fallen,
        8_000 / i32::try_from(RELEASE_DIVISOR).expect("a small divisor")
    );
}

#[test]
fn the_peak_reaches_a_steady_cooler_group() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    for _ in 0..40 {
        pass(&mut peak, &[60, 72]);
    }
    assert_eq!(max(&peak), celsius(72));
}

#[test]
fn a_member_that_stops_answering_fades_from_the_peak() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 70, 90]);
    // Member 2 is silent from here on.
    for _ in 0..40 {
        pass(&mut peak, &[60, 70]);
    }
    assert_eq!(max(&peak), celsius(70));
}

#[test]
fn a_pass_ends_whatever_the_order_of_the_members() {
    let mut peak = Peak::new();
    // The sensors of a hashboard, in the order of the table of a board.
    for _ in 0..40 {
        peak.record(0x4E, celsius(50));
        peak.record(0x48, celsius(40));
        peak.record(0x49, celsius(45));
    }
    assert_eq!(
        peak.stats(),
        Some(TempStats {
            min: celsius(40),
            max: celsius(50),
            mean: celsius(45),
        })
    );
}

#[test]
fn the_mean_is_that_of_the_last_complete_pass() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    // A pass in progress that has read only its cool member.
    peak.record(0, celsius(40));
    assert_eq!(peak.stats().map(|stats| stats.mean), Some(celsius(70)));
}

#[test]
fn the_coolest_is_that_of_the_last_complete_pass() {
    let mut peak = Peak::new();
    pass(&mut peak, &[60, 80]);
    // A pass in progress that has read only its cool member.
    peak.record(0, celsius(40));
    assert_eq!(peak.stats().map(|stats| stats.min), Some(celsius(60)));
    peak.record(1, celsius(70));
    peak.record(0, celsius(50));
    assert_eq!(peak.stats().map(|stats| stats.min), Some(celsius(40)));
}

#[test]
fn a_group_of_one_member_follows_its_reading_down_in_steps() {
    let mut peak = Peak::new();
    peak.record(0, celsius(80));
    peak.record(0, celsius(60));
    // The pass of the cooler reading ends with the reading after it.
    assert_eq!(max(&peak), celsius(80));
    peak.record(0, celsius(60));
    let first = max(&peak);
    assert!(first < celsius(80) && first > celsius(60), "{first:?}");
    for _ in 0..40 {
        peak.record(0, celsius(60));
    }
    assert_eq!(max(&peak), celsius(60));
}

#[test]
fn a_peak_is_in_its_first_pass_until_a_member_answers_again() {
    let mut peak = Peak::new();
    assert!(peak.in_first_pass());
    pass(&mut peak, &[60, 80]);
    assert!(peak.in_first_pass());
    peak.record(0, celsius(70));
    assert!(!peak.in_first_pass());
}
