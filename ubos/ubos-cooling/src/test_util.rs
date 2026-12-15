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

//! The simulator of a machine with the heat balance on its fan, and the
//! checks that a fitted machine passes.
//!
//! They are open to the tests of another crate, so a machine that this
//! crate cannot name runs the same checks on a fit of its own.
//!
//! # The simulator
//!
//! [`Run`] holds one [`Machine`] with the balance on its fan, and steps
//! both by one second at a time:
//!
//! ```text
//! board_capacity * d(board)/dt = power - link * (board - sink)
//! sink_capacity  * d(sink)/dt  = link * (board - sink) - air * (sink - ambient)
//! air = full_conductance * (max(duty, lowest_duty) / 100) ^ curve_exponent
//! sensor: board, late by the dead time, then through a lag, then in steps,
//!         then through the low-pass that thermal has on the control temperature
//! ambient sensor: ambient, in steps, then through the filter of thermal
//! ```
//!
//! The balance sees the sensor, the power that the check gives it, the
//! ambient reading of [`Run::air`] and its own last duty. It sees no
//! other value of the machine.

#![expect(
    clippy::missing_panics_doc,
    reason = "a check panics on purpose: that is how the test of a machine fails"
)]

use std::collections::VecDeque;
use std::vec::Vec;

use ubos_config::{ControlTarget, CoolingConfig, FanMode, Source};
use ubos_core::units::{FanPwm, Power, Temperature};
use ubos_thermal::LowPass;

use crate::balance::{HeatBalance, POWER_NEIGHBOURS, SENSOR_DELAY};
use crate::context::{AMBIENT, Inputs};

/// The thermal model of one machine: the board that holds the sensor, the
/// heatsink that the air cools, the fan and the sensor. Its fan curve is
/// its own, so a test also shows what the curve that the balance assumes
/// costs.
#[derive(Clone, Copy)]
pub struct Machine {
    /// The heat capacity of the board, in joules for each degree.
    pub board_capacity: f64,
    /// The heat capacity of the heatsink, in joules for each degree.
    pub sink_capacity: f64,
    /// The conductance from the board to the heatsink, which no air
    /// changes, in watts for each degree.
    pub link_conductance: f64,
    /// The conductance of the air at full duty, in watts for each degree.
    pub full_conductance: f64,
    /// The duty below which the fan holds its lowest speed, in percent.
    pub lowest_duty: f64,
    /// The power of the duty that the air conductance follows.
    pub curve_exponent: f64,
    /// The air temperature, in degrees Celsius.
    pub ambient: f64,
    /// The step of the sensor, in degrees.
    pub sensor_step: f64,
    /// The time that the sensor takes to follow the board, in seconds.
    pub sensor_lag: f64,
    /// The seconds before the sensor starts to follow a change.
    pub sensor_dead_time: usize,
    /// The step of the ambient sensor, in degrees. A sensor with a step
    /// of zero reads the air as it is.
    pub ambient_step: f64,
}

impl Machine {
    /// The temperature of the board that the fan at full duty holds at
    /// `power`, in degrees Celsius.
    fn coldest_at(self, power: f64) -> f64 {
        self.ambient + power / self.link_conductance + power / self.full_conductance
    }

    /// The conductance from the heatsink to the air at `duty`, in watts
    /// for each degree.
    fn air_conductance(self, duty: FanPwm) -> f64 {
        let part = f64::from(duty.percent()).max(self.lowest_duty) / 100.0;
        self.full_conductance * libm::pow(part, self.curve_exponent)
    }

    /// The air in which `duty` holds the board at `target` degrees at
    /// `power`, in degrees Celsius.
    fn air_for(self, power: f64, target: f64, duty: FanPwm) -> f64 {
        target - power / self.link_conductance - power / self.air_conductance(duty)
    }

    /// What the ambient sensor reads of the air, in degrees Celsius.
    fn ambient_reading(self) -> f64 {
        if self.ambient_step <= 0.0 {
            return self.ambient;
        }
        libm::round(self.ambient / self.ambient_step) * self.ambient_step
    }
}

/// The temperatures of the two parts of a machine, in degrees Celsius.
#[derive(Clone, Copy)]
struct Heat {
    board: f64,
    sink: f64,
}

impl Heat {
    /// The temperatures one second later.
    fn step(self, machine: Machine, power: f64, duty: FanPwm) -> Self {
        // Ten steps of the Euler method, so a small capacity stays stable.
        let mut heat = self;
        for _ in 0..10 {
            let link = machine.link_conductance * (heat.board - heat.sink);
            let air = machine.air_conductance(duty) * (heat.sink - machine.ambient);
            heat.board += 0.1 * (power - link) / machine.board_capacity;
            heat.sink += 0.1 * (link - air) / machine.sink_capacity;
        }
        heat
    }
}

/// One second of a run: the temp and the duty that the balance commanded
/// after it read that temp.
#[derive(Clone, Copy)]
struct Second {
    temp: f64,
    duty: FanPwm,
}

