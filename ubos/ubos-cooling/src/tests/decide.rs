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
//! states one transition at a time and asserts the duty of each step.

use core::future::Future;
use core::pin::pin;
use core::task::{Context, Poll, Waker};

use crate::machine::Rail;
use embassy_time::Instant;
use ubos_config::{Config, CoolingConfig, FanMode};
use ubos_config::{PidTarget, Source, Statistic};
use ubos_core::units::{FanPwm, Power, Temperature, ThermalConductance};
use ubos_machine::PidTuning;

use super::CONTROL_INTERVAL;
use super::{Cooling, PidInput};
use crate::machine::{
    Dangerous, FanMachine, Fixed, Hold, Idle, NoMeasurement, RAIL_OFF_HOLD, Regulate,
};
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

/// The output of `future`, which one poll finishes because no fan state
/// waits.
fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("a fan state waited"),
    }
}

/// The decision with each wake finished in one poll, so a case reads the
/// duty of a step from the call that takes it.
struct Driven {
    cooling: Cooling,
    /// The time of each step.
    now: Instant,
    /// The power of the rail that each reading comes with.
    power: Option<Power>,
}

impl Driven {
    fn new(config: &Config, tuning: PidTuning) -> Self {
        Self {
            cooling: Cooling::new(config, tuning),
            now: Instant::MIN,
            power: None,
        }
    }

    fn state(&self) -> FanMachine {
        self.cooling.machine
    }

    fn config(&self) -> &CoolingConfig {
        self.cooling.config()
    }

    fn pwm(&self) -> FanPwm {
        self.cooling.pwm()
    }

    /// Set the time of the steps that follow.
    fn at(&mut self, now: Instant) -> &mut Self {
        self.now = now;
        self
    }

    fn on_rail(&mut self, rail: Rail) -> FanPwm {
        finish(self.cooling.on_rail(rail, self.now));
        self.cooling.pwm()
    }

    fn on_reading(&mut self, reading: PidTemperature) -> FanPwm {
        finish(self.cooling.on_reading(reading, self.power, None, self.now))
    }

    fn on_tick(&mut self) -> FanPwm {
        finish(self.cooling.on_tick(self.now))
    }

    fn on_danger(&mut self) -> FanPwm {
        finish(self.cooling.on_danger(self.now))
    }

    fn reconfigure(&mut self, updated: &Config) {
        finish(self.cooling.reconfigure(updated, self.now));
    }

    fn pid_input(&self) -> Option<PidInput> {
        self.cooling.pid_input()
    }

    fn conductance(&self) -> Option<ThermalConductance> {
        self.cooling.conductance()
    }
}

/// What thermal publishes for the target that `cooling` follows.
fn followed(cooling: &Driven, temp: Option<Temperature>) -> PidTemperature {
    PidTemperature {
        source: cooling.config().target.source,
        statistic: cooling.config().target.statistic,
        temp,
    }
}

fn floor(config: &Config) -> FanPwm {
    FanPwm::from_percent(config.cooling.min_fan_pwm)
}

/// A config with the fan taken off the PID at `duty` percent.
fn fixed(duty: u8) -> Config {
    let mut config = default_config();
    config.cooling.mode = FanMode::Fixed;
    config.cooling.fixed_fan_pwm = duty;
    config
}

/// A config with the heat balance on the fan.
fn balance() -> Config {
    let mut config = default_config();
    config.cooling.mode = FanMode::Balance;
    config
}

/// The decision under `config` with `duty` percent on the fan, which a
/// time in fixed mode leaves there. The balance keeps a duty while its
/// filter has no inner rise, so the first readings do not move it.
fn with_duty(config: &Config, duty: u8) -> Driven {
    let mut start = config.clone();
    start.cooling.mode = FanMode::Fixed;
    start.cooling.fixed_fan_pwm = duty;
    let mut cooling = Driven::new(&start, PidTuning::FACTORY);
    cooling.reconfigure(config);
    cooling
}

/// A config whose duty reads back the temperature the PID saw, with
/// [`READS_BACK`] as its tuning: the target is zero and the floor is
/// zero.
fn reads_back() -> Config {
    let mut config = default_config();
    config.cooling.target.temp = Temperature::from_millicelsius(0);
    config.cooling.min_fan_pwm = 0;
    config
}

