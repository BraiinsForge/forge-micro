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

//! The tests of the heat balance on the simulator of `test_util.rs`.
//!
//! # What is measured and what is not
//!
//! [`BENCH_MACHINE`] is fitted to recorded runs of one board, and its doc
//! gives the error of its fit. [`SMALL`], [`LATE`] and [`LARGE`] are
//! invented, to stress the law with a slow heatsink, a late sensor and a
//! large power. The module doc of `balance.rs` holds what the recorded
//! runs showed.

use std::vec;
use std::vec::Vec;

use ubos_core::units::FanPwm;

use super::{Delay, Input, LOWEST_DUTY, POWER_NEIGHBOURS, SENSOR_DELAY, airflow, duty_for};
use crate::context::AMBIENT;
use crate::test_util::{self, Case, Machine};

/// Invented: a board of some tens of watts whose heatsink is slow
/// beside its board.
const SMALL: Machine = Machine {
    board_capacity: 40.0,
    sink_capacity: 140.0,
    link_conductance: 2.0,
    full_conductance: 1.75,
    lowest_duty: 25.0,
    curve_exponent: 0.65,
    ambient: 25.0,
    sensor_step: 0.5,
    sensor_lag: 5.0,
    sensor_dead_time: 6,
    ambient_step: 0.0,
};
/// Invented: a board of the same power with little heat capacity and a sensor
/// that answers after a long time, which is the hardest one to hold
/// without a swing of the fan.
const LATE: Machine = Machine {
    board_capacity: 5.0,
    sink_capacity: 40.0,
    link_conductance: 6.0,
    full_conductance: 1.5,
    lowest_duty: 25.0,
    curve_exponent: 0.65,
    ambient: 25.0,
    sensor_step: 0.5,
    sensor_lag: 15.0,
    sensor_dead_time: 12,
    ambient_step: 0.0,
};
/// Invented: a machine of some kilowatts.
const LARGE: Machine = Machine {
    board_capacity: 1500.0,
    sink_capacity: 6000.0,
    link_conductance: 300.0,
    full_conductance: 160.0,
    lowest_duty: 15.0,
    curve_exponent: 0.65,
    ambient: 25.0,
    sensor_step: 1.0,
    sensor_lag: 20.0,
    sensor_dead_time: 8,
    ambient_step: 0.0,
};

/// A bench board of 38 W, fitted to runs of it in which the balance
/// held the fan through three boots and four steps of the target
/// from 50 C to 80 C, from one sample for each second of the lab's
/// metrics. The sensor of the fit is 0.6 C RMS from each boot and
/// 1.6 C RMS from the steps. It is 1.3 C RMS from a run at fixed
/// duties, whose holds of four minutes were too short for the board
/// to settle at a low duty.
const BENCH_MACHINE: Machine = Machine {
    board_capacity: 75.7,
    sink_capacity: 293.1,
    link_conductance: 2.21,
    full_conductance: 9.74,
    lowest_duty: 20.0,
    curve_exponent: 1.80,
    ambient: 25.0,
    // The firmware gives the balance a smoothed temperature, whose
    // steps are far below those of the sensor chip.
    sensor_step: 0.001,
    sensor_lag: 7.9,
    sensor_dead_time: 7,
    ambient_step: 0.0,
};

/// The seconds that the bench board draws its standby power after a boot.
const BENCH_STANDBY_SECONDS: usize = 16;

/// The seconds in which the bench board then ramps to its load.
const BENCH_RAMP_SECONDS: usize = 50;

/// The standby power of the bench board, in watts.
const BENCH_STANDBY_W: f64 = 2.5;

/// The part of its load that the bench board draws when its ramp starts.
const BENCH_RAMP_START: f64 = 0.3;

/// The load of the bench board at 60 C, in watts.
const BENCH_LOAD_W: f64 = 38.45;

/// The watts that the load of the bench board gains for each degree of
/// its board, from 5400 samples under load.
const BENCH_LOAD_SLOPE: f64 = 0.30;

/// The power of [`BENCH_MACHINE`] at `second` after a boot, with its
/// board at `board` degrees. A warm-up on the board differs from a step
/// of power in these three ways, and each one moves what a law learns in
/// its first minute.
fn bench_power(second: usize, board: f64) -> f64 {
    let load = BENCH_LOAD_W + BENCH_LOAD_SLOPE * (board - 60.0);
    let Some(ramped) = second.checked_sub(BENCH_STANDBY_SECONDS) else {
        return BENCH_STANDBY_W;
    };
    #[allow(clippy::cast_precision_loss)]
    let part = (ramped as f64 / BENCH_RAMP_SECONDS as f64).min(1.0);
    load * (BENCH_RAMP_START + (1.0 - BENCH_RAMP_START) * part)
}

