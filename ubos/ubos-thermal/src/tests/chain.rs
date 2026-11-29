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
use ubos_core::index::ChipAddress;
use ubos_core::units::Temperature;

/// The tables of chips of a board and the readings its sensor writes,
/// leaked so each test owns one rather than sharing the board's own.
#[derive(Clone, Copy)]
struct Board {
    readings: ChainReadings,
    chips: &'static [ChipTable; MAX_CHAINS],
}

impl Board {
    fn new() -> Self {
        let table: &'static [ChainReading; MAX_CHAINS] = std::boxed::Box::leak(
            std::boxed::Box::new([const { ChainReading::new() }; MAX_CHAINS]),
        );
        Self {
            readings: ChainReadings::new(table),
            chips: std::boxed::Box::leak(std::boxed::Box::new(
                [const { ChipTable::new() }; MAX_CHAINS],
            )),
        }
    }

    /// A die temperature that `chip` of `chain` reports now.
    fn die(&self, chain: u8, chip: u8, celsius: f64) {
        self.chips[usize::from(chain)].record(
            ChipAddress::One(chip),
            Temperature::from_celsius_f64(celsius),
            Instant::now(),
        );
    }
}

/// The sensor of `board`, reading the tables of chips of that board and
/// writing into its readings.
fn sensor(board: Board) -> ChainTemperature {
    let mut sensor = ChainTemperature::new();
    sensor.readings = board.readings;
    sensor.chips = board.chips;
    sensor
}

/// A board with no die yet.
///
/// Holds the mock clock still for the test, because every sensor here
/// measures silence against `Instant::now` and the loop tests reset
/// that clock. The guard rides along so a test cannot take the board
/// without the clock.
fn board() -> (std::sync::MutexGuard<'static, ()>, Board) {
    (clock(), Board::new())
}

fn advance(time: Duration) {
    embassy_time::MockDriver::get().advance(time);
}

fn hottest(sensor: &mut ChainTemperature) -> Option<i32> {
    sensor.sample().map(|dies| dies.max.millicelsius())
}

#[test]
fn a_board_whose_chains_report_no_die_gives_no_sample() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    // This is a board before its first bring-up, and a board whose chips
    // report no die. Nothing owes a reading, however long it lasts.
    assert_eq!(sensor.sample(), None);
    advance(MAX_SILENCE * 3);
    assert_eq!(sensor.sample(), None);
    assert!(!sensor.stalled());
}

#[test]
fn the_first_die_of_a_chain_starts_it() {
    let (_clock, stats) = board();
    stats.die(1, 2, 55.5);
    let mut sensor = sensor(stats);
    // No other chip has answered, and the reading stands on the one that
    // did.
    assert_eq!(hottest(&mut sensor), Some(55_500));
}

#[test]
fn a_submitted_die_is_the_last_die_of_its_chip() {
    let (_clock, _stats) = board();
    let thermal = crate::Handle(());
    let die = Temperature::from_celsius(61);
    thermal.submit_chip(HashboardIndex(1), ChipAddress::One(2), die);
    // A chain beyond the slots of a machine has no table, and its die is
    // ignored.
    let beyond = HashboardIndex::range(MAX_CHAINS + 1)
        .last()
        .expect("the range is not empty");
    thermal.submit_chip(beyond, ChipAddress::One(0), die);
    while crate::INPUT.try_receive().is_ok() {}

    // The handle writes the tables of the board, which every test
    // shares, and no other test submits a chip of chain 1.
    let chips = &ChipTable::board()[1];
    assert_eq!(chips.last_answer(), Some(Instant::now()));
    assert_eq!(
        chips.temperature_summary().map(|dies| dies.highest),
        Some(die)
    );
}

#[test]
fn a_reading_is_stamped_when_the_chip_answers_and_not_when_it_is_sampled() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    let answered = Instant::now();
    stats.die(0, 0, 50.0);
    advance(Duration::from_secs(5));
    let _ = sensor.sample();
    assert_eq!(stats.chips[0].last_answer(), Some(answered));
}

#[test]
fn the_last_reading_of_each_chip_stands_after_many() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    // More readings than any queue between two samples would hold: each
    // replaces the one before it, so the last of each chip stands.
    for _ in 0..1000 {
        for chip in 0..4 {
            stats.die(0, chip, 80.0);
        }
    }
    for chip in 0..4 {
        stats.die(0, chip, 45.0);
    }
    assert_eq!(hottest(&mut sensor), Some(45_000));
}

#[test]
fn the_sample_is_the_hottest_and_the_mean_die_of_every_started_chain() {
    let (_clock, stats) = board();
    stats.die(0, 0, 60.0);
    stats.die(0, 1, 63.0);
    stats.die(1, 3, 72.0);
    let mut sensor = sensor(stats);

    assert_eq!(
        sensor.sample(),
        Some(TempStats {
            max: Temperature::from_millicelsius(72_000),
            mean: Temperature::from_millicelsius(65_000),
        })
    );
    // Each chain's own hottest die feeds its dashboard column.
    assert_eq!(
        stats.readings.hottest(HashboardIndex(0)),
        Some(Temperature::from_celsius(63))
    );
    assert_eq!(
        stats.readings.hottest(HashboardIndex(1)),
        Some(Temperature::from_celsius(72))
    );
}