#[test]
fn auto_starts_at_the_floor_and_a_temperature_hands_the_fan_to_the_pid() {
    let config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.pwm(), floor(&config));
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    // A control tick before any reading keeps the floor.
    assert_eq!(cooling.on_tick(), floor(&config));

    // A cool temperature leaves the PID at its floor.
    let step = cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(step, floor(&config));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn no_pid_temperature_keeps_the_duty_until_one_arrives() {
    let mut config = balance();
    let mut cooling = with_duty(&config, 40);
    let duty = FanPwm::from_percent(40);

    // An idle board has no reading, so it keeps its starting duty.
    assert_eq!(cooling.on_reading(followed(&cooling, None)), duty);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    assert_eq!(cooling.on_reading(followed(&cooling, Some(COOL))), duty);
    assert_eq!(cooling.on_reading(followed(&cooling, None)), duty);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    assert_eq!(cooling.on_tick(), duty);

    // A floor raised above the duty still reaches the fan.
    config.cooling.min_fan_pwm = 50;
    cooling.reconfigure(&config);
    assert_eq!(cooling.on_tick(), floor(&config));
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    // The next temperature leaves the state.
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn the_dangerous_flag_holds_full_until_it_clears_and_a_reading_follows() {
    for config in [default_config(), fixed(30)] {
        let mut cooling = Driven::new(&config, PidTuning::FACTORY);
        cooling.on_reading(followed(&cooling, Some(COOL)));

        assert_eq!(cooling.on_danger(), FanPwm::FULL);
        assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));
        assert_eq!(cooling.pid_input(), None);

        // The rail is off after the stop, so the fan cools the board
        // until something measures again.
        assert_eq!(cooling.on_tick(), FanPwm::FULL);
        cooling.on_reading(followed(&cooling, Some(COOL)));
        assert_ne!(cooling.state(), FanMachine::Dangerous(Dangerous));
    }
}

#[test]
fn no_pid_temperature_after_the_dangerous_flag_keeps_full() {
    // The flag arrives in `NoMeasurement`, and the fan stays at full
    // with no PID temperature after the flag.
    let mut cooling = Driven::new(&default_config(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, None));
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    assert_eq!(cooling.on_danger(), FanPwm::FULL);
    assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));
    assert_eq!(cooling.on_reading(followed(&cooling, None)), FanPwm::FULL);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    assert_eq!(cooling.on_tick(), FanPwm::FULL);
}

#[test]
fn a_temperature_after_the_dangerous_flag_returns_the_fan_to_the_pid() {
    let mut cooling = Driven::new(&default_config(), PidTuning::FACTORY);
    cooling.on_danger();
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn the_dangerous_flag_in_fixed_mode_ends_in_fixed() {
    let mut cooling = Driven::new(&fixed(30), PidTuning::FACTORY);
    cooling.on_danger();
    assert_eq!(
        cooling.on_reading(followed(&cooling, None)),
        FanPwm::from_percent(30)
    );
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
}

#[test]
fn a_reading_of_another_target_does_not_end_dangerous() {
    let mut config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    let hashboard = followed(&cooling, Some(COOL));
    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);

    assert_eq!(cooling.on_danger(), FanPwm::FULL);

    // The tick keeps the fan at full after it.
    assert_eq!(cooling.on_reading(hashboard), FanPwm::FULL);
    assert_eq!(cooling.on_tick(), FanPwm::FULL);
}

#[test]
fn a_config_change_does_not_end_dangerous() {
    let mut chip = default_config();
    chip.cooling.target.source = Source::Chip;
    for changed in [fixed(0), chip] {
        let mut cooling = Driven::new(&default_config(), PidTuning::FACTORY);
        cooling.on_reading(followed(&cooling, Some(COOL)));
        cooling.on_danger();

        cooling.reconfigure(&changed);
        assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));
        assert_eq!(cooling.on_tick(), FanPwm::FULL);
    }
}