/// One machine as its runs have it: its load, its target, the floor of
/// its fan and the reading of its ambient sensor, when it has one.
#[derive(Clone, Copy)]
pub struct Case {
    /// The thermal model that the runs of the case step.
    pub machine: Machine,
    /// The load, in watts.
    pub power: f64,
    /// The target, in degrees Celsius.
    pub target: i32,
    /// Whether the machine reads the temperature of its air.
    pub sensor: bool,
    /// The floor of the duty, in percent.
    pub floor: u8,
    /// How far above the target the temp can go, in degrees.
    pub overshoot: f64,
}

impl Case {
    /// The case in air of `ambient` degrees, which its sensor reads when
    /// it has one.
    #[must_use]
    pub fn in_air(self, ambient: f64) -> Self {
        Self {
            machine: Machine {
                ambient,
                ..self.machine
            },
            ..self
        }
    }

    /// The cooling section that gives the balance the target and the
    /// floor of the case, which are all that it reads of one.
    fn config(self) -> CoolingConfig {
        CoolingConfig {
            mode: FanMode::Auto,
            target: ControlTarget {
                source: Source::Hashboard,
                temp: Temperature::from_celsius(self.target),
            },
            fixed_fan_pwm: self.floor,
            min_fan_pwm: self.floor,
        }
    }

    fn air(self) -> Option<Temperature> {
        #[allow(clippy::cast_possible_truncation)]
        self.sensor.then(|| {
            Temperature::from_millicelsius((self.machine.ambient_reading() * 1000.0) as i32)
        })
    }

    /// The machine as cold as its air.
    fn cold(self) -> Run {
        let machine = self.machine;
        Run {
            case: self,
            balance: HeatBalance::from_config(&self.config()),
            inputs: Inputs::new(),
            heat: Heat {
                board: machine.ambient,
                sink: machine.ambient,
            },
            past: core::iter::repeat_n(machine.ambient, machine.sensor_dead_time).collect(),
            sensed: machine.ambient,
            air: self.air(),
            ambient: LowPass::ambient(),
            control: LowPass::control(),
            noise: 0.0,
            duty: FanPwm::from_percent(self.floor),
        }
    }

    /// The machine after it mined until a reboot, with a balance that
    /// knows nothing. The sensor reads `board`, and the heatsink is below
    /// it by the inner rise of the load before the reboot, because the
    /// two have not met in the half minute that a reboot takes.
    fn rebooted(self, board: f64, sink: f64) -> Run {
        let mut run = self.cold();
        run.heat = Heat { board, sink };
        run.sensed = board;
        run.past = core::iter::repeat_n(board, self.machine.sensor_dead_time).collect();
        run
    }

    fn run(self, run: &mut Run, seconds: usize, factor: f64) -> Vec<Second> {
        run.run(seconds, self.power * factor, Some(self.power * factor))
    }

    fn target(self) -> f64 {
        f64::from(self.target)
    }
}

/// A machine with the balance on its fan.
struct Run {
    case: Case,
    balance: HeatBalance,
    /// What the loop holds of the rail and of the air between samples.
    inputs: Inputs,
    heat: Heat,
    /// The temperature of the board in each of the last seconds, the
    /// oldest first, which the dead time of the sensor reads from.
    past: VecDeque<f64>,
    /// What the sensor holds.
    sensed: f64,
    /// The reading of the ambient sensor, on a machine that has one.
    air: Option<Temperature>,
    /// The filter that thermal has between that reading and the balance.
    ambient: LowPass,
    /// The filter that thermal has between the sensor and the balance.
    control: LowPass,
    /// How far the sensor reads above the board in this second, in
    /// degrees.
    noise: f64,
    duty: FanPwm,
}

impl Run {
    /// Advance the machine by one second at `power`.
    fn heat(&mut self, power: f64) {
        let machine = self.case.machine;
        self.heat = self.heat.step(machine, power, self.duty);
        self.past.push_back(self.heat.board);
        let delayed = self.past.pop_front().unwrap_or(self.heat.board);
        self.sensed += (delayed - self.sensed) / machine.sensor_lag;
    }

    fn read(&self) -> Temperature {
        let step = self.case.machine.sensor_step;
        let sensed = self.sensed + self.noise;
        #[allow(clippy::cast_possible_truncation)]
        Temperature::from_millicelsius((libm::round(sensed / step) * step * 1000.0) as i32)
    }

    /// Take one second of the sensor into the low-pass of the control
    /// temperature and give its value. The thermal loop does so on each
    /// tick with the rail on or off, because the sensor is that of a
    /// hashboard, which answers with the rail off.
    fn sample_sensor(&mut self) -> Temperature {
        let reading = self.read();
        self.control.update(reading);
        let control = self.control.value().unwrap_or(reading);
        self.control.end_sample();
        control
    }

    /// Move the air of the machine to `ambient` degrees, which its sensor
    /// reads when it has one.
    fn move_air(&mut self, ambient: f64) {
        self.case = self.case.in_air(ambient);
        self.air = self.case.air();
    }

