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
//! gives the error of its fit.

use ubos_core::units::FanPwm;

use super::{LOWEST_DUTY, airflow, duty_for};
use crate::context::AMBIENT;
use crate::test_util::{self, Case, Machine};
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
};

/// The load of the bench board at 60 C, in watts.
const BENCH_LOAD_W: f64 = 38.45;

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

/// The seconds in which the bench board comes to its target from cold.
const WARM_UP_SECONDS: usize = 900;

#[test]
fn temperature_settles_at_the_target() {
    test_util::temperature_settles_at_the_target(BENCH, WARM_UP_SECONDS);
}

#[test]
fn settled_fan_does_not_swing() {
    test_util::settled_fan_does_not_swing(BENCH);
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