/// The temperatures of the board and of the heatsink of the bench board
/// when it boots after a reflash, from the inputs that its firmware
/// logged.
const BENCH_BOOT: (f64, f64) = (48.3, 38.6);

/// The steps of the power reading of the bench board, in watts. Its
/// supply gives a new reading each second sample.
const BENCH_POWER_STEP: f64 = 1.05;

/// The step of an ambient sensor that reads whole degrees.
const AMBIENT_STEP_C: f64 = 1.0;

/// The floor of the duty in the config of a new board, in percent.
const FLOOR: u8 = 20;

/// How far above its target the bench board can go, in degrees. The
/// board went 2.5 C above its target after each of three boots. Its
/// simulated boots go from 2.8 C to 4.0 C above with the heatsinks of the
/// test, and a cold start in air of 5 C goes 4.4 C above.
const BENCH_OVERSHOOT_C: f64 = 4.5;

/// The bench board as its runs had it. It has no ambient sensor.
const BENCH: Case = Case {
    machine: BENCH_MACHINE,
    power: BENCH_LOAD_W,
    target: 60,
    sensor: false,
    floor: FLOOR,
    overshoot: BENCH_OVERSHOOT_C,
};

/// The invented machines, each with a power that its fan can carry away
/// at [`STRESS_TARGET`].
const STRESS: [(Machine, f64); 3] = [(SMALL, 26.0), (LATE, 26.0), (LARGE, 3000.0)];

const STRESS_TARGET: i32 = 65;

/// How far above the target an invented machine can go, whose times are
/// not those of the model, in degrees.
const STRESS_OVERSHOOT_C: f64 = 5.0;

/// The seconds in which the bench board comes to its target from cold.
const WARM_UP_SECONDS: usize = 900;

#[test]
fn temperature_settles_at_the_target() {
    test_util::temperature_settles_at_the_target(BENCH, WARM_UP_SECONDS);
}

#[test]
fn first_warm_up_stays_under_the_limit_at_each_power_and_in_each_air() {
    test_util::first_warm_up_stays_under_the_limit_at_each_power_and_in_each_air(BENCH);
}

#[test]
fn warm_up_after_a_rail_cut_does_not_pass_the_limit() {
    test_util::warm_up_after_a_rail_cut_does_not_pass_the_limit(BENCH);
}

#[test]
fn switch_to_the_balance_under_load_stays_under_the_limit() {
    test_util::switch_to_the_balance_under_load_stays_under_the_limit(BENCH);
}

#[test]
fn duty_moves_on_the_sample_of_a_power_step() {
    test_util::duty_moves_on_the_sample_of_a_power_step(BENCH);
}

#[test]
fn duty_follows_the_scales_on_the_first_sample_after_a_gap() {
    test_util::duty_follows_the_scales_on_the_first_sample_after_a_gap(BENCH);
}

#[test]
fn temperature_stays_under_the_limit_through_a_power_step() {
    test_util::temperature_stays_under_the_limit_through_a_power_step(BENCH);
}

#[test]
fn balance_waits_for_the_first_power_reading() {
    test_util::balance_waits_for_the_first_power_reading(BENCH);
}

#[test]
fn full_fan_of_a_long_wait_ends_after_the_first_power_reading() {
    test_util::full_fan_of_a_long_wait_ends_after_the_first_power_reading(BENCH);
}

#[test]
fn full_fan_of_a_wait_ends_on_a_board_colder_than_the_assumed_air() {
    test_util::full_fan_of_a_wait_ends_on_a_board_colder_than_the_assumed_air(BENCH);
}

#[test]
fn load_that_returns_after_the_power_reading_stops_stays_under_the_limit() {
    test_util::load_that_returns_after_the_power_reading_stops_stays_under_the_limit(BENCH);
}

#[test]
fn load_drop_with_no_power_reading_stays_under_the_limit() {
    test_util::load_drop_with_no_power_reading_stays_under_the_limit(BENCH);
}

#[test]
fn power_reading_that_returns_after_a_blind_load_change_stays_under_the_limit() {
    test_util::power_reading_that_returns_after_a_blind_load_change_stays_under_the_limit(BENCH);
}

#[test]
fn load_that_returns_after_a_held_zero_stays_under_the_limit() {
    test_util::load_that_returns_after_a_held_zero_stays_under_the_limit(BENCH);
}

#[test]
fn load_growth_with_no_power_reading_stays_under_the_limit() {
    test_util::load_growth_with_no_power_reading_stays_under_the_limit(BENCH);
}

