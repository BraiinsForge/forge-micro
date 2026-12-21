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

//! The tests of what [`super::run_cooling`] gives the machine beside a
//! reading of thermal.

use embassy_time::Instant;
use ubos_core::units::{Power, Voltage};
use ubos_psu::PsuReading;

use super::usable_power;

/// When the readings of these tests were measured.
const MEASURED: Instant = Instant::from_secs(100);

/// A reading of 100 W that the supply measured at [`MEASURED`].
fn reading() -> PsuReading {
    PsuReading {
        wall_power: Some(Power::from_watts_f64(110.0)),
        rail_power: Some(Power::from_watts_f64(100.0)),
        output_voltage_set: Voltage::from_mv(1200),
        output_voltage_measured: Voltage::from_mv(1200),
        timestamp_ms: MEASURED.as_millis(),
        sensor_fault: false,
    }
}

#[test]
fn fresh_reading_gives_its_rail_power() {
    assert_eq!(
        usable_power(Some(reading())),
        Some(Power::from_watts_f64(100.0))
    );
}

#[test]
fn reading_with_a_sensor_fault_gives_no_power() {
    let carried = PsuReading {
        sensor_fault: true,
        ..reading()
    };
    assert_eq!(usable_power(Some(carried)), None);
}

#[test]
fn supply_with_no_reading_gives_no_power() {
    assert_eq!(usable_power(None), None);
}

#[test]
fn supply_that_measures_neither_power_gives_no_power() {
    let unmeasured = PsuReading {
        wall_power: None,
        rail_power: None,
        ..reading()
    };
    assert_eq!(usable_power(Some(unmeasured)), None);
}

#[test]
fn supply_that_measures_only_its_input_gives_its_wall_power() {
    let wall_only = PsuReading {
        rail_power: None,
        ..reading()
    };
    assert_eq!(
        usable_power(Some(wall_only)),
        Some(Power::from_watts_f64(110.0))
    );
}

#[test]
fn measured_rail_at_zero_gives_zero() {
    let idle = PsuReading {
        rail_power: Some(Power::from_mw(0)),
        ..reading()
    };
    assert_eq!(usable_power(Some(idle)), Some(Power::from_mw(0)));
}