#[test]
fn a_temperature_after_no_measurement_reaches_the_pid_unsmoothed() {
    // The smoother would blend 80 into 40.
    let mut cooling = Driven::new(&reads_back(), READS_BACK);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(40)))),
        FanPwm::from_percent(40)
    );
    assert_eq!(
        cooling.on_reading(followed(&cooling, None)),
        FanPwm::from_percent(40)
    );
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(80)))),
        FanPwm::from_percent(80)
    );
}

#[test]
fn a_temperature_of_a_new_kind_reaches_the_pid_unsmoothed() {
    let mut config = reads_back();
    let mut cooling = Driven::new(&config, READS_BACK);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(80)))),
        FanPwm::from_percent(80)
    );

    // The die reading reaches the PID whole, not blended into the
    // hashboard reading the smoother held.
    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(30)))),
        FanPwm::from_percent(30)
    );
}

#[test]
fn a_temperature_for_a_replaced_target_steers_nothing() {
    let mut config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    let hashboard = followed(&cooling, Some(COOL));
    cooling.on_reading(hashboard);

    // Thermal selected this reading before the target moved to the die,
    // so the fan stays without a measurement.
    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);
    cooling.on_reading(hashboard);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn a_fixed_duty_ignores_the_temperature_and_the_lack_of_one() {
    let duty = FanPwm::from_percent(30);
    let mut cooling = Driven::new(&fixed(30), PidTuning::FACTORY);
    assert_eq!(cooling.pwm(), duty);
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));

    // A temperature does not move the duty and the tick carries it.
    assert_eq!(cooling.on_reading(followed(&cooling, Some(COOL))), duty);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(90)))),
        duty
    );
    assert_eq!(cooling.on_tick(), duty);

    // Nor does a reading with no temperature.
    assert_eq!(cooling.on_reading(followed(&cooling, None)), duty);
    assert_eq!(cooling.on_tick(), duty);
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
}

#[test]
fn a_fixed_duty_change_lands_on_the_next_tick() {
    let mut cooling = Driven::new(&fixed(30), PidTuning::FACTORY);
    cooling.reconfigure(&fixed(60));
    assert_eq!(cooling.on_tick(), FanPwm::from_percent(60));
}

#[test]
fn a_change_to_fixed_mode_without_a_measurement_ends_in_fixed() {
    let config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    // The tick is what carries the fixed duty to the fan.
    cooling.reconfigure(&fixed(30));
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
    assert_eq!(cooling.pwm(), floor(&config));
    assert_eq!(cooling.on_tick(), FanPwm::from_percent(30));
}

#[test]
fn leaving_fixed_mode_raises_the_fan_to_the_floor_on_the_next_tick() {
    let auto = default_config();
    // A fixed duty below the floor, which the PID would not command.
    let mut cooling = Driven::new(&fixed(0), PidTuning::FACTORY);
    assert_eq!(cooling.on_tick(), FanPwm::from_percent(0));

    cooling.reconfigure(&auto);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    // The PID commands nothing until the next reading, so the tick is
    // what lifts the fan off the fixed duty.
    assert_eq!(cooling.on_tick(), floor(&auto));
}

#[test]
fn the_pid_input_names_its_target_while_a_temperature_arrives() {
    let mut config = default_config();
    config.cooling.target = PidTarget {
        source: Source::Chip,
        statistic: Statistic::Mean,
        temp: config.cooling.target.temp,
    };
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.pid_input(), None);

    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.pid_input(),
        Some(PidInput {
            target: config.cooling.target,
            measured: COOL,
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
fn a_new_setpoint_reaches_the_pid_input_at_once() {
    let mut config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));

    config.cooling.target.temp = Temperature::from_celsius(70);
    cooling.reconfigure(&config);
    cooling.on_tick();
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
    assert_eq!(
        cooling
            .pid_input()
            .map(|input| (input.measured, input.target.temp)),
        Some((COOL, Temperature::from_celsius(70)))
    );
}

#[test]
fn a_new_target_has_no_pid_input_until_a_reading_of_it_arrives() {
    let mut config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));

    config.cooling.target.source = Source::Chip;
    cooling.reconfigure(&config);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    cooling.on_tick();
    assert_eq!(cooling.pid_input(), None);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert!(cooling.pid_input().is_some());
}

