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

//! Unit tests for the published temperatures.

/// The I2C address of the sensor that the hashboard readings name.
const SENSOR: u8 = 0x48;

use super::*;
use crate::TempStats;
use ubos_config::Source;
use ubos_core::index::HashboardIndex;

/// Samples that end with no reading, which is enough for a reading
/// before them to leave the hold.
const SILENT_SAMPLES: usize = 3;

const fn reading(source: TempSource, celsius: i32) -> Reading {
    Reading {
        source,
        value: Temperature::from_celsius(celsius),
    }
}

const fn stats(min: i32, mean: i32, max: i32) -> TempStats {
    TempStats {
        min: Temperature::from_celsius(min),
        max: Temperature::from_celsius(max),
        mean: Temperature::from_celsius(mean),
    }
}

/// The value that `watch` carries, with a panic when nothing was
/// published to it.
fn published(watch: &TempWatch) -> Option<Temperature> {
    watch.try_get().expect("a value was published")
}

#[test]
fn each_reading_reaches_the_watch_of_its_source() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    let chain = HashboardIndex(0);
    temperatures.update_dies(stats(80, 80, 80));
    temperatures.update(reading(TempSource::hashboard(chain, SENSOR), 60));
    temperatures.update(reading(TempSource::Ambient, 25));
    temperatures.sample_hashboards();
    temperatures.publish(&WATCHES);
    let degrees = |celsius| Some(Temperature::from_celsius(celsius));
    assert_eq!(
        WATCHES.filtered.try_get().flatten(),
        Some(TempSample {
            chip: Some(stats(80, 80, 80)),
            hashboard: Some(stats(60, 60, 60)),
        })
    );
    assert_eq!(published(&WATCHES.ambient), degrees(25));
}

#[test]
fn the_sample_carries_the_hottest_and_the_mean_of_a_kind() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update(reading(
        TempSource::hashboard(HashboardIndex(0), SENSOR),
        80,
    ));
    temperatures.update(reading(
        TempSource::hashboard(HashboardIndex(0), SENSOR + 1),
        70,
    ));
    // Each hashboard counts once in the mean.
    temperatures.update(reading(
        TempSource::hashboard(HashboardIndex(1), SENSOR),
        60,
    ));
    temperatures.sample_hashboards();
    temperatures.publish(&WATCHES);
    assert_eq!(
        WATCHES.filtered.try_get().flatten(),
        Some(TempSample {
            chip: None,
            hashboard: Some(TempStats {
                min: Temperature::from_celsius(60),
                max: Temperature::from_celsius(80),
                mean: Temperature::from_millicelsius(67_500),
            }),
        })
    );
}

#[test]
fn a_hashboard_that_misses_a_tick_stays_in_the_sample_for_its_hold() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    let hot = TempSource::hashboard(HashboardIndex(0), SENSOR);
    let cool = TempSource::hashboard(HashboardIndex(1), SENSOR);
    let hottest_of_a_tick = |temperatures: &mut Temperatures| {
        temperatures.update(reading(cool, 50));
        temperatures.sample_hashboards();
        temperatures.publish(&WATCHES);
        temperatures.end_sample();
        let sample = WATCHES.filtered.try_get().flatten();
        sample
            .and_then(|sample| sample.hashboard)
            .map(|stats| stats.max)
    };
    temperatures.update(reading(hot, 60));
    for _ in 0..SILENT_SAMPLES {
        assert_eq!(
            hottest_of_a_tick(&mut temperatures),
            Some(Temperature::from_celsius(60))
        );
    }
    assert_eq!(
        hottest_of_a_tick(&mut temperatures),
        Some(Temperature::from_celsius(50))
    );
}

#[test]
fn a_sample_with_neither_kind_inside_its_hold_is_none() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update_dies(stats(80, 80, 80));
    for _ in 0..SILENT_SAMPLES {
        temperatures.end_sample();
    }
    temperatures.publish(&WATCHES);
    assert_eq!(WATCHES.filtered.try_get(), Some(None));
}

