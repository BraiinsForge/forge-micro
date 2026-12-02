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

#[test]
fn a_board_whose_chains_report_no_die_gives_no_sample() {
    let (_clock, mut sensor, _readings) = sensor();
    // This is a board before its first bring-up, and a board whose chips
    // report no die. Nothing owes a reading, however long it lasts.
    assert_eq!(sensor.sample(), None);
    advance(MAX_SILENCE * 3);
    assert_eq!(sensor.sample(), None);
    assert!(!sensor.stalled());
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
    assert_eq!(sensor.last_answer[0], Some(answered));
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
fn a_chain_that_never_reported_does_not_hold_the_others_back() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    advance(MAX_SILENCE);
    sensor.record(FIRST, CHIP, celsius(61));

    // Chain 1 has no die at all, so it was never started, and its
    // silence is no outage.
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(readings.hottest(HashboardIndex(1)), None);
}

#[test]
fn a_started_chain_that_falls_silent_stops_every_chain() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(40));
    sensor.record(SECOND, CHIP, celsius(45));
    let _ = sensor.sample();
    advance(MAX_SILENCE);
    sensor.record(FIRST, CHIP, celsius(40));

    // The first silent sample of chain 1 still gives the dies of
    // chain 0.
    assert_eq!(hottest(&mut sensor), Some(40_000));
    assert_eq!(readings.hottest(HashboardIndex(1)), None);
    // The second one stalls the sensor, and chain 0 gives nothing.
    assert_eq!(sensor.sample(), None);
}

#[test]
fn a_chain_that_stays_silent_is_forgotten_and_starts_again_with_a_die() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(40));
    sensor.record(SECOND, CHIP, celsius(45));
    let _ = sensor.sample();
    advance(MAX_SILENCE);
    let _ = sensor.sample();
    sensor.record(FIRST, CHIP, celsius(40));
    assert_eq!(sensor.sample(), None, "the outage of chain 1");

    // Chain 1 left the board. Past the time to forget it, and the
    // samples it is kept for, the dies of chain 0 count again.
    advance(MAX_SILENCE);
    for _ in 0..SILENT_TICKS_KEPT - SILENT_TICKS_BEFORE_FAULT {
        sensor.record(FIRST, CHIP, celsius(40));
        assert_eq!(sensor.sample(), None, "chain 1 is kept");
    }
    sensor.record(FIRST, CHIP, celsius(41));
    assert_eq!(hottest(&mut sensor), Some(41_000));
    assert!(!sensor.stalled());

    sensor.record(SECOND, CHIP, celsius(50));
    assert_eq!(hottest(&mut sensor), Some(50_000));
}

#[test]
fn a_long_sample_interval_does_not_forget_a_silent_chain_before_the_miner_acts() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(40));
    sensor.record(SECOND, CHIP, celsius(45));
    let _ = sensor.sample();
    // Every sample here is past the time to forget chain 1.
    for _ in 0..SILENT_TICKS_KEPT {
        advance(FORGET_AFTER);
        sensor.record(FIRST, CHIP, celsius(40));
        let _ = sensor.sample();
        assert!(sensor.last_answer[1].is_some(), "chain 1 is kept");
    }
    assert!(sensor.stalled());
    advance(FORGET_AFTER);
    sensor.record(FIRST, CHIP, celsius(40));
    assert_eq!(hottest(&mut sensor), Some(40_000));
}

#[test]
fn a_board_that_stops_gives_no_sample_and_starts_clean() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(90));
    assert_eq!(hottest(&mut sensor), Some(90_000));

    // A rail cut ends the dies of every chain.
    advance(FORGET_AFTER);
    assert_eq!(sensor.sample(), None);
    assert_eq!(readings.hottest(HashboardIndex(0)), None);
    assert!(!sensor.stalled());

    sensor.record(FIRST, CHIP, celsius(30));
    assert_eq!(hottest(&mut sensor), Some(30_000));
}

#[test]
fn a_rail_cut_forgets_a_stalled_chain_at_once() {
    let (_clock, mut sensor, readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));
    sensor.record(SECOND, CHIP, celsius(70));
    advance(MAX_SILENCE);
    for _ in 0..SILENT_TICKS_BEFORE_FAULT {
        assert_eq!(sensor.sample(), None);
    }
    assert!(sensor.stalled());

    sensor.forget_all();
    assert!(!sensor.stalled());
    assert_eq!(readings.hottest(SECOND), None);

    // Only the first chain comes up again, and the second holds
    // nothing back.
    sensor.record(FIRST, CHIP, celsius(30));
    advance(MAX_SILENCE);
    sensor.record(FIRST, CHIP, celsius(30));
    assert_eq!(hottest(&mut sensor), Some(30_000));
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
fn a_chain_silent_for_a_second_sample_stops_the_sensor_answering() {
    let (_clock, mut sensor, _readings) = sensor();
    sensor.record(FIRST, CHIP, celsius(60));

    // The first silent sample of chain 1 still delivers chain 0's reading.
    sensor.silent_ticks[1] = SILENT_TICKS_BEFORE_FAULT - 1;
    assert!(!sensor.stalled());
    // One more silent sample and the sensor stops answering.
    sensor.silent_ticks[1] = SILENT_TICKS_BEFORE_FAULT;
    assert!(sensor.stalled());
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