#[test]
fn a_new_statistic_has_no_pid_input_and_reaches_the_pid_unsmoothed() {
    let mut config = reads_back();
    let mut cooling = Driven::new(&config, READS_BACK);
    cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(80))));

    config.cooling.target.statistic = Statistic::Mean;
    cooling.reconfigure(&config);
    cooling.on_tick();
    assert_eq!(cooling.pid_input(), None);
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(Temperature::from_celsius(30)))),
        FanPwm::from_percent(30)
    );
}

#[test]
fn auto_mode_has_no_pid_input_after_a_spell_in_fixed_mode() {
    let config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));

    cooling.reconfigure(&fixed(30));
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
    cooling.reconfigure(&config);
    cooling.on_tick();
    assert_eq!(cooling.pid_input(), None);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert!(cooling.pid_input().is_some());
}

#[test]
fn a_fixed_duty_has_no_pid_input() {
    let mut cooling = Driven::new(&fixed(30), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(cooling.pid_input(), None);
}

/// A config with a floor that a duty can be below and above.
fn floored() -> Config {
    let mut config = balance();
    config.cooling.min_fan_pwm = 20;
    config
}

/// The time of the rail cut of each case.
const EDGE: Instant = Instant::from_secs(1000);

/// The hold that a cut at [`EDGE`] starts.
const HELD: FanMachine = FanMachine::Hold(Hold { since: EDGE });

const IDLE: FanMachine = FanMachine::Idle(Idle);

/// The time of the last tick inside the hold.
fn inside_the_hold() -> Instant {
    EDGE + RAIL_OFF_HOLD - CONTROL_INTERVAL
}

/// The time of the first tick after the hold.
fn after_the_hold() -> Instant {
    EDGE + RAIL_OFF_HOLD
}

/// Cut the rail and let the hold pass.
fn idle(cooling: &mut Driven) {
    cooling.at(EDGE).on_rail(Rail::Cut);
    cooling.at(after_the_hold()).on_tick();
    assert_eq!(cooling.state(), IDLE);
}

#[test]
fn a_rail_cut_without_a_measurement_keeps_the_duty() {
    let config = floored();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    assert_eq!(cooling.at(EDGE).on_rail(Rail::Cut), floor(&config));
    assert_eq!(cooling.state(), HELD);
}

#[test]
fn a_rail_cut_takes_the_fan_off_the_pid_and_keeps_the_duty() {
    let mut cooling = with_duty(&floored(), 60);
    let duty = cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(duty, FanPwm::from_percent(60));

    assert_eq!(cooling.at(EDGE).on_rail(Rail::Cut), duty);
    assert_eq!(cooling.state(), HELD);
    assert_eq!(cooling.pid_input(), None);
}

#[test]
fn the_fan_keeps_its_duty_for_the_hold_and_then_runs_at_the_floor() {
    let config = floored();
    let mut cooling = with_duty(&config, 60);
    let duty = cooling.on_reading(followed(&cooling, Some(COOL)));
    cooling.at(EDGE).on_rail(Rail::Cut);

    assert_eq!(cooling.at(inside_the_hold()).on_tick(), duty);
    assert_eq!(cooling.state(), HELD);

    assert_eq!(cooling.at(after_the_hold()).on_tick(), floor(&config));
    assert_eq!(cooling.state(), IDLE);
}

#[test]
fn a_fixed_duty_below_the_floor_and_above_it_ends_at_the_floor_after_the_hold() {
    for percent in [0, 60] {
        let config = fixed(percent);
        let duty = FanPwm::from_percent(percent);
        let mut cooling = Driven::new(&config, PidTuning::FACTORY);
        assert_eq!(cooling.on_tick(), duty);

        assert_eq!(cooling.at(EDGE).on_rail(Rail::Cut), duty);
        assert_eq!(cooling.state(), HELD);
        assert_eq!(cooling.at(inside_the_hold()).on_tick(), duty);

        assert_eq!(cooling.at(after_the_hold()).on_tick(), floor(&config));
        assert_eq!(cooling.state(), IDLE);
        // The tick does not carry the fixed duty to an idle fan.
        assert_eq!(cooling.on_tick(), floor(&config));
    }
}

#[test]
fn a_second_off_does_not_move_the_start_of_the_hold() {
    let config = floored();
    let mut cooling = with_duty(&config, 60);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    cooling.at(EDGE).on_rail(Rail::Cut);
    cooling.at(inside_the_hold()).on_rail(Rail::Cut);
    assert_eq!(cooling.state(), HELD);

    assert_eq!(cooling.at(after_the_hold()).on_tick(), floor(&config));
}

#[test]
fn a_rail_that_comes_on_while_it_is_on_changes_nothing() {
    for config in [default_config(), fixed(30)] {
        let mut cooling = Driven::new(&config, PidTuning::FACTORY);
        cooling.on_reading(followed(&cooling, Some(COOL)));
        let state = cooling.state();
        let duty = cooling.pwm();

        assert_eq!(cooling.on_rail(Rail::On), duty);
        assert_eq!(cooling.state(), state);
    }
}

#[test]
fn a_temperature_does_not_reach_the_pid_while_the_rail_is_off() {
    let config = floored();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    let hot = Some(Temperature::from_celsius(80));

    cooling.at(EDGE).on_rail(Rail::Cut);
    assert_eq!(cooling.on_reading(followed(&cooling, hot)), floor(&config));
    assert_eq!(cooling.on_reading(followed(&cooling, None)), floor(&config));
    assert_eq!(cooling.state(), HELD);
    assert_eq!(cooling.pid_input(), None);

    cooling.at(after_the_hold()).on_tick();
    assert_eq!(cooling.on_reading(followed(&cooling, hot)), floor(&config));
    assert_eq!(cooling.on_reading(followed(&cooling, None)), floor(&config));
    assert_eq!(cooling.state(), IDLE);
    assert_eq!(cooling.pid_input(), None);
}

#[test]
fn a_reading_after_the_hold_ends_it_as_a_tick_does() {
    let config = floored();
    let mut cooling = with_duty(&config, 60);
    let duty = cooling.on_reading(followed(&cooling, Some(COOL)));
    cooling.at(EDGE).on_rail(Rail::Cut);

    let reading = followed(&cooling, Some(COOL));
    assert_eq!(cooling.at(inside_the_hold()).on_reading(reading), duty);
    assert_eq!(
        cooling.at(after_the_hold()).on_reading(reading),
        floor(&config)
    );
    assert_eq!(cooling.state(), IDLE);
}

#[test]
fn a_rail_that_comes_on_in_auto_mode_waits_for_a_temperature() {
    for hold_passes in [false, true] {
        let mut cooling = with_duty(&floored(), 60);
        cooling.on_reading(followed(&cooling, Some(COOL)));
        cooling.at(EDGE).on_rail(Rail::Cut);
        if hold_passes {
            cooling.at(after_the_hold()).on_tick();
        }
        let duty = cooling.pwm();

        assert_eq!(cooling.at(after_the_hold()).on_rail(Rail::On), duty);
        assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

        cooling.on_reading(followed(&cooling, Some(COOL)));
        assert_eq!(
            cooling.state(),
            FanMachine::Regulate(Regulate { measured: COOL })
        );
    }
}

#[test]
fn a_rail_that_comes_on_in_fixed_mode_ends_in_fixed() {
    for hold_passes in [false, true] {
        let mut cooling = Driven::new(&fixed(60), PidTuning::FACTORY);
        cooling.at(EDGE).on_rail(Rail::Cut);
        if hold_passes {
            cooling.at(after_the_hold()).on_tick();
        }

        // The edge carries the fixed duty, so the fan does not wait at
        // the floor for a tick while the chips have power.
        assert_eq!(
            cooling.at(after_the_hold()).on_rail(Rail::On),
            FanPwm::from_percent(60)
        );
        assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
    }
}

#[test]
fn a_config_change_inside_the_hold_keeps_the_duty() {
    let mut config = floored();
    let mut cooling = with_duty(&config, 60);
    let duty = cooling.on_reading(followed(&cooling, Some(COOL)));
    cooling.at(EDGE).on_rail(Rail::Cut);

    config.cooling.mode = FanMode::Fixed;
    config.cooling.fixed_fan_pwm = 90;
    cooling.reconfigure(&config);
    assert_eq!(cooling.state(), HELD);
    assert_eq!(cooling.at(inside_the_hold()).on_tick(), duty);
}

#[test]
fn a_config_change_reaches_an_idle_fan() {
    let mut config = floored();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    idle(&mut cooling);

    // A new floor lands with the config, and no tick has to carry it.
    config.cooling.min_fan_pwm = 50;
    cooling.reconfigure(&config);
    assert_eq!(cooling.state(), IDLE);
    assert_eq!(cooling.pwm(), floor(&config));

    // A new mode chooses the state that the rail leads to.
    config.cooling.mode = FanMode::Fixed;
    cooling.reconfigure(&config);
    assert_eq!(cooling.state(), IDLE);
    cooling.on_rail(Rail::On);
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
}

#[test]
fn a_rail_cut_under_the_dangerous_flag_holds_full_and_then_idles() {
    for config in [default_config(), fixed(60)] {
        let mut cooling = Driven::new(&config, PidTuning::FACTORY);
        assert_eq!(cooling.on_danger(), FanPwm::FULL);
        assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));

        assert_eq!(cooling.at(EDGE).on_rail(Rail::Cut), FanPwm::FULL);
        assert_eq!(cooling.state(), HELD);

        // The flag stays set, as on a board that only the operator
        // clears, and it takes the place of each tick.
        assert_eq!(cooling.at(inside_the_hold()).on_danger(), FanPwm::FULL);
        assert_eq!(cooling.state(), HELD);
        assert_eq!(cooling.at(after_the_hold()).on_danger(), floor(&config));
        assert_eq!(cooling.state(), IDLE);
        assert_eq!(cooling.on_danger(), floor(&config));
        assert_eq!(cooling.state(), IDLE);
    }
}

