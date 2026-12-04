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

//! Unit tests for [`super::Cooling`], the fan decision, driven directly:
//! no fan, no tach, no thermal task and no executor. Each test walks the
//! holds one transition at a time and asserts the duty of each step.

use ubos_config::{Config, FanMode};
use ubos_config::{PidTarget, Source, Statistic};
use ubos_core::units::{FanPwm, Temperature};
use ubos_machine::PidTuning;

use super::{Cooling, PidInput, State};
use crate::tests_harness::default_config;
use ubos_thermal::PidTemperature;

/// Well below the default target, so the PID drives the duty toward its
/// floor rather than toward full.
const COOL: Temperature = Temperature::from_millicelsius(50_000);

/// A proportional-only tuning whose duty reads back the temperature the
/// PID saw, behind a smoother that blends a jump of the reading.
const READS_BACK: PidTuning = PidTuning {
    proportional: -1000,
    integral: 0,
    derivative: 0,
    input_half_decay_secs: 10,
    ..PidTuning::FACTORY
};

/// What thermal publishes for the target that `cooling` follows.
fn followed(cooling: &Cooling, temp: Option<Temperature>) -> PidTemperature {
    PidTemperature {
        source: cooling.config.target.source,
        statistic: cooling.config.target.statistic,
        temp,
    }
}

fn floor(config: &Config) -> FanPwm {
    FanPwm::from_percent(config.cooling.pid.min_fan_pwm)
}

/// A config with the fan taken off the PID at `duty` percent.
fn fixed(duty: u8) -> Config {
    let mut config = default_config();
    config.cooling.mode = FanMode::Fixed;
    config.cooling.fixed_fan_pwm = duty;
    config
}

#[test]
fn auto_starts_at_the_floor_and_a_measurement_hands_the_fan_to_the_pid() {
    let config = default_config();
    let mut cooling = Cooling::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.pwm, floor(&config));
    assert_eq!(cooling.state, State::NoMeasurement);

    // A control tick before any reading keeps the floor.
    assert_eq!(cooling.on_tick(), floor(&config));

    // A cool measurement leaves the PID at its floor, and the fan is not
    // held.
    let step = cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(step, floor(&config));
    assert_eq!(cooling.state, State::Pid(COOL));
}

#[test]
fn a_reading_with_no_measurement_keeps_the_duty_until_one_arrives() {
    let mut config = default_config();
    config.cooling.target.temp = Temperature::from_millicelsius(0);
    config.cooling.pid.min_fan_pwm = 0;
    let mut cooling = Cooling::new(&config, READS_BACK);
    let duty = FanPwm::from_percent(40);

    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(40)))),
        duty
    );
    assert_eq!(cooling.on_reading(followed(&cooling, None)), duty);
    assert_eq!(cooling.state, State::NoMeasurement);
    assert_eq!(cooling.on_tick(), duty);

    // The next measurement releases the hold.
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(cooling.state, State::Pid(COOL));
}

#[test]
fn an_idle_board_keeps_its_starting_duty_and_follows_a_raised_floor() {
    let mut config = default_config();
    let mut cooling = Cooling::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.on_reading(followed(&cooling, None)), floor(&config));

    config.cooling.pid.min_fan_pwm += 10;
    cooling.reconfigure(&config);
    assert_eq!(cooling.on_tick(), floor(&config));
    assert_eq!(cooling.state, State::NoMeasurement);
}

#[test]
fn the_dangerous_flag_holds_full_until_it_clears_and_a_reading_follows() {
    for config in [default_config(), fixed(30)] {
        let mut cooling = Cooling::new(&config, PidTuning::FACTORY);
        let settled = cooling.on_reading(followed(&cooling, Some(COOL)));

        cooling.set_dangerous(true);
        assert_eq!(cooling.on_tick(), FanPwm::FULL);
        assert_eq!(cooling.state, State::Dangerous);
        assert_eq!(
            cooling.on_reading(followed(&cooling, Some(COOL))),
            FanPwm::FULL
        );
        assert_eq!(cooling.pid_input(), None);

        // The rail is off after the stop, so the fan cools the board
        // until something measures again.
        cooling.set_dangerous(false);
        assert_eq!(cooling.on_tick(), FanPwm::FULL);
        assert_eq!(cooling.on_reading(followed(&cooling, Some(COOL))), settled);
        assert_ne!(cooling.state, State::Dangerous);
    }
}

#[test]
fn a_reading_with_no_measurement_keeps_the_fan_at_full_after_the_dangerous_flag() {
    let mut cooling = Cooling::new(&default_config(), PidTuning::FACTORY);
    cooling.set_dangerous(true);
    cooling.on_tick();
    cooling.set_dangerous(false);
    assert_eq!(cooling.on_reading(followed(&cooling, None)), FanPwm::FULL);
    assert_eq!(cooling.on_tick(), FanPwm::FULL);
}

#[test]
fn a_measurement_after_a_hold_reaches_the_pid_unsmoothed() {
    // A proportional-only PID whose duty reads back the temperature it
    // saw, behind a smoother that would otherwise blend 80 into 40.
    let mut config = default_config();
    config.cooling.target.temp = Temperature::from_millicelsius(0);
    config.cooling.pid.min_fan_pwm = 0;
    let mut cooling = Cooling::new(&config, READS_BACK);

    let celsius = |c: i32| Some(Temperature::from_millicelsius(c * 1000));
    assert_eq!(
        cooling.on_reading(followed(&cooling, celsius(40))),
        FanPwm::from_percent(40)
    );
    assert_eq!(
        cooling.on_reading(followed(&cooling, None)),
        FanPwm::from_percent(40)
    );
    assert_eq!(
        cooling.on_reading(followed(&cooling, celsius(80))),
        FanPwm::from_percent(80)
    );
}