    /// Run for `seconds` at `power`, with the power reading that `seen`
    /// gives of it.
    fn run(&mut self, seconds: usize, power: f64, seen: Option<f64>) -> Vec<Second> {
        (0..seconds)
            .map(|_| {
                self.heat(power);
                let air = self.sample_air();
                let (load, ambient) = self.inputs.take(seen.map(Power::from_watts_f64), air);
                let control = self.sample_sensor();
                let duty = self.balance.update(control, load, ambient, self.duty);
                self.duty = duty.unwrap_or(FanPwm::FULL);
                Second {
                    temp: self.sensed,
                    duty: self.duty,
                }
            })
            .collect()
    }

    /// Stand for `seconds` with the rail cut, as the states of the fan
    /// hold it: the fan runs at the floor, and the balance gets no sample.
    fn rest(&mut self, seconds: usize) {
        self.duty = FanPwm::from_percent(self.case.floor);
        for _ in 0..seconds {
            self.heat(0.0);
            self.sample_air();
            self.sample_sensor();
        }
        self.balance.forget_input();
    }

    /// Take one second of the air into the ambient filter, as the thermal
    /// loop does on each tick with the rail on or off, and give its value.
    fn sample_air(&mut self) -> Option<Temperature> {
        if let Some(reading) = self.air {
            self.ambient.update(reading);
        }
        let air = self.ambient.value();
        self.ambient.end_sample();
        air
    }
}

fn hottest(seconds: &[Second]) -> f64 {
    seconds
        .iter()
        .map(|second| second.temp)
        .fold(f64::MIN, f64::max)
}

fn coldest(seconds: &[Second]) -> f64 {
    seconds
        .iter()
        .map(|second| second.temp)
        .fold(f64::MAX, f64::min)
}

/// The highest duty of a run, in percent.
fn highest_duty(seconds: &[Second]) -> u8 {
    seconds
        .iter()
        .map(|second| second.duty.percent())
        .max()
        .unwrap_or(0)
}

/// The lowest duty of a run, in percent.
fn lowest_duty(seconds: &[Second]) -> u8 {
    seconds
        .iter()
        .map(|second| second.duty.percent())
        .min()
        .unwrap_or(0)
}

/// How many times the duty turned from a rise to a fall or back.
fn reversals(seconds: &[Second]) -> usize {
    let moves = seconds
        .windows(2)
        .map(|pair| i16::from(pair[1].duty.percent()) - i16::from(pair[0].duty.percent()))
        .filter(|step| *step != 0)
        .collect::<Vec<_>>();
    moves
        .windows(2)
        .filter(|pair| (pair[0] > 0) != (pair[1] > 0))
        .count()
}

/// The most turns of the duty in a transient and the settled time after
/// it.
const TURNS: usize = 6;

/// How far from the target a settled temp can stand, in degrees. One
/// percent of duty moves a machine at a low duty by most of it.
const SETTLED_C: f64 = 1.0;

/// How far from the target a settled temp can stand on an invented
/// machine, whose fan curve is not the one of the model, in degrees.
const STRESS_SETTLED_C: f64 = 2.0;

fn assert_settled(settled: &[Second], target: f64, within: f64) {
    assert!(
        hottest(settled) < target + within && coldest(settled) > target - within,
        "the temperature stands between {} and {} at a target of {target}",
        coldest(settled),
        hottest(settled),
    );
}

/// The duty at which a machine stands in hot air, in percent.
const HOT_DUTY: u8 = 90;

/// The least degrees of hot air above the air that the loop takes with
/// no reading, so a loop that goes back to that air moves the duty.
const BLIND_MARGIN_C: f64 = 10.0;

/// The part of one step of the ambient sensor by which hot air swings to
/// each side of an edge of the sensor.
const HOT_AIR_SWING: f64 = 0.25;

/// The seconds of one swing of hot air, so the sensor changes its
/// reading some times in a minute.
const HOT_AIR_PERIOD: f64 = 20.0;

/// The seconds that a machine runs in hot air.
const HOT_SECONDS: usize = 2100;

/// The seconds in hot air after which the duty of a machine is settled.
const HOT_SETTLED_AFTER: usize = 1500;

/// The most percent between the lowest and the highest settled duty in
/// hot air, where one degree of the air moves the duty by more.
const HOT_SPAN: u8 = 2;

/// The seconds of a boot after which its temp is judged. A board that
/// boots at its target stands above it before the law has a sample.
const BOOT_JUDGED_AFTER: usize = 100;

/// The seconds that a machine runs at its load before its supply gives
/// the first power reading.
const WAIT_SECONDS: usize = 30;

/// The seconds of a wait in which a machine at its load comes to rest
/// under the full fan.
const LONG_WAIT_SECONDS: usize = 600;

/// The most seconds that the fan stays at full after the first power
/// reading: the samples that the filter holds, then twelve for its seat
/// and to learn an inner rise.
const HANDOVER_SECONDS: usize = SENSOR_DELAY + 12;

