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

//! Unit tests for the dangerous temperature flag.

use super::*;
use crate::TempSource;
use rusty_fork::rusty_fork_test;
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_events::{const_fnv1a, test_util};

const DANGEROUS: u32 = const_fnv1a("dangerous_temperature");
const CLEARED: u32 = const_fnv1a("dangerous_temperature_cleared");

const fn degrees(celsius: i32) -> Temperature {
    Temperature::from_celsius(celsius)
}

fn chip(celsius: i32) -> Reading {
    Reading {
        source: TempSource::chip(HashboardIndex(0), ChipAddress::One(0)),
        value: degrees(celsius),
    }
}

const fn dangerous() -> TemperatureDescriptor {
    TemperatureDescriptor {
        chip: Some(degrees(90)),
        hashboard: Some(degrees(80)),
    }
}

fn flag(watch: &FlagWatch) -> bool {
    watch.try_get().expect("the flag was published")
}

#[test]
fn a_reading_at_its_limit_sets_the_flag_and_one_below_does_not() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.on_reading(chip(89));
    assert_eq!(WATCH.try_get(), None);
    danger.on_reading(chip(90));
    assert!(flag(&WATCH));
}

#[test]
fn a_kind_with_no_limit_never_sets_the_flag() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    let ambient = Reading {
        source: TempSource::Ambient,
        value: degrees(200),
    };
    danger.on_reading(ambient);
    danger.set_limits(TemperatureDescriptor {
        chip: None,
        hashboard: Some(degrees(80)),
    });
    danger.on_reading(chip(200));
    assert_eq!(WATCH.try_get(), None);
}

/// The limits with the chip limit off.
const fn chip_off() -> TemperatureDescriptor {
    TemperatureDescriptor {
        chip: None,
        ..dangerous()
    }
}

#[test]
fn a_reading_over_a_limit_that_is_off_does_not_set_the_flag() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, chip_off());
    danger.on_reading(chip(200));
    assert_eq!(WATCH.try_get(), None);
    danger.set_limits(dangerous());
    danger.on_reading(chip(200));
    assert!(flag(&WATCH));
}

#[test]
fn a_set_flag_stays_set_when_its_limit_goes_off_until_the_acknowledge() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.on_reading(chip(95));
    danger.end_tick();
    danger.set_limits(chip_off());
    danger.on_reading(chip(95));
    danger.end_tick();
    assert!(flag(&WATCH));
    danger.acknowledge();
    assert!(!flag(&WATCH));
}

#[test]
fn a_hot_reading_sets_the_flag_at_once() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.publish();
    assert!(!flag(&WATCH));
    danger.on_reading(chip(95));
    assert!(flag(&WATCH));
}

#[test]
fn a_tick_with_no_hot_reading_keeps_the_flag() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.on_reading(chip(95));
    danger.end_tick();
    danger.on_reading(chip(20));
    danger.end_tick();
    assert!(flag(&WATCH), "a cool board does not start again on its own");
}

#[test]
fn the_acknowledge_clears_the_flag_and_a_hot_reading_sets_it_again() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.on_reading(chip(95));
    danger.end_tick();
    danger.acknowledge();
    assert!(!flag(&WATCH));
    danger.on_reading(chip(95));
    assert!(flag(&WATCH));
}

#[test]
fn the_acknowledge_leaves_the_flag_set_when_a_reading_at_its_limit_came_this_tick() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    danger.on_reading(chip(95));
    danger.end_tick();
    danger.on_reading(chip(95));
    danger.acknowledge();
    assert!(flag(&WATCH));
    danger.end_tick();
    danger.acknowledge();
    assert!(!flag(&WATCH));
}

#[test]
fn a_subscriber_wakes_once_for_each_edge() {
    static WATCH: FlagWatch = FlagWatch::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    let mut receiver = WATCH.receiver().expect("a free receiver");
    danger.on_reading(chip(95));
    assert_eq!(receiver.try_changed(), Some(true));
    danger.on_reading(chip(95));
    assert_eq!(receiver.try_changed(), None);
    danger.end_tick();
    danger.acknowledge();
    assert_eq!(receiver.try_changed(), Some(false));
    danger.acknowledge();
    assert_eq!(receiver.try_changed(), None);
}

#[test]
fn a_dropped_reading_at_its_limit_sets_the_flag_on_the_tick() {
    static WATCH: FlagWatch = FlagWatch::new();
    let dropped = Dropped::new();
    let mut danger = Danger::new(&WATCH, dangerous());
    dropped.record(chip(85));
    dropped.record(chip(91));
    dropped.record(chip(70));
    danger.on_dropped(&dropped);
    assert!(flag(&WATCH));
    assert_eq!(dropped.take(Source::Chip), None);
}

// The test installs the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn each_edge_of_the_flag_records_one_event_and_a_dropped_acknowledge_none() {
        static WATCH: FlagWatch = FlagWatch::new();
        test_util::install();
        let mut danger = Danger::new(&WATCH, dangerous());
        danger.acknowledge();
        danger.on_reading(chip(95));
        danger.on_reading(chip(96));
        danger.acknowledge();
        assert_eq!(test_util::codes_after(0), [DANGEROUS]);
        danger.end_tick();
        danger.acknowledge();
        danger.acknowledge();
        assert_eq!(test_util::codes_after(0), [DANGEROUS, CLEARED]);
    }
}