#[test]
fn a_chain_that_never_reported_does_not_hold_the_others_back() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    stats.die(0, 0, 60.0);
    advance(MAX_SILENCE);
    stats.die(0, 0, 61.0);

    // Chain 1 has no die at all, so it was never started, and its
    // silence is no outage.
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(hottest(&mut sensor), Some(61_000));
    assert_eq!(stats.readings.hottest(HashboardIndex(1)), None);
}

#[test]
fn a_started_chain_that_falls_silent_stops_every_chain() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    stats.die(0, 0, 40.0);
    stats.die(1, 0, 45.0);
    let _ = sensor.sample();
    advance(MAX_SILENCE);
    stats.die(0, 0, 40.0);

    // The first silent sample of chain 1 still gives the dies of
    // chain 0.
    assert_eq!(hottest(&mut sensor), Some(40_000));
    assert_eq!(stats.readings.hottest(HashboardIndex(1)), None);
    // The second one stalls the sensor, and chain 0 gives nothing.
    assert_eq!(sensor.sample(), None);
}

#[test]
fn a_chain_that_stays_silent_is_forgotten_and_starts_again_with_a_die() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    stats.die(0, 0, 40.0);
    stats.die(1, 0, 45.0);
    let _ = sensor.sample();
    advance(MAX_SILENCE);
    let _ = sensor.sample();
    stats.die(0, 0, 40.0);
    assert_eq!(sensor.sample(), None, "the outage of chain 1");

    // Chain 1 left the board. Past the time to forget it, and the
    // samples it is kept for, the dies of chain 0 count again.
    advance(MAX_SILENCE);
    for _ in 0..SILENT_TICKS_KEPT - SILENT_TICKS_BEFORE_FAULT {
        stats.die(0, 0, 40.0);
        assert_eq!(sensor.sample(), None, "chain 1 is kept");
    }
    stats.die(0, 0, 41.0);
    assert_eq!(hottest(&mut sensor), Some(41_000));
    assert!(!sensor.stalled());

    stats.die(1, 0, 50.0);
    assert_eq!(hottest(&mut sensor), Some(50_000));
}

#[test]
fn a_long_sample_interval_does_not_forget_a_silent_chain_before_the_miner_acts() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    stats.die(0, 0, 40.0);
    stats.die(1, 0, 45.0);
    let _ = sensor.sample();
    // Every sample here is past the time to forget chain 1.
    for _ in 0..SILENT_TICKS_KEPT {
        advance(FORGET_AFTER);
        stats.die(0, 0, 40.0);
        let _ = sensor.sample();
        assert!(
            sensor.last_answer(HashboardIndex(1)).is_some(),
            "chain 1 is kept"
        );
    }
    assert!(sensor.stalled());
    advance(FORGET_AFTER);
    stats.die(0, 0, 40.0);
    assert_eq!(hottest(&mut sensor), Some(40_000));
}

#[test]
fn a_board_that_stops_gives_no_sample() {
    let (_clock, stats) = board();
    let mut sensor = sensor(stats);
    stats.die(0, 0, 90.0);
    assert_eq!(hottest(&mut sensor), Some(90_000));

    // A rail cut ends the dies of every chain.
    advance(FORGET_AFTER);
    assert_eq!(sensor.sample(), None);
    assert_eq!(stats.readings.hottest(HashboardIndex(0)), None);
    assert!(!sensor.stalled());
}

#[test]
fn a_chain_silent_for_a_second_sample_stops_the_sensor_answering() {
    let (_clock, stats) = board();
    stats.die(0, 0, 60.0);
    let mut sensor = sensor(stats);

    // The first silent sample of chain 1 still delivers chain 0's reading.
    sensor.silent_ticks[1] = SILENT_TICKS_BEFORE_FAULT - 1;
    assert!(!sensor.stalled());
    // One more silent sample and the sensor stops answering.
    sensor.silent_ticks[1] = SILENT_TICKS_BEFORE_FAULT;
    assert!(sensor.stalled());
}

#[test]
fn each_sample_gives_the_dies_as_the_chips_last_reported_them() {
    let (_clock, stats) = board();
    stats.die(0, 0, 40.0);
    stats.die(0, 2, 55.0);
    let mut sensor = sensor(stats);

    let dies = |max, mean| {
        Some(TempStats {
            max: Temperature::from_millicelsius(max),
            mean: Temperature::from_millicelsius(mean),
        })
    };
    assert_eq!(sensor.sample(), dies(55_000, 47_500));
    stats.die(0, 2, 57.0);
    assert_eq!(sensor.sample(), dies(57_000, 48_500));
}