/// The factor within which the balance learns the air conductance of a
/// machine whose fan curve is not the one of the model. The fits stand
/// at up to 2.1, because one duty does not tell the two scales apart.
const CONDUCTANCE_FACTOR: f64 = 2.5;

/// Judge one boot of `case` from a board at `board` degrees and a
/// heatsink at `sink`, with a sensor that reads `offset` degrees above
/// the board. `power_at` gives the power at a second and at a temperature
/// of the board, and `seen_of` the reading of that power.
pub fn boot_holds_the_limit(
    case: Case,
    board: f64,
    sink: f64,
    offset: f64,
    power_at: impl Fn(usize, f64) -> f64,
    mut seen_of: impl FnMut(usize, f64) -> f64,
) {
    let mut run = case.rebooted(board, sink);
    run.sensed = board + offset;
    let boot = (0..1500)
        .map(|second| {
            let power = power_at(second, run.heat.board);
            let seen = seen_of(second, power);
            run.run(1, power, Some(seen))[0]
        })
        .collect::<Vec<_>>();
    assert!(
        hottest(&boot[BOOT_JUDGED_AFTER..]) < case.target() + case.overshoot,
        "a boot rose to {}",
        hottest(&boot[BOOT_JUDGED_AFTER..]),
    );
    assert!(highest_duty(&boot[BOOT_JUDGED_AFTER..]) < 100);
    assert_settled(&boot[1200..], case.target(), SETTLED_C);
}

/// Judge a machine whose times and fan curve are not those of the model,
/// by the wider limits of one.
pub fn invented_machine_settles_with_no_runaway(case: Case) {
    let mut run = case.cold();
    let rise = case.run(&mut run, 1500, 1.0);
    assert!(
        hottest(&rise) < case.target() + case.overshoot,
        "an invented machine of {} W rose to {}",
        case.power,
        hottest(&rise),
    );
    assert_settled(
        &case.run(&mut run, 300, 1.0),
        case.target(),
        STRESS_SETTLED_C,
    );
}

/// Judge the temperature after `warm_up` seconds from a cold machine.
pub fn temperature_settles_at_the_target(case: Case, warm_up: usize) {
    let mut run = case.cold();
    case.run(&mut run, warm_up, 1.0);
    assert_settled(&case.run(&mut run, 300, 1.0), case.target(), SETTLED_C);
}

/// Judge the first rise from cold below, at and above the load, in cold air,
/// in hot air and in the air of the machine.
pub fn first_warm_up_stays_under_the_limit_at_each_power_and_in_each_air(case: Case) {
    for ambient in [5.0, case.machine.ambient, 40.0] {
        for factor in [0.6, 1.0, 1.25] {
            let case = case.in_air(ambient);
            let rise = case.run(&mut case.cold(), 1200, factor);
            if case.machine.coldest_at(case.power * factor) > case.target() {
                // No duty holds the target, so the law gives all.
                assert_eq!(rise[rise.len() - 1].duty, FanPwm::FULL);
                continue;
            }
            assert!(
                hottest(&rise) < case.target() + case.overshoot,
                "{} W in air of {ambient} C rose to {}",
                case.power * factor,
                hottest(&rise),
            );
        }
    }
}

/// Judge the rise that follows a rest with the rail off, after a load from
/// cold.
pub fn warm_up_after_a_rail_cut_does_not_pass_the_limit(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1200, 1.0);
    run.rest(240);
    let rise = case.run(&mut run, 900, 1.0);
    assert!(
        hottest(&rise) < case.target() + case.overshoot,
        "{} W rose to {} after the cut",
        case.power,
        hottest(&rise),
    );
    assert_settled(&rise[600..], case.target(), SETTLED_C);
}

/// Judge the time after the mode changes under load, where the balance
/// starts with no scale.
pub fn switch_to_the_balance_under_load_stays_under_the_limit(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1500, 1.0);
    // The fan keeps the duty of the law before, and the balance of a
    // new mode starts with no scale.
    run.balance = HeatBalance::from_config(&case.config());
    let switched = case.run(&mut run, 900, 1.0);
    assert!(
        hottest(&switched) < case.target() + case.overshoot,
        "{} W rose to {} after the switch",
        case.power,
        hottest(&switched),
    );
    assert_settled(&switched[600..], case.target(), SETTLED_C);
}

/// Judge the first second after the load steps up.
pub fn duty_moves_on_the_sample_of_a_power_step(case: Case) {
    let mut run = case.cold();
    let before = case.run(&mut run, 1200, 1.0);
    let last = before[before.len() - 1];
    let after = case.run(&mut run, 1, 1.2);
    assert!(
        after[0].duty > last.duty,
        "the duty stayed at {:?} on a power step of {} W",
        last.duty,
        case.power,
    );
    assert!(after[0].temp - last.temp < 1.0);
}

/// Judge the first sample after the balance forgets its input, with the fan at
/// its floor.
pub fn duty_follows_the_scales_on_the_first_sample_after_a_gap(case: Case) {
    let mut run = case.cold();
    let before = case.run(&mut run, 1200, 1.0);
    let settled = before[before.len() - 1].duty;
    run.balance.forget_input();
    run.duty = FanPwm::from_percent(case.floor);
    let after = case.run(&mut run, 1, 1.0);
    assert_eq!(after[0].duty, settled);
}