#[test]
fn a_rail_cut_seen_before_the_dangerous_flag_ends_the_same_way() {
    for config in [default_config(), fixed(30)] {
        let mut cooling = Driven::new(&config, PidTuning::FACTORY);
        cooling.on_reading(followed(&cooling, Some(COOL)));
        let duty = cooling.pwm();
        assert!(duty < FanPwm::FULL);

        assert_eq!(cooling.at(EDGE).on_rail(Rail::Cut), duty);
        assert_eq!(cooling.on_danger(), FanPwm::FULL);
        assert_eq!(cooling.state(), HELD);

        assert_eq!(cooling.at(after_the_hold()).on_danger(), floor(&config));
        assert_eq!(cooling.state(), IDLE);
    }
}

#[test]
fn the_dangerous_flag_changes_nothing_on_an_idle_fan() {
    let config = default_config();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    idle(&mut cooling);

    assert_eq!(cooling.on_danger(), floor(&config));
    assert_eq!(cooling.state(), IDLE);
}

#[test]
fn a_rail_that_comes_on_under_the_dangerous_flag_ends_in_dangerous() {
    let mut cooling = Driven::new(&default_config(), PidTuning::FACTORY);
    idle(&mut cooling);
    cooling.on_danger();

    // The loop sends the rail before the flag of the same wake.
    cooling.on_rail(Rail::On);
    assert_eq!(cooling.on_danger(), FanPwm::FULL);
    assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));

    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

