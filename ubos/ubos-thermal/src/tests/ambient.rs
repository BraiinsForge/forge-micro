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

//! Unit tests for the filter of the ambient temperature.

use super::*;

const fn degrees(celsius: i32) -> Temperature {
    Temperature::from_celsius(celsius)
}

/// One sample with one reading of `celsius` degrees.
fn sample(filter: &mut AmbientFilter, celsius: i32) {
    filter.update(degrees(celsius));
    filter.end_sample();
}

#[test]
fn first_reading_is_the_value() {
    let mut filter = AmbientFilter::new();
    assert_eq!(filter.value(), None);
    filter.update(degrees(43));
    assert_eq!(filter.value(), Some(degrees(43)));
}

#[test]
fn reading_that_changes_between_two_steps_gives_a_value_between_them() {
    let mut filter = AmbientFilter::new();
    // The air stands a quarter of the way from 43 C to 44 C.
    for second in 0..600 {
        sample(&mut filter, if second % 4 == 0 { 44 } else { 43 });
    }
    let value = filter.value().expect("a reading is in").celsius_f64();
    assert!((value - 43.25).abs() < 0.05, "the value is {value}");
}

#[test]
fn value_follows_a_step_of_the_air() {
    let mut filter = AmbientFilter::new();
    sample(&mut filter, 20);
    for _ in 0..300 {
        sample(&mut filter, 30);
    }
    let value = filter.value().expect("a reading is in").celsius_f64();
    assert!((value - 30.0).abs() < 0.01, "the value is {value}");
}

#[test]
fn value_is_half_a_degree_behind_air_that_heats_by_a_degree_in_a_minute() {
    let mut filter = AmbientFilter::new();
    let mut air = 20.0;
    for _ in 0..600 {
        filter.update(Temperature::from_celsius_f64(air));
        filter.end_sample();
        air += 1.0 / 60.0;
    }
    let behind = air - filter.value().expect("a reading is in").celsius_f64();
    assert!(
        (behind - 0.5).abs() < 0.05,
        "the value is {behind} C behind"
    );
}

#[test]
fn reading_stays_for_its_sample_and_the_two_after() {
    let mut filter = AmbientFilter::new();
    filter.update(degrees(25));
    for _ in 0..SAMPLES - 1 {
        filter.end_sample();
        assert_eq!(filter.value(), Some(degrees(25)));
    }
    filter.end_sample();
    assert_eq!(filter.value(), None);
}

#[test]
fn first_reading_after_a_silence_is_the_value() {
    let mut filter = AmbientFilter::new();
    filter.update(degrees(25));
    for _ in 0..SAMPLES {
        filter.end_sample();
    }
    filter.update(degrees(40));
    assert_eq!(filter.value(), Some(degrees(40)));
}

#[test]
fn sample_with_two_readings_counts_once_and_with_the_hotter() {
    let mut filter = AmbientFilter::new();
    for _ in 0..300 {
        filter.update(degrees(40));
        filter.update(degrees(30));
        filter.end_sample();
    }
    let value = filter.value().expect("a reading is in").celsius_f64();
    assert!((value - 40.0).abs() < 0.01, "the value is {value}");
}

#[test]
fn value_follows_in_time_when_the_sensor_misses_each_second_sample() {
    let mut every = AmbientFilter::new();
    let mut second = AmbientFilter::new();
    sample(&mut every, 20);
    sample(&mut second, 20);
    for tick in 0..30 {
        every.update(degrees(30));
        every.end_sample();
        if tick % 2 == 1 {
            second.update(degrees(30));
        }
        second.end_sample();
    }
    let every = every.value().expect("a reading is in").celsius_f64();
    let second = second.value().expect("a reading is in").celsius_f64();
    assert!((every - second).abs() < 0.01, "{every} C and {second} C");
}
