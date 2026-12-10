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

//! The tests of the fan curve of the heat balance.

use ubos_core::units::FanPwm;

use super::{LOWEST_DUTY, airflow, duty_for};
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