/// So far below the default target that the balance holds the floor.
const COLD: Temperature = Temperature::from_millicelsius(30_000);

#[test]
fn balance_starts_at_the_floor_and_a_temperature_hands_the_fan_to_the_balance() {
    let config = balance();
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.pwm(), floor(&config));
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));

    cooling.power = Some(Power::from_watts_f64(100.0));
    let step = cooling.on_reading(followed(&cooling, Some(COLD)));
    assert_eq!(step, floor(&config));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COLD })
    );
    assert_eq!(
        cooling.pid_input(),
        Some(PidInput {
            target: config.cooling.target,
            measured: COLD,
        })
    );
}

#[test]
fn balance_without_a_power_runs_the_fan_at_full() {
    let config = balance();
    let above = Temperature::from_millicelsius(config.cooling.target.temp.millicelsius() + 5000);
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    for _ in 0..30 {
        assert_eq!(
            cooling.on_reading(followed(&cooling, Some(above))),
            FanPwm::FULL
        );
    }
}

#[test]
fn the_first_power_above_zero_hands_the_fan_of_the_wait_to_the_balance() {
    let mut cooling = Driven::new(&balance(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));

    // A zero is no first power, see `Inputs::take`.
    cooling.power = Some(Power::from_watts_f64(0.0));
    assert_eq!(
        cooling.on_reading(followed(&cooling, Some(COOL))),
        FanPwm::FULL
    );

    cooling.power = Some(Power::from_watts_f64(100.0));
    let handed = (0..30)
        .map(|_| cooling.on_reading(followed(&cooling, Some(COOL))))
        .last()
        .expect("BUG: the range is not empty");
    assert!(handed < FanPwm::FULL);
}