/// Judge the transient after the load steps up, and the settled end of it.
pub fn temperature_stays_under_the_limit_through_a_power_step(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1200, 1.0);
    let transient = case.run(&mut run, 900, 1.2);
    assert!(
        hottest(&transient) < case.target() + case.overshoot,
        "{} W rose to {} after the step",
        case.power,
        hottest(&transient),
    );
    assert_settled(&transient[600..], case.target(), SETTLED_C);
}

/// Judge the wait for the first power reading under load, then the
/// warm-up that follows it.
pub fn balance_waits_for_the_first_power_reading(case: Case) {
    let mut run = case.cold();
    let waited = run.run(WAIT_SECONDS, case.power, None);
    assert!(waited.iter().all(|second| second.duty == FanPwm::FULL));
    assert!(run.balance.conductance(run.duty).is_none());
    let seen = case.run(&mut run, 1200, 1.0);
    assert!(
        hottest(&seen) < case.target() + case.overshoot,
        "{} W rose to {} after it waited for its first power reading",
        case.power,
        hottest(&seen),
    );
    assert_settled(&seen[900..], case.target(), SETTLED_C);
}

/// Judge the seconds that the fan stays at full after the first power
/// reading, which follows a long wait under load.
pub fn full_fan_of_a_long_wait_ends_after_the_first_power_reading(case: Case) {
    let mut run = case.cold();
    let waited = run.run(LONG_WAIT_SECONDS, case.power, None);
    assert!(waited.iter().all(|second| second.duty == FanPwm::FULL));
    let seen = case.run(&mut run, 1200, 1.0);
    let full = seen
        .iter()
        .take_while(|second| second.duty == FanPwm::FULL)
        .count();
    assert!(
        full > 0 && full < HANDOVER_SECONDS,
        "{} W kept the full fan for {full} s after its first power reading",
        case.power,
    );
    assert_settled(&seen[900..], case.target(), SETTLED_C);
}

/// The part of its load at which a machine in cold air stays colder under
/// the full fan than the air that the loop takes for it.
const COLD_LOAD: f64 = 0.3;

/// How far below the air that the loop takes for it a board at its whole
/// load stands under the full fan, in degrees.
const COLD_MARGIN_C: f64 = 5.0;

/// Judge the end of the full fan after a long wait in air that is colder
/// than the loop takes it to be: at a part of the load, and at the whole
/// load with a floor of zero, which stops the fan of a board under load.
pub fn full_fan_of_a_wait_ends_on_a_board_colder_than_the_assumed_air(case: Case) {
    let case = Case {
        sensor: false,
        ..case
    };
    cold_wait_hands_the_fan_over(case.in_air(5.0), COLD_LOAD);
    let rise = case.machine.coldest_at(case.power) - case.machine.ambient;
    let stopped = Case { floor: 0, ..case };
    cold_wait_hands_the_fan_over(
        stopped.in_air(AMBIENT.celsius_f64() - rise - COLD_MARGIN_C),
        1.0,
    );
}

/// Judge the full fan of a long wait at `load` parts of the load, and
/// the time after the first power reading ends it on a board that the
/// wait left colder than the assumed air.
fn cold_wait_hands_the_fan_over(case: Case, load: f64) {
    let mut run = case.cold();
    let waited = run.run(LONG_WAIT_SECONDS, case.power * load, None);
    assert!(waited.iter().all(|second| second.duty == FanPwm::FULL));
    assert!(run.sensed < AMBIENT.celsius_f64());
    let seen = case.run(&mut run, 1500, load);
    assert!(
        seen[HANDOVER_SECONDS..]
            .iter()
            .all(|second| second.duty < FanPwm::FULL),
        "{} W in cold air kept the full fan after its first power reading",
        case.power * load,
    );
    assert!(
        hottest(&seen) < case.target() + case.overshoot,
        "{} W in cold air rose to {} after its first power reading",
        case.power * load,
        hottest(&seen),
    );
}

/// Judge the load that returns after a time at a small part of itself with
/// no power reading.
pub fn load_that_returns_after_the_power_reading_stops_stays_under_the_limit(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1500, 1.0);
    run.run(1500, case.power * 0.3, None);
    let back = run.run(1500, case.power, None);
    assert!(
        hottest(&back) < case.target() + case.overshoot,
        "{} W rose to {} when its load returned",
        case.power,
        hottest(&back),
    );
    assert_settled(&back[1200..], case.target(), SETTLED_C);
}

/// The part of its load to which a machine drops with no power reading.
const DROP_LOAD: f64 = 0.05;

/// The seconds of a drop that ends with the heatsink still warm.
const SHORT_DROP_SECONDS: usize = 120;

/// The seconds of a drop that ends with the machine near its air.
const LONG_DROP_SECONDS: usize = 1200;

