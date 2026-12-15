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
