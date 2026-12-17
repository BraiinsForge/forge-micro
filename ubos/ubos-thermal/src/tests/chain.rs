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
use crate::TempStats;
use crate::chain_readings::ChainReading;
use crate::test_support::clock;
use ubos_core::units::Temperature;

/// The sensor of a board and the readings it writes, leaked so each test
/// owns a table rather than sharing the board's own.
///
/// Holds the mock clock still for the test, because every sensor here
/// measures silence against `Instant::now` and the loop tests reset
/// that clock. The guard rides along so a test cannot take the sensor
/// without the clock.
fn sensor() -> (
    std::sync::MutexGuard<'static, ()>,
    ChainTemperature,
    ChainReadings,
) {
    let clock = clock();
    let table: &'static [ChainReading; MAX_CHAINS] = std::boxed::Box::leak(std::boxed::Box::new(
        [const { ChainReading::new() }; MAX_CHAINS],
    ));
    let readings = ChainReadings::new(table);
    let mut sensor = ChainTemperature::new();
    sensor.readings = readings;
    (clock, sensor, readings)
}

const FIRST: HashboardIndex = HashboardIndex(0);
const SECOND: HashboardIndex = HashboardIndex(1);
const CHIP: ChipAddress = ChipAddress::One(0);
const NEXT_CHIP: ChipAddress = ChipAddress::One(1);

const fn celsius(celsius: i32) -> Temperature {
    Temperature::from_celsius(celsius)
}

fn advance(time: Duration) {
    embassy_time::MockDriver::get().advance(time);
}

fn hottest(sensor: &mut ChainTemperature) -> Option<i32> {
    sensor.sample().map(|dies| dies.max.millicelsius())
}

// The second die of a chip ends the first pass of its chain.
fn record_past_the_first_pass(sensor: &mut ChainTemperature, chain: HashboardIndex, die: i32) {
    sensor.record(chain, CHIP, celsius(die));
    sensor.record(chain, CHIP, celsius(die));
}

#[test]
fn a_board_whose_chains_report_no_die_gives_no_sample() {
    let (_clock, mut sensor, _readings) = sensor();
    // This is a board before its first bring-up, and a board whose chips
    // report no die. Nothing owes a reading, however long it lasts.
    assert_eq!(sensor.sample(), None);
    advance(FIRST_PASS_ALLOWANCE * 3);
    assert_eq!(sensor.sample(), None);
}

#[test]
fn the_first_die_of_a_chain_starts_it() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(SECOND, CHIP, Temperature::from_millicelsius(55_500));
    // No other chip has answered, and the reading stands on the one that
    // did.
    assert_eq!(hottest(&mut sensor), Some(55_500));
}

#[test]
fn a_die_of_a_chain_beyond_the_slots_of_a_machine_is_ignored() {
    let (_clock, mut sensor, _readings) = sensor();
    let beyond = HashboardIndex::range(MAX_CHAINS + 1)
        .last()
        .expect("the range is not empty");
    sensor.record(beyond, CHIP, celsius(61));
    assert_eq!(sensor.sample(), None);
}

#[test]
fn a_reading_is_stamped_when_the_chip_answers_and_not_when_it_is_sampled() {
    let (_clock, mut sensor, _readings) = sensor();
    let answered = Instant::now();
    sensor.record(FIRST, CHIP, celsius(50));
    advance(Duration::from_secs(5));
    let _ = sensor.sample();
    assert_eq!(sensor.dies[0].last_answer(), Some(answered));
}

#[test]
fn the_sample_is_the_hottest_and_the_mean_die_of_every_started_chain() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    sensor.record(FIRST, NEXT_CHIP, celsius(63));
    sensor.record(SECOND, CHIP, celsius(72));

    // Each chain counts once in the mean of the board.
    assert_eq!(
        sensor.sample(),
        Some(TempStats {
            min: Temperature::from_millicelsius(60_000),
            max: Temperature::from_millicelsius(72_000),
            mean: Temperature::from_millicelsius(66_750),
        })
    );
    // Each chain's own hottest die feeds its dashboard column.
    assert_eq!(
        readings.hottest(HashboardIndex(0)),
        Some(Temperature::from_celsius(63))
    );
    assert_eq!(
        readings.hottest(HashboardIndex(1)),
        Some(Temperature::from_celsius(72))
    );
}

#[test]
fn the_readings_of_a_chain_are_the_hottest_and_the_mean_of_its_dies() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    sensor.record(FIRST, NEXT_CHIP, celsius(63));
    let _ = sensor.sample();
    assert_eq!(
        readings.dies(FIRST),
        Some(TempStats {
            min: celsius(60),
            max: celsius(63),
            mean: Temperature::from_millicelsius(61_500),
        })
    );
}

#[test]
fn a_chain_with_no_die_has_no_readings() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    let _ = sensor.sample();
    assert_eq!(readings.dies(SECOND), None);

    // A rail cut ends the dies of the chain that had one.
    sensor.forget_all();
    assert_eq!(readings.dies(FIRST), None);
}

#[test]
fn a_chain_that_never_reported_does_not_hold_the_others_back() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    advance(FIRST_PASS_ALLOWANCE);
    sensor.record(FIRST, CHIP, celsius(61));

    // Chain 1 has no die at all, so it was never started, and its
    // silence is no outage.
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(readings.hottest(HashboardIndex(1)), None);
}

#[test]
fn a_board_that_stops_gives_no_sample_and_starts_clean() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(90));
    assert_eq!(hottest(&mut sensor), Some(90_000));

    // A rail cut ends the dies of every chain.
    advance(FIRST_PASS_ALLOWANCE);
    for _ in 0..SAMPLES {
        assert_eq!(sensor.sample(), None);
    }
    assert_eq!(readings.hottest(HashboardIndex(0)), None);

    sensor.record(FIRST, CHIP, celsius(30));
    assert_eq!(hottest(&mut sensor), Some(30_000));
}