#[test]
fn fixed_mode_holds_the_duty() {
    let config = fixed(30);
    let duty = FanPwm::from_percent(30);
    let mut cooling = Cooling::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.pwm, duty);

    // A measurement does not move the duty and the tick carries it.
    assert_eq!(cooling.on_reading(followed(&cooling, Some(COOL))), duty);
    assert_eq!(cooling.on_tick(), duty);

    // Nor does a reading with no measurement.
    assert_eq!(cooling.on_reading(followed(&cooling, None)), duty);
    assert_eq!(cooling.on_tick(), duty);
}

#[test]
fn a_fixed_duty_change_lands_on_the_next_tick() {
    let mut cooling = Cooling::new(&fixed(30), PidTuning::FACTORY);
    cooling.reconfigure(&fixed(60));
    assert_eq!(cooling.on_tick(), FanPwm::from_percent(60));
}

#[test]
fn leaving_fixed_mode_raises_the_fan_to_the_floor_on_the_next_tick() {
    let auto = default_config();
    // A fixed duty below the floor, which the PID would not command.
    let mut cooling = Cooling::new(&fixed(0), PidTuning::FACTORY);
    assert_eq!(cooling.on_tick(), FanPwm::from_percent(0));

    cooling.reconfigure(&auto);
    // The PID commands nothing until the next reading, so the tick is
    // what lifts the fan off the fixed duty.
    assert_eq!(cooling.on_tick(), floor(&auto));
}

#[test]
fn the_pid_input_names_the_target_beside_the_temperature_it_followed() {
    let mut config = default_config();
    config.cooling.target = PidTarget {
        source: Source::Chip,
        statistic: Statistic::Mean,
        temp: config.cooling.target.temp,
    };
    let mut cooling = Cooling::new(&config, PidTuning::FACTORY);

    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.pid_input(),
        Some(PidInput {
            source: Source::Chip,
            statistic: Statistic::Mean,
            temp: COOL,
            target: config.cooling.target.temp,
        })
    );

    // Thermal published no temperature of the target's kind, so the PID
    // follows nothing.
    cooling.on_reading(followed(&cooling, None));
    assert_eq!(cooling.pid_input(), None);

    // Once thermal publishes one again, the PID follows it.
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert!(cooling.pid_input().is_some());
}

#[test]
fn the_pid_follows_nothing_under_a_hold_or_a_fixed_duty() {
    let mut cooling = Cooling::new(&default_config(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert!(cooling.pid_input().is_some());
    cooling.on_reading(followed(&cooling, None));
    assert_eq!(cooling.pid_input(), None);

    let mut cooling = Cooling::new(&fixed(30), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(cooling.pid_input(), None);
}

#[test]
fn a_new_target_kind_reaches_the_pid_unsmoothed() {
    // The proportional-only PID of the test above for a hold, whose duty
    // reads back the temperature it saw.
    let mut config = default_config();
    config.cooling.target.temp = Temperature::from_millicelsius(0);
    config.cooling.pid.min_fan_pwm = 0;
    let mut cooling = Cooling::new(&config, READS_BACK);
    let celsius = |c: i32| Some(Temperature::from_millicelsius(c * 1000));
    assert_eq!(
        cooling.on_reading(followed(&cooling, celsius(40))),
        FanPwm::from_percent(40)
    );

    // The die reading reaches the PID whole, not blended into the
    // hashboard reading the smoother held.
    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);
    assert_eq!(
        cooling.on_reading(followed(&cooling, celsius(80))),
        FanPwm::from_percent(80)
    );
}

#[test]
fn a_temperature_selected_for_a_replaced_target_steers_nothing() {
    // The proportional-only PID of the test above, whose duty reads back
    // the temperature it saw.
    let mut config = default_config();
    config.cooling.target.temp = Temperature::from_millicelsius(0);
    config.cooling.pid.min_fan_pwm = 0;
    let mut cooling = Cooling::new(&config, READS_BACK);
    let celsius = |c: i32| Some(Temperature::from_millicelsius(c * 1000));
    let hashboard = followed(&cooling, celsius(40));
    assert_eq!(cooling.on_reading(hashboard), FanPwm::from_percent(40));

    // Thermal selected this reading before the target moved to the die,
    // so the duty stands and the smoother stays empty for the die.
    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);
    assert_eq!(cooling.on_reading(hashboard), FanPwm::from_percent(40));
    assert_eq!(
        cooling.on_reading(followed(&cooling, celsius(80))),
        FanPwm::from_percent(80)
    );
}

#[test]
fn a_fixed_duty_ignores_the_temperature_and_the_lack_of_one() {
    let mut cooling = Cooling::new(&fixed(30), PidTuning::FACTORY);
    let hot = Temperature::from_celsius(90);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(hot))),
        FanPwm::from_percent(30)
    );

    assert_eq!(
        cooling.on_reading(followed(&cooling, None)),
        FanPwm::from_percent(30)
    );
}