#[test]
fn a_reading_with_no_filter_reaches_no_watch() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update(reading(TempSource::ControlBoard, 50));
    temperatures.update(reading(TempSource::Mcu, 50));
    temperatures.publish(&WATCHES);
    assert_eq!(WATCHES.filtered.try_get(), Some(None));
    assert_eq!(published(&WATCHES.ambient), None);
}

#[test]
fn a_silent_source_publishes_none() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update(reading(TempSource::Ambient, 25));
    for _ in 0..SILENT_SAMPLES {
        temperatures.end_sample();
    }
    temperatures.publish(&WATCHES);
    assert_eq!(published(&WATCHES.ambient), None);
}

/// A target that follows `source`. Thermal reads no setpoint, so any
/// temperature serves.
const fn target(source: Source) -> ControlTarget {
    ControlTarget {
        source,
        temp: Temperature::from_celsius(0),
    }
}

#[test]
fn the_control_temperature_is_the_hottest_of_the_kind_of_the_target() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    let chain = HashboardIndex(0);
    temperatures.update_dies(stats(70, 80, 90));
    temperatures.update(reading(TempSource::hashboard(chain, SENSOR), 60));
    temperatures.sample_hashboards();
    let control = |source, celsius| ControlTemperature {
        source,
        temp: Some(Temperature::from_celsius(celsius)),
    };

    temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(WATCHES.control.try_get(), Some(control(Source::Chip, 90)));
    // The hashboard, even beside a hotter die.
    temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    assert_eq!(
        WATCHES.control.try_get(),
        Some(control(Source::Hashboard, 60))
    );
}

#[test]
fn the_control_temperature_is_none_without_a_reading_of_the_target_kind() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update_dies(stats(90, 90, 90));

    // The die is never handed to a target that follows the hashboard.
    temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    assert_eq!(
        WATCHES.control.try_get().and_then(|control| control.temp),
        None
    );

    // The chip reading has left its hold.
    for _ in 0..SILENT_SAMPLES {
        temperatures.end_sample();
    }
    temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(
        WATCHES.control.try_get().and_then(|control| control.temp),
        None
    );
}

/// One tick in which the hottest die reads `celsius` and the target
/// follows the chips. It returns the control temperature of the tick.
fn die_tick(temperatures: &mut Temperatures, watches: &Watches, celsius: i32) -> Option<f64> {
    temperatures.update_dies(stats(celsius, celsius, celsius));
    let control = temperatures.publish_control(target(Source::Chip), watches);
    temperatures.end_sample();
    control.temp.map(Temperature::celsius_f64)
}

#[test]
fn the_first_reading_is_the_control_temperature() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    assert_eq!(die_tick(&mut temperatures, &WATCHES, 80), Some(80.0));
}

#[test]
fn a_reading_that_changes_by_a_degree_on_each_tick_moves_the_control_temperature_by_less() {
    /// The most that one tick may move the control temperature, in
    /// degrees.
    const MOST: f64 = 0.3;
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    let mut last = die_tick(&mut temperatures, &WATCHES, 60).expect("a die is in");
    for tick in 0..60 {
        let now = die_tick(&mut temperatures, &WATCHES, 60 + tick % 2).expect("a die is in");
        assert!((now - last).abs() < MOST, "{last} C, then {now} C");
        last = now;
    }
}

#[test]
fn a_step_of_the_reading_is_nine_tenths_done_after_nine_ticks() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    die_tick(&mut temperatures, &WATCHES, 60);
    let mut control = None;
    for _ in 0..9 {
        control = die_tick(&mut temperatures, &WATCHES, 70);
    }
    let control = control.expect("a die is in");
    assert!((69.0..70.0).contains(&control), "the value is {control} C");
}