/// The times that a machine stands at [`DROP_LOAD`] with no power
/// reading.
const DROPS: [usize; 2] = [SHORT_DROP_SECONDS, LONG_DROP_SECONDS];

/// The seconds that a machine runs at its load before a fault of its
/// power reading, and after it.
const FAULT_LOAD_SECONDS: usize = 1500;

/// The seconds after such a fault at which the temp is settled.
const FAULT_SETTLED_AFTER: usize = 1200;

/// The seconds that a machine stands at a reading of zero watts before
/// the reading stops.
const ZERO_SECONDS: usize = 600;

/// Judge the load that drops to a small part of itself and returns, both
/// with no power reading, after a short and a long drop.
pub fn load_drop_with_no_power_reading_stays_under_the_limit(case: Case) {
    for seconds in DROPS {
        let mut run = case.cold();
        case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
        run.run(seconds, case.power * DROP_LOAD, None);
        let back = run.run(FAULT_LOAD_SECONDS, case.power, None);
        assert!(
            hottest(&back) < case.target() + case.overshoot,
            "{} W rose to {} when its load returned after {seconds} s",
            case.power,
            hottest(&back),
        );
        assert_settled(&back[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
    }
}

/// Judge the load that returns with its power reading after a drop with
/// none, by the limit and by a fan that keeps above its floor.
pub fn power_reading_that_returns_after_a_blind_load_change_stays_under_the_limit(case: Case) {
    for seconds in DROPS {
        let mut run = case.cold();
        case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
        run.run(seconds, case.power * DROP_LOAD, None);
        let back = case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
        assert!(
            hottest(&back) < case.target() + case.overshoot,
            "{} W rose to {} when its load and its reading returned after {seconds} s",
            case.power,
            hottest(&back),
        );
        // The drop went to the load of the filter, so the inner rise is
        // that of the machine and gives the returned power its duty.
        assert!(
            lowest_duty(&back) > case.floor,
            "the fan of {} W fell to its floor when its reading returned after {seconds} s",
            case.power,
        );
        assert_settled(&back[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
    }
}

/// Judge the load that returns with no power reading after the last
/// reading was zero watts, by the limit and by when the fan leaves its
/// floor.
pub fn load_that_returns_after_a_held_zero_stays_under_the_limit(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
    run.run(ZERO_SECONDS, 0.0, Some(0.0));
    let back = run.run(FAULT_LOAD_SECONDS, case.power, None);
    assert!(
        hottest(&back) < case.target() + case.overshoot,
        "{} W rose to {} when its load returned after a reading of zero watts",
        case.power,
        hottest(&back),
    );
    let floor = back
        .iter()
        .take_while(|second| second.duty.percent() <= case.floor)
        .count();
    // A fan that leaves its floor on the first sample leaves no time at
    // the floor to judge.
    assert!(
        floor > 0,
        "the fan of {} W left its floor before the board showed a load",
        case.power,
    );
    assert!(
        hottest(&back[..floor]) < case.target(),
        "the fan of {} W kept its floor until the board passed its target",
        case.power,
    );
    assert_settled(&back[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
}

/// The part of its load to which a machine grows with no power reading.
const GROWN_LOAD: f64 = 1.3;

/// Judge the load that grows with no power reading, where the duty
/// moves only after the temperature does.
pub fn load_growth_with_no_power_reading_stays_under_the_limit(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
    let grown = run.run(FAULT_LOAD_SECONDS, case.power * GROWN_LOAD, None);
    assert!(
        hottest(&grown) < case.target() + case.overshoot,
        "{} W rose to {} when its load grew with no power reading",
        case.power,
        hottest(&grown),
    );
    assert_settled(&grown[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
}

/// Judge the load that returns after a time with a power reading of zero
/// watts.
pub fn temperature_stays_under_the_limit_after_a_rail_at_zero_watts(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1500, 1.0);
    run.run(600, 0.0, Some(0.0));
    let back = case.run(&mut run, 1500, 1.0);
    assert!(
        hottest(&back) < case.target() + case.overshoot,
        "{} W rose to {} after the rail stood at zero watts",
        case.power,
        hottest(&back),
    );
}

/// Judge the load that follows a start from cold at zero watts.
pub fn load_after_an_idle_start_at_zero_watts_stays_under_the_limit(case: Case) {
    let mut run = case.cold();
    let idle = run.run(1800, 0.0, Some(0.0));
    assert!(idle.iter().all(|second| second.duty == FanPwm::FULL));
    let load = case.run(&mut run, 1500, 1.0);
    assert!(
        hottest(&load) < case.target() + case.overshoot,
        "{} W rose to {} after an idle start at zero watts",
        case.power,
        hottest(&load),
    );
    assert_settled(&load[1200..], case.target(), SETTLED_C);
}

/// Judge the conductance the balance holds after a load from cold against
/// the one of the model.
pub fn balance_learns_the_conductance(case: Case) {
    let mut run = case.cold();
    let settled = case.run(&mut run, 1200, 1.0);
    let duty = settled[settled.len() - 1].duty;
    let learned = run
        .balance
        .conductance(duty)
        .expect("the balance has a power")
        .mw_per_celsius();
    let real = case.machine.air_conductance(duty) * 1000.0;
    // One duty does not tell the filter how the rise splits between
    // its two scales, so the conductance is right within a factor.
    assert!(
        f64::from(learned) > real / CONDUCTANCE_FACTOR
            && f64::from(learned) < real * CONDUCTANCE_FACTOR,
        "the balance holds {learned} mW/C where the machine has {real}",
    );
}

/// Judge the time after the target drops under load.
pub fn target_step_settles_with_few_turns_of_the_fan(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1500, 1.0);
    let lower = Case {
        target: case.target - 5,
        ..case
    };
    run.balance.reconfigure(&lower.config());
    let step = case.run(&mut run, 900, 1.0);
    assert!(
        reversals(&step) <= TURNS,
        "the duty of {} W turned {} times",
        case.power,
        reversals(&step),
    );
    assert!(coldest(&step) > case.target() - 5.0 - case.overshoot);
    assert_settled(&step[600..], case.target() - 5.0, SETTLED_C);
}

/// Judge the settled time after a load from cold, by the span the duty moves
/// in.
pub fn settled_fan_does_not_swing(case: Case) {
    let mut run = case.cold();
    case.run(&mut run, 1500, 1.0);
    let settled = case.run(&mut run, 600, 1.0);
    let lowest = lowest_duty(&settled);
    assert!(
        highest_duty(&settled) - lowest <= 2,
        "the settled duty of {} W swings from {lowest} to {}",
        case.power,
        highest_duty(&settled),
    );
}

/// The settled duty of a machine keeps inside [`HOT_SPAN`] in hot air
/// that swings across an edge of the ambient sensor.
pub fn settled_fan_does_not_swing_in_hot_air(case: Case) {
    let step = case.machine.ambient_step;
    assert!(case.sensor, "the case has no ambient sensor");
    assert!(step > 0.0, "the ambient sensor of the case has no step");
    let hot = case
        .machine
        .air_for(case.power, case.target(), FanPwm::from_percent(HOT_DUTY));
    // The air at which the sensor changes from one reading to the next,
    // below `hot` by more than the swing, so the fan keeps under full duty.
    let edge = (libm::floor(hot / step) - 0.5) * step;
    let mut run = case.in_air(edge).cold();
    let seconds = (0..HOT_SECONDS)
        .map(|second| {
            #[allow(clippy::cast_precision_loss)]
            let turn = second as f64 / HOT_AIR_PERIOD;
            let swing = libm::sin(core::f64::consts::TAU * turn);
            run.move_air(edge + HOT_AIR_SWING * step * swing);
            case.run(&mut run, 1, 1.0)[0]
        })
        .collect::<Vec<_>>();
    let settled = &seconds[HOT_SETTLED_AFTER..];
    let lowest = lowest_duty(settled);
    assert!(
        highest_duty(settled) < 100,
        "the fan of {} W stands at full duty, which cannot swing",
        case.power,
    );
    assert!(
        highest_duty(settled) - lowest <= HOT_SPAN,
        "the settled duty of {} W swings from {lowest} to {} in hot air",
        case.power,
        highest_duty(settled),
    );
}

/// How far the sensor of the noise check reads off the board in each
/// second, to one side or the other, in degrees.
const NOISE_SPAN_C: f64 = 0.5;

/// The most that the settled duty deviates from its mean under that
/// noise, as the root of the mean square, in percent. The bench fit gives
/// 0.49 with the low-pass of thermal and 1.02 with the sensor as it reads.
const NOISE_DEVIATION: f64 = 0.7;

/// The settled duty of a machine keeps inside [`NOISE_DEVIATION`] in the
/// air of [`HOT_DUTY`], with a sensor that reads off by [`NOISE_SPAN_C`]
/// in each second.
pub fn settled_fan_does_not_follow_the_noise_of_the_sensor(case: Case) {
    let hot = case
        .machine
        .air_for(case.power, case.target(), FanPwm::from_percent(HOT_DUTY));
    let mut run = case.in_air(hot).cold();
    // A fixed sequence, so each run of the check judges the same noise.
    let mut state: u32 = 1;
    let seconds = (0..HOT_SECONDS)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // The high bits, because the low bits of the sequence repeat
            // in a few steps.
            run.noise = if state < u32::MAX / 2 {
                -NOISE_SPAN_C
            } else {
                NOISE_SPAN_C
            };
            case.run(&mut run, 1, 1.0)[0]
        })
        .collect::<Vec<_>>();
    let settled = &seconds[HOT_SETTLED_AFTER..];
    assert!(
        highest_duty(settled) < 100,
        "the fan of {} W stands at full duty, which cannot follow the noise",
        case.power,
    );
    let duties = || {
        settled
            .iter()
            .map(|second| f64::from(second.duty.percent()))
    };
    #[allow(clippy::cast_precision_loss)]
    let count = settled.len() as f64;
    let mean = duties().sum::<f64>() / count;
    let deviation = libm::sqrt(
        duties()
            .map(|duty| (duty - mean) * (duty - mean))
            .sum::<f64>()
            / count,
    );
    assert!(
        deviation <= NOISE_DEVIATION,
        "the settled duty of {} W deviates by {deviation} percent under the noise of its sensor",
        case.power,
    );
}

/// Judge the first second with no power reading, after a load with one.
pub fn duty_does_not_jump_when_the_power_reading_stops(case: Case) {
    let mut run = case.cold();
    let before = case.run(&mut run, 1200, 1.0);
    let duty = before[before.len() - 1].duty;
    let blind = run.run(1, case.power, None);
    assert_eq!(blind[0].duty, duty);
}

/// The part of its load from which a machine ramps before its power
/// reading stops.
const RAMP_START_LOAD: f64 = 0.3;

/// The seconds of that ramp. They are fewer than [`SENSOR_DELAY`], so the
/// filter took no reading of the ramp when the reading stops.
const RAMP_SECONDS: usize = 5;

/// Judge the power reading that stops at the end of a ramp of the load,
/// for one late round of the supply and for good. The duty of the first
/// samples with no reading is that of the load before the ramp.
pub fn power_reading_that_stops_after_a_load_ramp_stays_under_the_limit(case: Case) {
    for lost in [POWER_NEIGHBOURS, FAULT_LOAD_SECONDS] {
        let mut run = case.cold();
        case.run(&mut run, FAULT_LOAD_SECONDS, RAMP_START_LOAD);
        for second in 1..=RAMP_SECONDS {
            #[allow(clippy::cast_precision_loss)]
            let part = second as f64 / RAMP_SECONDS as f64;
            case.run(
                &mut run,
                1,
                RAMP_START_LOAD + (1.0 - RAMP_START_LOAD) * part,
            );
        }
        let mut after = run.run(lost, case.power, None);
        after.extend(case.run(&mut run, FAULT_LOAD_SECONDS - lost, 1.0));
        assert!(
            hottest(&after) < case.target() + case.overshoot,
            "{} W rose to {} when its power reading stopped for {lost} s after a ramp",
            case.power,
            hottest(&after),
        );
        assert_settled(&after[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
    }
}

/// The factor of its load at which a false power reading stands far above
/// a machine.
pub(crate) const FALSE_HIGH: f64 = 50.0;

/// The false power readings of a machine, as factors of its load: one far
/// above the load and one of zero watts.
const FALSE_READINGS: [f64; 2] = [FALSE_HIGH, 0.0];

/// Judge the time after a false power reading that stands for as many
/// samples as the median of the filter outvotes. A high reading gives the
/// duty of its power while it stands, so the board can cool, and it must
/// not heat.
pub fn false_power_reading_does_not_raise_the_temperature(case: Case) {
    for factor in FALSE_READINGS {
        for samples in 1..=POWER_NEIGHBOURS {
            let mut run = case.cold();
            case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
            run.run(samples, case.power, Some(case.power * factor));
            let after = case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
            assert!(
                hottest(&after) < case.target() + SETTLED_C,
                "{} W rose to {} after a false power reading of {samples} s",
                case.power,
                hottest(&after),
            );
            assert_settled(&after[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
        }
    }
}

/// Judge the time with no power reading after false readings that stood
/// for the last samples before the reading stopped, where no later
/// reading outvotes them.
pub fn false_power_reading_before_the_reading_stops_does_not_raise_the_temperature(case: Case) {
    for factor in FALSE_READINGS {
        for samples in 1..=POWER_NEIGHBOURS {
            let mut run = case.cold();
            case.run(&mut run, FAULT_LOAD_SECONDS, 1.0);
            run.run(samples, case.power, Some(case.power * factor));
            let blind = run.run(FAULT_LOAD_SECONDS, case.power, None);
            assert!(
                hottest(&blind) < case.target() + SETTLED_C,
                "{} W rose to {} after a false power reading of {samples} s and no reading",
                case.power,
                hottest(&blind),
            );
            assert_settled(&blind[FAULT_SETTLED_AFTER..], case.target(), SETTLED_C);
        }
    }
}

/// Judge the time with no ambient reading, in air hotter than the ambient
/// the model assumes.
pub fn duty_holds_when_the_ambient_reading_stops(case: Case) {
    // Hot air is far from the air that the loop takes with no reading,
    // and each machine can hold its target in it.
    let hot = case
        .machine
        .air_for(case.power, case.target(), FanPwm::from_percent(HOT_DUTY));
    assert!(
        hot > AMBIENT.celsius_f64() + BLIND_MARGIN_C,
        "the hot air of {} W is too near the air that the loop takes with no reading",
        case.power,
    );
    let case = case.in_air(hot);
    let mut run = case.cold();
    let before = case.run(&mut run, 1500, 1.0);
    run.air = None;
    let blind = case.run(&mut run, 90, 1.0);
    assert_eq!(blind[0].duty, before[before.len() - 1].duty);
    assert!(hottest(&blind) < case.target() + SETTLED_C);
}