#[test]
fn temperature_stays_under_the_limit_after_a_rail_at_zero_watts() {
    test_util::temperature_stays_under_the_limit_after_a_rail_at_zero_watts(BENCH);
}

#[test]
fn load_after_an_idle_start_at_zero_watts_stays_under_the_limit() {
    test_util::load_after_an_idle_start_at_zero_watts_stays_under_the_limit(BENCH);
}

#[test]
fn balance_learns_the_conductance() {
    test_util::balance_learns_the_conductance(BENCH);
}

#[test]
fn target_step_settles_with_few_turns_of_the_fan() {
    test_util::target_step_settles_with_few_turns_of_the_fan(BENCH);
}

#[test]
fn settled_fan_does_not_swing() {
    test_util::settled_fan_does_not_swing(BENCH);
}

/// The bench board with an ambient sensor, which it does not have, for
/// the checks in hot air.
const BENCH_WITH_AIR_SENSOR: Case = Case {
    machine: Machine {
        ambient_step: AMBIENT_STEP_C,
        ..BENCH_MACHINE
    },
    sensor: true,
    ..BENCH
};

#[test]
fn settled_fan_does_not_swing_in_hot_air() {
    test_util::settled_fan_does_not_swing_in_hot_air(BENCH_WITH_AIR_SENSOR);
}

#[test]
fn settled_fan_does_not_follow_the_noise_of_the_sensor() {
    test_util::settled_fan_does_not_follow_the_noise_of_the_sensor(BENCH_WITH_AIR_SENSOR);
}

#[test]
fn duty_does_not_jump_when_the_power_reading_stops() {
    test_util::duty_does_not_jump_when_the_power_reading_stops(BENCH);
}

#[test]
fn power_reading_that_stops_after_a_load_ramp_stays_under_the_limit() {
    test_util::power_reading_that_stops_after_a_load_ramp_stays_under_the_limit(BENCH);
}

#[test]
fn false_power_reading_does_not_raise_the_temperature() {
    test_util::false_power_reading_does_not_raise_the_temperature(BENCH);
}

#[test]
fn false_power_reading_before_the_reading_stops_does_not_raise_the_temperature() {
    test_util::false_power_reading_before_the_reading_stops_does_not_raise_the_temperature(BENCH);
}

#[test]
fn bench_board_holds_the_limit_from_each_boot() {
    // The heatsink of a board that holds its target at its load. A reboot
    // cools the heatsink, so no boot starts with a hotter one.
    let settled = f64::from(BENCH.target) - BENCH.power / BENCH.machine.link_conductance;
    for board in [30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0] {
        for gap in [0.0, 5.0, 10.0] {
            for offset in [0.0, 1.0] {
                // No part of a board is below the air around it.
                let sink = f64::clamp(board - gap, BENCH.machine.ambient, settled);
                let mut held = 0.0;
                test_util::boot_holds_the_limit(
                    BENCH,
                    board,
                    sink,
                    offset,
                    bench_power,
                    |second, power| {
                        // The supply gives a new reading each second sample.
                        if second % 2 == 0 {
                            held = libm::round(power / BENCH_POWER_STEP) * BENCH_POWER_STEP;
                        }
                        held
                    },
                );
            }
        }
    }
}

#[test]
fn bench_board_holds_the_limit_from_the_boot_of_its_record() {
    test_util::boot_holds_the_limit(
        BENCH,
        BENCH_BOOT.0,
        BENCH_BOOT.1,
        0.0,
        bench_power,
        |_, power| power,
    );
}

#[test]
fn wrong_ambient_still_settles_at_the_target() {
    // The bench board has no sensor, so the loop takes [`AMBIENT`].
    for ambient in [AMBIENT.celsius_f64() - 15.0, AMBIENT.celsius_f64() + 10.0] {
        test_util::temperature_settles_at_the_target(BENCH.in_air(ambient), 1200);
    }
}

#[test]
fn fan_at_a_floor_of_zero_holds_the_target() {
    test_util::temperature_settles_at_the_target(Case { floor: 0, ..BENCH }, WARM_UP_SECONDS);
}

#[test]
fn invented_machine_settles_with_no_runaway() {
    for (machine, power) in STRESS {
        test_util::invented_machine_settles_with_no_runaway(Case {
            machine,
            power,
            target: STRESS_TARGET,
            sensor: false,
            floor: FLOOR,
            overshoot: STRESS_OVERSHOOT_C,
        });
    }
}

#[test]
fn stopped_fan_moves_no_air() {
    assert!(airflow(FanPwm::from_percent(0)).abs() < f64::EPSILON);
}