#[test]
fn a_held_fold_counts_on_each_tick_of_its_hold() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    die_tick(&mut temperatures, &WATCHES, 60);
    die_tick(&mut temperatures, &WATCHES, 70);
    // No die came in this tick, and the 70 C of the last one still stands.
    let control = temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(control.temp, Some(Temperature::from_millicelsius(64_375)));
}

#[test]
fn a_new_kind_of_the_target_starts_the_low_pass_anew() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    die_tick(&mut temperatures, &WATCHES, 90);
    temperatures.update(reading(
        TempSource::hashboard(HashboardIndex(0), SENSOR),
        60,
    ));
    temperatures.sample_hashboards();
    let control = temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    assert_eq!(control.temp, Some(Temperature::from_celsius(60)));
}

#[test]
fn a_new_kind_of_the_target_starts_from_the_fold_that_its_filter_holds() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update_dies(stats(70, 80, 90));
    temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    temperatures.end_sample();
    // No die came in this tick, and the dies of the last one are held.
    let control = temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(control.temp, Some(Temperature::from_celsius(90)));
}

#[test]
fn a_new_kind_of_the_target_gives_no_value_past_the_hold_of_its_filter() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update_dies(stats(70, 80, 90));
    // The target takes the chips on the last tick that holds their dies.
    for _ in 1..SILENT_SAMPLES {
        temperatures.publish_control(target(Source::Hashboard), &WATCHES);
        temperatures.end_sample();
    }
    let control = temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(control.temp, Some(Temperature::from_celsius(90)));
    temperatures.end_sample();
    let control = temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(control.temp, None, "the dies left their hold");
}

#[test]
fn a_reading_after_the_hold_of_a_new_kind_ends_sets_the_control_temperature() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update_dies(stats(70, 80, 90));
    // The target takes the chips on the last tick that holds their dies.
    for _ in 1..SILENT_SAMPLES {
        temperatures.publish_control(target(Source::Hashboard), &WATCHES);
        temperatures.end_sample();
    }
    temperatures.publish_control(target(Source::Chip), &WATCHES);
    temperatures.end_sample();
    temperatures.publish_control(target(Source::Chip), &WATCHES);
    temperatures.end_sample();
    assert_eq!(die_tick(&mut temperatures, &WATCHES, 50), Some(50.0));
}

#[test]
fn a_rail_cut_starts_the_low_pass_of_a_chip_target_anew() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    die_tick(&mut temperatures, &WATCHES, 90);
    temperatures.forget_dies();
    let control = temperatures.publish_control(target(Source::Chip), &WATCHES);
    assert_eq!(control.temp, None, "no die from before the cut stays");
    temperatures.end_sample();
    assert_eq!(die_tick(&mut temperatures, &WATCHES, 50), Some(50.0));
}

#[test]
fn a_rail_cut_keeps_the_low_pass_of_a_hashboard_target() {
    static WATCHES: Watches = Watches::new();
    let mut temperatures = Temperatures::new();
    temperatures.update(reading(
        TempSource::hashboard(HashboardIndex(0), SENSOR),
        60,
    ));
    temperatures.sample_hashboards();
    temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    temperatures.forget_dies();
    let control = temperatures.publish_control(target(Source::Hashboard), &WATCHES);
    assert_eq!(control.temp, Some(Temperature::from_celsius(60)));
}

#[test]
fn a_hashboard_that_answers_after_an_outage_starts_its_peak_anew() {
    let _clock = crate::test_support::clock();
    let mut temperatures = Temperatures::new();
    let source = TempSource::hashboard(HashboardIndex(0), SENSOR);
    temperatures.update(reading(source, 85));
    embassy_time::MockDriver::get().advance(crate::chain::RESTART_PAUSE);
    temperatures.update(reading(source, 45));
    assert_eq!(
        temperatures.hashboards[0].stats().map(|stats| stats.max),
        Some(Temperature::from_celsius(45))
    );
}