#[test]
fn a_chain_that_gives_no_die_after_a_rail_cut_does_not_hold_the_other_chain() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    sensor.record(SECOND, CHIP, celsius(70));
    let _ = sensor.sample();

    sensor.forget_all();
    assert_eq!(sensor.sample(), None);
    assert_eq!(readings.hottest(SECOND), None);

    // Only the first chain comes up again.
    sensor.record(FIRST, CHIP, celsius(30));
    advance(FIRST_PASS_ALLOWANCE);
    sensor.record(FIRST, CHIP, celsius(30));
    assert_eq!(hottest(&mut sensor), Some(30_000));
    assert_eq!(hottest(&mut sensor), Some(30_000));
    assert_eq!(readings.hottest(SECOND), None);
}

#[test]
fn a_die_after_a_pause_starts_the_peak_anew() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(90));
    let _ = sensor.sample();

    // The chain was powered off and on inside the time to forget it.
    advance(RESTART_PAUSE);
    sensor.record(FIRST, CHIP, celsius(40));
    assert_eq!(hottest(&mut sensor), Some(40_000));
}

#[test]
fn a_cooler_die_inside_a_pass_does_not_lower_the_peak() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(90));
    let _ = sensor.sample();
    advance(Duration::from_secs(1));
    sensor.record(FIRST, NEXT_CHIP, celsius(40));
    assert_eq!(hottest(&mut sensor), Some(90_000));
}

#[test]
fn a_hotter_die_raises_the_sample_at_once() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(40));
    sensor.record(FIRST, CHIP, celsius(55));
    assert_eq!(hottest(&mut sensor), Some(55_000));
    advance(Duration::from_secs(1));
    sensor.record(FIRST, CHIP, celsius(57));
    assert_eq!(hottest(&mut sensor), Some(57_000));
}

#[test]
fn a_chain_gives_its_peak_on_the_tick_that_follows_a_die() {
    let (_clock, mut sensor, readings) = sensor();
    record_past_the_first_pass(&mut sensor, FIRST, 61);
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(readings.hottest(FIRST), Some(celsius(61)));
}

#[test]
fn a_chain_past_its_first_pass_gives_nothing_on_a_tick_without_a_die() {
    let (_clock, mut sensor, _readings) = sensor();
    record_past_the_first_pass(&mut sensor, FIRST, 61);
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(sensor.sample(), None);
}

#[test]
fn a_first_pass_gives_its_peak_until_the_allowance_ends() {
    let (_clock, mut sensor, readings) = sensor();
    // The sweep of a bring-up reads each chip once.
    sensor.record(FIRST, CHIP, celsius(50));
    sensor.record(FIRST, NEXT_CHIP, celsius(52));
    let step = Duration::from_secs(1);
    let mut silence = Duration::from_secs(0);
    while silence < FIRST_PASS_ALLOWANCE {
        assert_eq!(hottest(&mut sensor), Some(52_000), "after {silence:?}");
        advance(step);
        silence += step;
    }
    assert_eq!(sensor.sample(), None);
    assert_eq!(readings.hottest(FIRST), None);
}

#[test]
fn the_second_die_of_a_chip_ends_the_allowance() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(50));
    sensor.record(FIRST, NEXT_CHIP, celsius(52));
    assert_eq!(hottest(&mut sensor), Some(52_000));
    assert_eq!(hottest(&mut sensor), Some(52_000));

    sensor.record(FIRST, CHIP, celsius(50));
    assert_eq!(hottest(&mut sensor), Some(52_000));
    assert_eq!(sensor.sample(), None);
}

#[test]
fn the_hottest_of_a_chain_stays_for_two_samples_without_a_die() {
    let (_clock, mut sensor, readings) = sensor();
    record_past_the_first_pass(&mut sensor, FIRST, 70);
    assert_eq!(hottest(&mut sensor), Some(70_000));
    for _ in 1..SAMPLES {
        assert_eq!(sensor.sample(), None);
        assert_eq!(readings.hottest(FIRST), Some(celsius(70)));
    }
    assert_eq!(sensor.sample(), None);
    assert_eq!(readings.hottest(FIRST), None);
}

#[test]
fn a_chain_that_stops_leaves_the_sample_and_the_other_chain_stays() {
    let (_clock, mut sensor, readings) = sensor();
    record_past_the_first_pass(&mut sensor, FIRST, 60);
    record_past_the_first_pass(&mut sensor, SECOND, 70);
    assert_eq!(hottest(&mut sensor), Some(70_000));

    // The hotter chain misses its ticks and stays for its window.
    for _ in 1..SAMPLES {
        sensor.record(FIRST, CHIP, celsius(60));
        assert_eq!(hottest(&mut sensor), Some(70_000));
    }
    sensor.record(FIRST, CHIP, celsius(60));
    assert_eq!(hottest(&mut sensor), Some(60_000));
    assert_eq!(readings.hottest(FIRST), Some(celsius(60)));
    assert_eq!(readings.hottest(SECOND), None);
}

#[test]
fn a_die_after_a_long_gap_starts_a_first_pass() {
    let (_clock, mut sensor, _readings) = sensor();
    record_past_the_first_pass(&mut sensor, FIRST, 90);
    let _ = sensor.sample();

    advance(RESTART_PAUSE);
    sensor.record(FIRST, CHIP, celsius(40));
    assert_eq!(hottest(&mut sensor), Some(40_000));
    // No die follows, and the allowance keeps the peak.
    assert_eq!(hottest(&mut sensor), Some(40_000));
}