#[test]
fn airflow_is_flat_below_the_lowest_duty() {
    let lowest = airflow(FanPwm::from_percent(20));
    assert!((airflow(FanPwm::from_percent(1)) - lowest).abs() < f64::EPSILON);
    assert!(airflow(FanPwm::from_percent(21)) > lowest);
    assert!((LOWEST_DUTY - 20.0).abs() < f64::EPSILON);
}

#[test]
fn duty_for_an_airflow_gives_the_duty_back() {
    for percent in [20, 35, 60, 100] {
        let duty = duty_for(airflow(FanPwm::from_percent(percent)));
        assert!((duty - f64::from(percent)).abs() < 1e-9);
    }
}

#[test]
fn twice_the_duty_buys_more_than_twice_the_airflow() {
    let half = airflow(FanPwm::from_percent(50));
    let full = airflow(FanPwm::from_percent(100));
    assert!(full > 2.0 * half);
}

/// The power of a board in the readings of a delay, in watts.
const TRUE_W: f64 = 38.0;

/// A false power reading far above [`TRUE_W`], in watts.
const HIGH_W: f64 = test_util::FALSE_HIGH * TRUE_W;

/// The power that a delay takes of each of `readings`, with true
/// readings after them for the delay of the sensor.
fn taken(readings: &[Option<f64>]) -> Vec<Option<f64>> {
    let mut delay = Delay::new();
    readings
        .iter()
        .copied()
        .chain([Some(TRUE_W); SENSOR_DELAY])
        .filter_map(|power| {
            delay.push(Input {
                power,
                airflow: 0.0,
                ambient: 0.0,
            })
        })
        .map(|(_, power)| power)
        .collect()
}

/// The true readings before the first false one, so each median that
/// holds a false reading has its neighbours.
const LEAD: usize = 2 * POWER_NEIGHBOURS;

/// True readings with `count` readings of `false_w` after [`LEAD`] of
/// them.
fn with_false(false_w: f64, count: usize) -> Vec<Option<f64>> {
    let mut readings = vec![Some(TRUE_W); LEAD + count];
    readings[LEAD..].fill(Some(false_w));
    readings
}

#[test]
fn false_power_reading_among_true_ones_does_not_pass_the_median() {
    for false_w in [HIGH_W, 0.0] {
        for count in 1..=POWER_NEIGHBOURS {
            let readings = with_false(false_w, count);
            assert!(taken(&readings).iter().all(|&power| power == Some(TRUE_W)));
        }
    }
}

#[test]
fn false_power_reading_of_more_samples_passes_the_median() {
    let readings = with_false(HIGH_W, POWER_NEIGHBOURS + 1);
    assert!(taken(&readings).contains(&Some(HIGH_W)));
}

#[test]
fn power_step_passes_the_median_on_its_sample() {
    let mut readings = vec![Some(HIGH_W); 2 * POWER_NEIGHBOURS];
    readings.extend([Some(TRUE_W); 2 * POWER_NEIGHBOURS]);
    assert_eq!(taken(&readings), readings);
}

#[test]
fn sample_with_no_power_reading_takes_no_power() {
    let mut readings = with_false(HIGH_W, 1);
    readings[LEAD] = None;
    let taken = taken(&readings);
    assert_eq!(taken[LEAD], None);
    assert!(taken.iter().flatten().all(|&power| power == TRUE_W));
}

#[test]
fn reading_with_a_lost_one_after_it_is_not_taken() {
    for false_w in [HIGH_W, 0.0] {
        for count in 1..=POWER_NEIGHBOURS {
            let mut readings = with_false(false_w, count);
            readings.extend([None; POWER_NEIGHBOURS]);
            let taken = taken(&readings);
            assert!(taken[LEAD..].iter().take(count).all(Option::is_none));
            assert!(taken.iter().flatten().all(|&power| power == TRUE_W));
        }
    }
}

#[test]
fn median_after_a_lost_reading_takes_the_lower_of_two() {
    // True readings before the false ones, as many as give the first
    // false one an even count with its later neighbours.
    let lead = (POWER_NEIGHBOURS + 1) % 2;
    let half = (lead + 1 + POWER_NEIGHBOURS) / 2;
    for (false_w, passed) in [(0.0, 0.0), (HIGH_W, TRUE_W)] {
        let mut readings = vec![None; POWER_NEIGHBOURS];
        readings.extend(vec![Some(TRUE_W); lead]);
        readings.extend(vec![Some(false_w); half]);
        assert_eq!(taken(&readings)[POWER_NEIGHBOURS + lead], Some(passed));
    }
}