#[test]
fn balance_takes_its_duty_from_the_power_of_the_reading() {
    let config = balance();
    let at_target = config.cooling.target.temp;
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    cooling.power = Some(Power::from_watts_f64(100.0));
    let settled = (0..30)
        .map(|_| cooling.on_reading(followed(&cooling, Some(at_target))))
        .last()
        .expect("BUG: the range is not empty");
    // Twice the power at the same temperature needs more duty on the next
    // sample.
    cooling.power = Some(Power::from_watts_f64(200.0));
    assert!(cooling.on_reading(followed(&cooling, Some(at_target))) > settled);
}

#[test]
fn a_change_between_auto_and_balance_waits_for_a_reading_of_the_new_mode() {
    let mut cooling = Driven::new(&default_config(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );

    cooling.reconfigure(&balance());
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );

    cooling.reconfigure(&default_config());
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn balance_changes_to_fixed_and_back() {
    let mut cooling = Driven::new(&balance(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));

    cooling.reconfigure(&fixed(30));
    assert_eq!(cooling.state(), FanMachine::Fixed(Fixed));
    cooling.reconfigure(&balance());
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
}

#[test]
fn a_reading_under_the_cleared_flag_hands_the_fan_back_to_the_balance() {
    let mut cooling = Driven::new(&balance(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(cooling.on_danger(), FanPwm::FULL);
    assert_eq!(cooling.state(), FanMachine::Dangerous(Dangerous));

    cooling.on_reading(followed(&cooling, Some(COOL)));
    assert_eq!(
        cooling.state(),
        FanMachine::Regulate(Regulate { measured: COOL })
    );
}

#[test]
fn a_rail_cut_holds_the_duty_of_the_balance_and_the_rail_gives_it_back() {
    let mut cooling = Driven::new(&balance(), PidTuning::FACTORY);
    cooling.on_reading(followed(&cooling, Some(COOL)));
    cooling.at(EDGE).on_rail(Rail::Cut);
    assert!(matches!(cooling.state(), FanMachine::Hold(_)));

    cooling.on_rail(Rail::On);
    assert_eq!(cooling.state(), FanMachine::NoMeasurement(NoMeasurement));
}

#[test]
fn balance_shows_its_conductance_only_while_it_drives_the_fan() {
    let config = balance();
    let at_target = config.cooling.target.temp;
    let mut cooling = Driven::new(&config, PidTuning::FACTORY);
    assert_eq!(cooling.conductance(), None);

    // No power, so the airflow at balance carries no known heat.
    cooling.on_reading(followed(&cooling, Some(at_target)));
    assert_eq!(cooling.conductance(), None);

    // A board that warms at a power teaches the balance its rise.
    cooling.power = Some(Power::from_watts_f64(100.0));
    for warmer in 0..60 {
        let temp = Temperature::from_millicelsius(at_target.millicelsius() - 30_000 + 500 * warmer);
        cooling.on_reading(followed(&cooling, Some(temp)));
    }
    assert!(cooling.conductance().is_some());

    cooling.reconfigure(&fixed(30));
    assert_eq!(cooling.conductance(), None);
}
