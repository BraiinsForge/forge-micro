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

//! The fan duty from the heat balance of the machine, in `f64` on
//! `no_std`.
//!
//! One set of constants drives each machine. Each constant is a ratio or a
//! count, and its doc gives its reason. The two scales in which machines
//! differ are states of a filter, which learns them while the machine runs.
//!
//! # How it works, in simple terms
//!
//! Each second the law answers one question: which duty holds the board
//! at the target? It needs three things for the answer.
//!
//! **A picture of the heat.** The heat goes one way. The power heats the
//! board, the board gives its heat to the heatsink, and the fan blows the
//! heat of the heatsink into the air. Heat moves only down a difference
//! of temperature, as water runs only down a slope. The board thus stands
//! above the heatsink, and the heatsink stands above the air. More power
//! or a slower fan makes each difference larger.
//!
//! **Two numbers for one machine.** `inner` is how many degrees the board
//! stands above its heatsink for each watt. `ratio` is how many degrees
//! the heatsink stands above the air at full duty, as a part of that
//! inner rise. With the two numbers the answer is plain arithmetic. An
//! example with invented numbers: a board of 100 W with an `inner` of 0.2
//! stands 20 degrees above its heatsink. A target of 65 C in air of 25 C
//! gives 40 degrees in all, so 20 degrees stay for the heatsink above the
//! air. With a `ratio` of 0.5 the fan at full duty holds the heatsink 10
//! degrees above the air, so half of the full airflow holds it at 20.
//! The fan curve then gives the duty for that airflow, which is 54
//! percent.
//!
//! **A way to learn the two numbers.** Nobody gives them to the law, so a
//! Kalman filter learns them while the machine runs. The filter holds
//! five beliefs: the temperature of the board, the temperature of the
//! heatsink, the two numbers and the power. Beside each belief it holds
//! how sure it is of it. Each second it does three things:
//!
//! 1. It predicts. From its beliefs and from the duty and the air of
//!    that second, it computes the temperature that the sensor will
//!    show. It also becomes a little less sure, because the picture is
//!    not exact.
//! 2. It compares. The difference between the reading of the sensor and
//!    the prediction is its error.
//! 3. It corrects. It divides the error among the five beliefs. A belief
//!    that it is not sure of takes a large part, and a belief that it is
//!    sure of takes a small part.
//!
//! The supply reads the power, so the filter is sure of it and gives it
//! no part of the error. When that reading stops, the power is the
//! belief that the filter is least sure of, and it takes most of the
//! error. The filter thus follows a load that it cannot see by the
//! temperature of the board, and it keeps the two numbers that it
//! learned.
//!
//! After a boot the filter knows nothing of `inner`, so the first errors
//! go to `inner` almost whole. The law thus learns the machine during the
//! warm-up.
//!
//! **Why the board comes to the target.** When the board is hotter than
//! the filter predicted, the correction makes `inner` larger. A larger
//! `inner` asks for more airflow, so the fan turns faster. This continues
//! until the prediction and the sensor agree, and they agree only at the
//! target. The law thus needs no integral term.
//!
//! **Why the fan moves before the temperature does.** The power, the
//! target and the air are in the arithmetic of the second paragraph. A
//! change of the power or of the target gives a new duty in the same
//! second. Thermal smooths the reading of the air, so a change of the
//! air moves the duty as [`ubos_thermal::Handle::ambient`] follows it.
//!
//! Two things help to read the sections below. The sensor shows the board
//! [`SENSOR_DELAY`] samples late, so the filter predicts and compares for
//! that past moment, with the power and the duty of that moment. In the
//! model, `d(board)/dt` is how fast the temperature of the board moves,
//! in degrees for each sample, and [`BOARD_SAMPLES`] and [`SINK_SAMPLES`]
//! are the samples that the board and the heatsink take to follow a
//! change.
//!
//! # The model
//!
//! ```text
//! BOARD_SAMPLES * d(board)/dt = inner * power - (board - sink)
//! SINK_SAMPLES  * d(sink)/dt  = ratio * (board - sink) - airflow * (sink - ambient)
//! temp = board, SENSOR_DELAY samples late
//! ```
//!
//! `temp` is the control temperature, which is the value the loop regulates.
//! Thermal gives it through a low-pass, which takes most of the noise of
//! the sensor from the duty. The model has no state for that low-pass,
//! and the checks of `test_util` hold its times with it in front.
//! `board` is the part that the power heats and `sink` is the heatsink
//! that the air cools, and no sensor reads the heatsink. Machines differ
//! in two scales only, which [`Filter`] learns: `inner` is the rise from the heatsink
//! to the board for each watt, and `ratio` is the rise from the air to
//! the heatsink at full duty over that inner rise. The times are those of
//! each machine, because a machine of more power has a heat capacity and
//! a conductance that are larger by the same factor. The heat capacity of
//! the board is thus `BOARD_SAMPLES / inner`, and it moves with what the
//! filter learns.
//!
//! At a steady temperature the airflow that holds the target is then:
//!
//! ```text
//! airflow = ratio * inner * power / (target - ambient - inner * power)
//! ```
//!
//! The denominator is the room: the degrees that stay for the heatsink
//! above the air.
//!
//! # The fan curve
//!
//! [`airflow`] turns a duty into the part of the cooling at full duty
//! that it buys. The speed of a PWM fan follows the duty in a line from
//! its lowest duty to full, and below that duty the fan holds its lowest
//! speed, so the curve is flat under [`LOWEST_DUTY`]. Above it the
//! cooling follows the duty to the power of [`AIRFLOW_EXPONENT`]. The
//! airflow is that of the duty that the law commanded.
//!
//! # The filter
//!
//! [`Filter`] is an extended Kalman filter of the model. Its state has
//! the five values of [`State`], and its covariance is a matrix of five
//! by five:
//!
//! | State | Holds | First value | First deviation |
//! |---|---|---|---|
//! | `Board` | the temperature of the board | the first reading | [`SENSOR_NOISE_C`] |
//! | `Sink` | the temperature of the heatsink | the first reading | half of the rise of the board above the air |
//! | `Inner` | the inner rise for each watt | zero | [`UNKNOWN`], which is large beside each value |
//! | `Ratio` | the logarithm of the ratio | zero, so a ratio of one | [`RATIO_SPAN`], a factor of two |
//! | `Load` | the power of the rail | zero | zero |
//!
//! The sensor shows the board [`SENSOR_DELAY`] samples late. The filter
//! thus keeps the inputs of that many samples, and each step runs on the
//! oldest of them, where the reading is true. One sample is four steps:
//!
//! 1. [`Filter::take_power`] grows the variance of the load by the
//!    square of [`LOAD_DRIFT`] of [`Filter::peak`]. [`Filter::correct`]
//!    then takes the power of the sample with a noise of zero, so the
//!    load is that power and has no variance. That power is
//!    [`Delay::median_power`], the median of the reading and of its
//!    neighbours, so a false reading of [`POWER_NEIGHBOURS`] samples or
//!    fewer among true ones does not reach the load. The filter takes no
//!    reading that has a sample with no reading among its later
//!    neighbours, so a false one before the reading stops does not
//!    reach the load. After a sample with no reading the median has
//!    fewer readings, and a false one below the load can pass. A sample
//!    with no power reading has no such correction.
//! 2. [`Filter::predict`] moves the two temperatures by one step of the
//!    model, and the covariance by the Jacobian of that step. It then adds
//!    the noise of one sample: [`MODEL_ERROR_C`] to each temperature,
//!    [`INNER_DRIFT`] to the inner rise on a sample whose power the
//!    filter took, and [`RATIO_DRIFT`] to the ratio.
//! 3. [`Filter::correct`] takes the reading of the board. The gain of each
//!    state is its covariance with the board over the variance of the
//!    difference, which is that of the board plus [`SENSOR_NOISE_C`]
//!    squared. Each state moves by its gain times the difference.
//! 4. [`Filter::bound`] keeps the inner rise and the load at zero or
//!    above.
//!
//! The median of the power is the filter's, for three reasons:
//!
//! - The filter runs [`SENSOR_DELAY`] samples in the past, so it holds
//!   the later readings of each sample. A median with later readings
//!   costs the supply a delay of each reading, and one with none lags
//!   each step of the power.
//! - The duty takes the newest reading as it is, so a step of the power
//!   moves the fan on its sample. Only the load of the filter takes the
//!   median, and one value of the supply cannot serve both.
//! - The filter is the one reader that takes a power with no noise, so
//!   one false reading costs it more than it costs each other reader.
//!
//! The supply marks a round whose read failed, see
//! [`ubos_psu::PsuReading`], and the loop gives the balance no power of
//! such a round. The median judges a value that a good read gave.
//!
//! The model uses the inner rise and the load only as their product, so
//! one reading of the board cannot move both. With a power reading the
//! load is known, and the inner rise is the state that drifts. With no
//! reading the load is the state that drifts, and the inner rise stands.
//! The filter then keeps what it learned of the machine, and a reading
//! that returns finds the inner rise that it left.
//!
//! The filter counts the power in watts, so it takes no sample before
//! the supply gave a power above zero, and the fan runs at full until
//! then.
//!
//! The scales have no dynamics of their own. Only a correction moves
//! them, and only as far as the covariance ties them to the board.
//!
//! The filter is an extended one: the Jacobian in the second step is the
//! model as a straight line at the present estimate. The model is such a
//! line in the two temperatures. It holds the inner rise and the load as
//! their product, which is a line in the one of the two that drifts
//! while the other stands. Only the ratio bends it beyond that, and what
//! the line drops is a hundredth of [`MODEL_ERROR_C`] in one sample.
//!
//! # The feedback
//!
//! The duty comes from the two scales and the present power, by the
//! formula of the first section. A change of the power or of the target
//! thus moves the duty on the same sample. A change of the air moves it
//! as fast as the ambient of thermal follows the air, see
//! [`ubos_thermal::Handle::ambient`].
//!
//! The inner rise is the one state that drifts fast. A temperature that
//! the model cannot explain moves it, and the duty with it, until the
//! temperature is at the target. One drifting state for one sensor is
//! what brings a loop to its target with no offset, so the law has no
//! other feedback and no margin on its estimate.
//!
//! On a sample with no power reading the present power is
//! [`Filter::unread_power`], and the load is the one state that drifts fast. A
//! load that changes moves the temperature, the temperature moves the
//! estimate of the load, and the estimate moves the duty. A reading of
//! zero watts that stops is thus no reason for the floor: the fan leaves
//! the floor when the board shows a load.
//!
//! With no power reading and no inner rise the filter cannot estimate a
//! load, because neither of the two moves the prediction while the other
//! is zero. The fan then runs at full, as it does before the first
//! power.
//!
//! [`Filter::airflow_for`] is the steady state of the model that
//! [`Filter::predict`] steps. The two must stay one model: the filter
//! stops where its prediction meets the sensor, and that is at the
//! target only when the duty comes from the same equations.
//!
//! The ratio drifts a hundred times slower, because it belongs to the
//! heatsink and the fan. A steady fan shows the filter nothing of it, so
//! its variance stops at its first value.
//!
//! # What the filter cannot learn
//!
//! - At one duty the samples do not tell the inner rise from the rise
//!   of the heatsink above the air. The first value of the ratio decides
//!   the split until the fan moves, so [`HeatBalance::conductance`] can
//!   be wrong by a factor while the duty is correct. Its series shows a
//!   change on one machine, and two machines do not compare by it.
//! - [`BOARD_SAMPLES`], [`SINK_SAMPLES`], [`SENSOR_DELAY`] and
//!   [`AIRFLOW_EXPONENT`] are constants. On a machine whose times or fan
//!   curve differ, the scales that the filter learns at one target give a
//!   duty that is some percent wrong at the next one. The inner rise then
//!   corrects the duty by about one percent in a minute.
//! - [`MODEL_ERROR_C`] is above [`SENSOR_NOISE_C`], so most of a fast
//!   change that the model lacks goes into the two temperatures. A lower
//!   value makes the scales follow faster, and it also makes a step of
//!   the power in one sample look like a change of the machine.
//! - A supply that never gives a power above zero leaves the law with no
//!   duty to give and the fan at full, so the balance needs a supply
//!   that measures its rail or its input.
//! - A false power reading that stands for more than
//!   [`POWER_NEIGHBOURS`] samples passes the median. The filter takes it
//!   for the load, and the inner rise moves by the heat that the reading
//!   predicts and the board does not show. A reading above the load
//!   also stays in [`Filter::peak`] until the next boot. With no power
//!   reading the estimate of the load then moves with the noise of the
//!   sensor, and the duty swings.
//! - With no power reading the estimate of the load is [`SENSOR_DELAY`]
//!   samples behind the board, so the duty moves only after the
//!   temperature does. The duty of the sample at which the reading
//!   stops is thus that of the power of [`SENSOR_DELAY`] samples before.
//! - With no power reading each error of the model goes to the load: a
//!   change of the air that the ambient does not show, or of the
//!   machine, reads as a change of the power.
//! - A reading that stops before the load is at its usual value leaves
//!   a small [`Filter::peak`]. The estimate then follows a larger load
//!   more slowly.
//! - The duty has steps of one percent. At a low duty one step can move a
//!   board by more than a degree, so a steady temperature can stand that
//!   far from the target.
//! - An error of one degree in the ambient, or in the inner rise times
//!   the power, changes the airflow by one part in the room. In cool air
//!   the room is large, and such an error moves the duty by less than one
//!   percent. In the hottest air that the machine can hold, the room is
//!   small, and the same error moves the duty by some percent.
//! - An ambient sensor can read in steps of one degree. With the air
//!   near a step, its reading changes between two values many times in a
//!   minute. The filter of thermal keeps most of that error from the
//!   duty. Its cost is that the ambient stands behind air that heats,
//!   by the lag of [`ubos_thermal::Handle::ambient`], and the inner rise
//!   takes that error.
//! - The noise of the board sensor moves the inner rise by
//!   [`INNER_DRIFT`]. The low-pass of thermal on the control temperature
//!   makes that noise smaller and does not remove it, and no filter of
//!   the ambient changes it. In a small room the duty thus varies more
//!   than in a large one.
//!
//! After a gap in the samples the filter takes its two temperatures
//! again from the next reading and keeps its scales, see
//! [`Filter::unseat`].
//!
//! # The record of the law
//!
//! The sections below hold what the code cannot show: the bench runs
//! behind the law, the questions that no run answered, the procedure to
//! check a change, and the sources of the theory. Their numbers are bench
//! data. The law holds none of them.
//!
//! # What the bench board showed
//!
//! A board of 38 W ran the law. A second machine ran it with the same code
//! and the same constants, and its results are not in this tree.
//!
//! | Machine | Case | Furthest from the target | At the target |
//! |---|---|---|---|
//! | 38 W | Boots from 35 C, 51 C and 53.5 C to 60 C | 2.5 C above, each time | within 0.5 C after 11 minutes |
//! | 38 W | Target 60 C to 65 C | 2.5 C above | after 10 minutes |
//! | 38 W | Target 65 C to 50 C | 1.0 C below | within 0.5 C after 11 minutes |
//! | 38 W | Target 50 C to 80 C | 2.5 C above, and not at its peak | not after 13 minutes, when the run stopped |
//! | 38 W | Target 80 C to 65 C | 0.5 C below | within 0.5 C after 7 minutes |
//!
//! - In each case the fan moved on the sample of the config write, before
//!   the temperature moved. It moved in one direction and then came back
//!   slowly, so the fan and the temperature did not swing.
//! - The PID ran one boot of the board of 38 W. It also went 2.5 C above
//!   the target, and its fan went to 53 percent before it came back to 43.
//!
//! A replay of the boots of the board of 38 W through the filter shows why
//! a warm-up goes above the target:
//!
//! - The filter learns the inner rise in the first minute, but the ratio
//!   moves for six minutes. The duty follows the ratio, so the fan is some
//!   percent too low when the board passes the target.
//! - The filter puts most of a temperature that the model does not explain
//!   into its two temperatures, and little into the scales. The duty thus
//!   corrects an error by one percent in a minute.
//! - At a duty near 30 percent, one percent of duty moves this board by
//!   1 C to 2 C, so a duty that is too low costs more degrees at a hot
//!   target.
//!
//! A board does not boot cold at its load. It boots warm, it draws a
//! standby power, and then its power ramps and grows with its temperature.
//!
//! One run with a law on the fan proves little, on the board and in the
//! simulator. Two boots of the board of 38 W with one law peaked at the
//! target and 6.5 C above it. The simulated board moves by 3 C when its
//! sensor starts one degree higher. Judge a law over several boots from
//! different temperatures.
//!
//! # What the simulator holds
//!
//! The tests of this module run the law on simulated machines, and the
//! module doc of `test_util.rs` describes the simulator.
//!
//! - One of the machines is fitted to recorded runs of the board of 38 W.
//!   The fit is not unique: other heat capacities give nearly the same
//!   error, but each fit has the same fan curve.
//! - The fitted board of 38 W starts as its board starts.
//! - At a fixed duty of 20 percent the board of 38 W passes its dangerous
//!   temperature, on the bench and in the fit.
//! - Three machines are invented, and no board stands behind their
//!   numbers.
//!
//! # What no run answered
//!
//! - No board ran a step of the power, or a PSU whose power reading
//!   stops, and no board has a way to stop its reading. Only the
//!   simulator ran a change of the load that the PSU does not show.
//! - On the simulated board of 38 W, a load that drops to 5 percent for
//!   2 minutes or for 20 minutes and returns, all with no power reading,
//!   goes 0.3 C above the target. A reading that returns with the load
//!   goes 0.4 C and 1.0 C above.
//! - On the same board, a load that returns after a last reading of
//!   zero watts goes 0.3 C above the target, and the fan leaves its
//!   floor 20 seconds after the load returns.
//! - On the same board, a load that grows by 30 percent with no power
//!   reading goes 3.3 C above the target. With the reading, a step of
//!   20 percent goes 1.6 C above.
//! - On the same board, a reading that stops when the load came from
//!   30 percent to the whole of itself in 5 seconds leaves the fan at
//!   its floor for up to 4 seconds, and the board goes 0.4 C above the
//!   target.
//! - No board gave a false power reading. On the simulated board of
//!   38 W, a reading far above the load that stands for
//!   [`POWER_NEIGHBOURS`] samples cools the board by 1.0 C and takes it
//!   0.4 C above the target. One that stands for one more sample takes
//!   it 47 C above the target, and the duty of a later run with no
//!   power reading then swings between its floor and 86 percent.
//! - The exponent of the fan curve is from runs that held each duty for
//!   four minutes. The later fit of the board of 38 W gives 1.8 where the
//!   law holds 1.13.
//! - The conductance that the law exports was half of the real value on
//!   the simulated board of 38 W.
//! - A simulated board of 38 W with two times the heat capacity goes
//!   8.4 C above the target.
//! - Nobody measured the margin that the step to 80 C needs below a
//!   dangerous limit.
//!
//! # How to check a change of the law
//!
//! A simulator can pass a law that fails on a board.
//!
//! 1. Run the tests of `ubos-cooling`.
//! 2. Replay the recorded inputs of the board through the new law.
//! 3. Compare its duty with the duty that held the target.
//! 4. Run the new law on a board, through several boots from different
//!    temperatures.
//!
//! A record with a different law on its fan does not show the warm-up of
//! the new law. Only a run on the board does.
//!
//! # The theory
//!
//! - One state that integrates the error of the model for each sensor
//!   brings a loop to its target with no offset, and an estimator cannot
//!   tell more of them apart: Pannocchia and Bemporad, "Combined design of
//!   disturbance model and observer for offset-free model predictive
//!   control", 2007.
//! - A learned parameter can be that state: Krupa, Zanon and Bemporad,
//!   "Learning disturbance models for offset-free reference tracking",
//!   2023.
//! - A thermal network can hold its parameters in the state of a Kalman
//!   filter, with a noise far below that of a disturbance: Radecki and
//!   Hencey, "Online model estimation for predictive thermal control of
//!   buildings", 2015.
//! - With a known delay of the sensor, the best gain of a linear filter
//!   does not depend on the delay: Cao, Cowan and Freudenberg, "Optimal
//!   estimation with sensor delay", 2022.
//!
//! No source learns a thermal resistance that follows the fan speed with a
//! closed loop on the fan, and none covers the first temperature of a
//! heatsink that no sensor reads.

use core::ops::{Index, IndexMut};

use ubos_config::CoolingConfig;
use ubos_core::units::{FanPwm, Power, Temperature, ThermalConductance};

#[cfg(test)]
#[path = "tests/balance.rs"]
mod tests;

/// The lowest duty that changes the speed of a fan, in percent. A PWM fan
/// holds its lowest speed below the lowest duty that its maker states,
/// and 20 is the usual one.
const LOWEST_DUTY: f64 = 20.0;

/// The duty of a fan at full speed, in percent.
const FULL_DUTY: f64 = 100.0;

/// The power of the duty that the cooling follows, from runs of two
/// machines that held each duty for four minutes. A fit of one of them to
/// longer runs gives 1.8, and the inner rise takes the difference, see
/// "What the filter cannot learn" in the module doc.
const AIRFLOW_EXPONENT: f64 = 1.13;

/// The cooling that a running fan buys at `percent` of duty.
fn curve(percent: f64) -> f64 {
    libm::pow(percent.max(LOWEST_DUTY), AIRFLOW_EXPONENT)
}

/// The part of the cooling at full duty that `duty` buys. A fan at a
/// duty of zero stands still and moves no air.
fn airflow(duty: FanPwm) -> f64 {
    if duty.percent() == 0 {
        return 0.0;
    }
    curve(f64::from(duty.percent())) / curve(FULL_DUTY)
}

/// The duty in percent that buys `airflow`, as [`airflow`] counts it. An
/// airflow below the one of [`LOWEST_DUTY`] gives a duty below it, which
/// the floor of the config then bounds.
fn duty_for(airflow: f64) -> f64 {
    libm::pow(airflow * curve(FULL_DUTY), 1.0 / AIRFLOW_EXPONENT)
}

// The times and the noise of the model are counted in samples, which
// are those of thermal.
const _: () = assert!(
    ubos_thermal::SAMPLE_INTERVAL.as_millis() == 1000,
    "The heat balance counts its times in samples of one second. Scale its times and its noise to the new sample interval of thermal."
);

/// The samples in which the board follows its heatsink and its power.
/// The same runs as for [`AIRFLOW_EXPONENT`] give one value for both
/// machines, and the heat capacity of a machine grows with its power.
const BOARD_SAMPLES: f64 = 10.0;

/// The samples in which the heatsink follows the air at full duty, from
/// the same runs.
const SINK_SAMPLES: f64 = 20.0;

/// The samples before the sensor shows a change of the board, from the
/// same runs.
pub(crate) const SENSOR_DELAY: usize = 8;

/// The samples to each side of one sample among whose power readings the
/// filter takes the median. A supply gives one reading for two samples,
/// and for three when its next round is late, so a false reading stands
/// that long.
pub(crate) const POWER_NEIGHBOURS: usize = 3;

// The filter reads the later neighbours of a sample from the inputs that
// it holds for the delay of the sensor.
const _: () = assert!(POWER_NEIGHBOURS <= SENSOR_DELAY);

/// The deviation of the sensor from the model on one sample, in degrees.
/// The filter uses it only in ratio to [`MODEL_ERROR_C`] and to the
/// first deviations of the temperatures.
const SENSOR_NOISE_C: f64 = 0.3;

/// The deviation that the model adds to each temperature in one sample,
/// in degrees. It is above [`SENSOR_NOISE_C`], so a fast change that the
/// model lacks moves the temperatures of the filter and not its scales.
const MODEL_ERROR_C: f64 = 0.5;

/// The part of itself by which the inner rise can drift in one sample
/// with a power reading. It is then the one state that takes what the
/// model cannot explain, and one in a hundred lets it follow the power
/// and the air in a minute.
const INNER_DRIFT: f64 = 1e-2;

/// The part of [`Filter::peak`] by which the load can change in one
/// sample with no power reading. The board shows a change of the load in
/// [`BOARD_SAMPLES`] samples, so the estimate follows the load in that
/// time.
const LOAD_DRIFT: f64 = 1.0 / BOARD_SAMPLES;

/// The part of itself by which the ratio can drift in one sample. The
/// ratio belongs to the heatsink and the fan, which change in days, and
/// a drift near that of the inner rise lets it follow the same error.
const RATIO_DRIFT: f64 = 1e-4;

/// The first deviation of the logarithm of the ratio. The air rise at
/// full duty is within a factor of two of the inner rise on a machine
/// whose fan fits its power.
const RATIO_SPAN: f64 = core::f64::consts::LN_2;

/// The first variance of the inner rise for each watt. The filter starts
/// with no value of it, so this is only large beside the square of any.
const UNKNOWN: f64 = 1e6;

/// How many deviations reach from the first guess of the heatsink, which
/// is the temperature of the board, down to the air.
const SINK_DEVIATIONS: f64 = 2.0;

const STATES: usize = 5;

/// One state of the filter.
#[derive(Clone, Copy)]
enum State {
    /// The temperature of the board, in degrees Celsius.
    Board,
    /// The temperature of the heatsink, in degrees Celsius.
    Sink,
    /// The degrees from the heatsink to the board for each watt.
    Inner,
    /// The logarithm of the rise from the air to the heatsink at full duty
    /// over the inner rise, so the ratio stays above zero.
    Ratio,
    /// The power of the rail, in watts.
    Load,
}

impl State {
    const ALL: [Self; STATES] = [
        Self::Board,
        Self::Sink,
        Self::Inner,
        Self::Ratio,
        Self::Load,
    ];

    /// The two states that one step of the model moves.
    const TEMPERATURES: [Self; 2] = [Self::Board, Self::Sink];
}

/// One value for each [`State`].
#[derive(Clone, Copy)]
struct Vector([f64; STATES]);

impl Vector {
    const ZERO: Self = Self([0.0; STATES]);
}

impl Index<State> for Vector {
    type Output = f64;

    fn index(&self, state: State) -> &f64 {
        &self.0[state as usize]
    }
}

impl IndexMut<State> for Vector {
    fn index_mut(&mut self, state: State) -> &mut f64 {
        &mut self.0[state as usize]
    }
}

/// One [`Vector`] for each [`State`].
#[derive(Clone, Copy)]
struct Matrix([Vector; STATES]);

impl Matrix {
    const ZERO: Self = Self([Vector::ZERO; STATES]);
}

impl Index<State> for Matrix {
    type Output = Vector;

    fn index(&self, state: State) -> &Vector {
        &self.0[state as usize]
    }
}

impl IndexMut<State> for Matrix {
    fn index_mut(&mut self, state: State) -> &mut Vector {
        &mut self.0[state as usize]
    }
}

/// What drove the machine in one sample.
#[derive(Clone, Copy)]
struct Input {
    /// The power that the supply measured in this sample, in watts.
    power: Option<f64>,
    airflow: f64,
    ambient: f64,
}

/// The inputs that the sensor does not show yet, which the filter holds
/// for [`SENSOR_DELAY`] samples, and the power readings around the oldest
/// of them.
#[derive(Clone, Copy)]
struct Delay {
    /// The inputs that the sensor does not show yet, the oldest first.
    past: [Input; SENSOR_DELAY],
    /// How many of `past` are inputs of the machine.
    held: usize,
    /// The power readings of the samples before the oldest of `past`,
    /// the oldest first.
    before: [Option<f64>; POWER_NEIGHBOURS],
}

impl Delay {
    const fn new() -> Self {
        Self {
            past: [Input {
                power: None,
                airflow: 0.0,
                ambient: 0.0,
            }; SENSOR_DELAY],
            held: 0,
            before: [None; POWER_NEIGHBOURS],
        }
    }

    /// Hold `input`, and give the input that the sensor shows in this
    /// sample with its power as [`Self::median_power`] counts it. It
    /// gives `None` until it holds [`SENSOR_DELAY`] inputs.
    fn push(&mut self, input: Input) -> Option<(Input, Option<f64>)> {
        if self.held < SENSOR_DELAY {
            self.past[self.held] = input;
            self.held += 1;
            return None;
        }
        let shown = self.past[0];
        self.past.rotate_left(1);
        self.past[SENSOR_DELAY - 1] = input;
        let power = self.median_power(shown.power);
        self.before.rotate_left(1);
        self.before[POWER_NEIGHBOURS - 1] = shown.power;
        Some((shown, power))
    }

    /// The power of a sample as the filter takes it: the median of its
    /// `reading` and of the readings of [`POWER_NEIGHBOURS`] samples to
    /// each side, where `past` starts with the sample after it. One
    /// false reading would move the inner rise by the heat that it
    /// predicts and the board does not show, and the median of a step is
    /// the step.
    fn median_power(&self, reading: Option<f64>) -> Option<f64> {
        let mut window = [0.0; 2 * POWER_NEIGHBOURS + 1];
        let mut count = 0;
        for reading in self.before.into_iter().flatten() {
            window[count] = reading;
            count += 1;
        }
        // The last readings before the reading stops have no later ones
        // to outvote a false one, so the filter takes none of them.
        for later in &self.past[..POWER_NEIGHBOURS] {
            window[count] = later.power?;
            count += 1;
        }
        window[count] = reading?;
        let window = &mut window[..=count];
        window.sort_unstable_by(f64::total_cmp);
        // A sample after one with no reading can have an even count. The
        // lower of the middle two then errs to an inner rise that is too
        // large, and so to more duty.
        Some(window[count / 2])
    }

    /// Drop the inputs, which a gap in the samples makes false.
    fn clear(&mut self) {
        self.held = 0;
        self.before = [None; POWER_NEIGHBOURS];
    }
}

/// The extended Kalman filter of the model of the module doc.
///
/// It runs [`SENSOR_DELAY`] samples in the past, where the reading of
/// the sensor is true, with the inputs of that time. The duty needs the
/// two scales, which do not move in that time, and with no power reading
/// the load, which is then that many samples old.
#[derive(Clone, Copy)]
struct Filter {
    state: Vector,
    covariance: Matrix,
    delay: Delay,
    /// Whether the temperatures of `state` are those of the machine. They
    /// are not before the first reading and after a gap.
    seated: bool,
    /// The largest power that the filter took of the supply, in watts.
    /// It is the scale of a load that no supply measures.
    peak: f64,
}

impl Filter {
    fn new() -> Self {
        let mut covariance = Matrix::ZERO;
        covariance[State::Inner][State::Inner] = UNKNOWN;
        covariance[State::Ratio][State::Ratio] = RATIO_SPAN * RATIO_SPAN;
        Self {
            state: Vector::ZERO,
            covariance,
            delay: Delay::new(),
            seated: false,
            peak: 0.0,
        }
    }

    /// Drop the temperatures and the inputs, and keep the scales.
    fn unseat(&mut self) {
        self.delay.clear();
        self.seated = false;
    }

    /// Take the temperatures from one reading of the sensor. The board
    /// is at the reading. A heatsink comes to its board in some samples
    /// with no power, so it starts there, and it is not below the air.
    fn seat(&mut self, temp: f64, ambient: f64) {
        let gap = (temp - ambient).max(0.0) / SINK_DEVIATIONS;
        let noise = SENSOR_NOISE_C * SENSOR_NOISE_C;
        self.state[State::Board] = temp;
        self.state[State::Sink] = temp;
        for state in State::ALL {
            for temperature in State::TEMPERATURES {
                self.covariance[state][temperature] = 0.0;
                self.covariance[temperature][state] = 0.0;
            }
        }
        self.covariance[State::Board][State::Board] = noise;
        self.covariance[State::Sink][State::Sink] = gap * gap + noise;
        self.seated = true;
    }

    /// Take one sample: the reading of the sensor and the input of the
    /// machine in the same sample.
    fn update(&mut self, temp: f64, input: Input) {
        let Some((shown, power)) = self.delay.push(input) else {
            return;
        };
        if !self.seated {
            self.seat(temp, shown.ambient);
            return;
        }
        self.take_power(power);
        self.predict(shown, power);
        self.correct(State::Board, temp, SENSOR_NOISE_C * SENSOR_NOISE_C);
        self.bound(State::Inner);
        self.bound(State::Load);
    }

    /// Take the `power` of one sample as the load. The load first drifts
    /// by [`LOAD_DRIFT`] of the peak, so a reading with no noise is the
    /// whole of it, and a sample with no reading leaves it to the board.
    fn take_power(&mut self, power: Option<f64>) {
        if let Some(power) = power {
            self.peak = self.peak.max(power);
        }
        let drift = LOAD_DRIFT * self.peak;
        self.covariance[State::Load][State::Load] += drift * drift;
        if let Some(power) = power {
            self.correct(State::Load, power, 0.0);
        }
    }

    /// Move the state and its covariance by one sample of the model,
    /// where `power` is what [`Self::take_power`] took of the sample.
    ///
    /// The step is the backward Euler one, which is stable for each value
    /// of the scales: the two temperatures after the step solve two
    /// lines, and each column of the Jacobian solves the same two.
    fn predict(&mut self, input: Input, power: Option<f64>) {
        let board = self.state[State::Board];
        let sink = self.state[State::Sink];
        let inner = self.state[State::Inner];
        let load = self.state[State::Load];
        let link = libm::exp(self.state[State::Ratio]) / SINK_SAMPLES;
        let air = input.airflow / SINK_SAMPLES;
        let follow = 1.0 / BOARD_SAMPLES;
        let determinant = (1.0 + follow) * (1.0 + link + air) - follow * link;
        let solve = |first: f64, second: f64| {
            let mut solved = Vector::ZERO;
            solved[State::Board] = (first * (1.0 + link + air) + follow * second) / determinant;
            solved[State::Sink] = ((1.0 + follow) * second + link * first) / determinant;
            solved
        };
        let next = solve(board + follow * inner * load, sink + air * input.ambient);
        let mut columns = Matrix::ZERO;
        columns[State::Board] = solve(1.0, 0.0);
        columns[State::Sink] = solve(0.0, 1.0);
        columns[State::Inner] = solve(follow * load, 0.0);
        columns[State::Ratio] = solve(0.0, link * (next[State::Board] - next[State::Sink]));
        columns[State::Load] = solve(follow * inner, 0.0);
        self.state[State::Board] = next[State::Board];
        self.state[State::Sink] = next[State::Sink];

        // The scales and the load stand still, so their rows of the
        // Jacobian are those of the identity.
        let mut moved = self.covariance;
        for temperature in State::TEMPERATURES {
            for column in State::ALL {
                moved[temperature][column] = State::ALL
                    .into_iter()
                    .map(|state| columns[state][temperature] * self.covariance[state][column])
                    .sum();
            }
        }
        let mut covariance = moved;
        for row in State::ALL {
            for temperature in State::TEMPERATURES {
                covariance[row][temperature] = State::ALL
                    .into_iter()
                    .map(|state| moved[row][state] * columns[state][temperature])
                    .sum();
            }
        }
        covariance[State::Board][State::Board] += MODEL_ERROR_C * MODEL_ERROR_C;
        covariance[State::Sink][State::Sink] += MODEL_ERROR_C * MODEL_ERROR_C;
        // With no power that the filter took, the load is the state that
        // takes what the model cannot explain, so the inner rise stands.
        if power.is_some() {
            let drift = INNER_DRIFT * inner;
            covariance[State::Inner][State::Inner] += drift * drift;
        }
        // A steady fan shows the filter nothing of the ratio, so its
        // drift stops at the first variance.
        covariance[State::Ratio][State::Ratio] = (covariance[State::Ratio][State::Ratio]
            + RATIO_DRIFT * RATIO_DRIFT)
            .min(RATIO_SPAN * RATIO_SPAN);
        self.covariance = covariance;
    }

    /// Correct the state by a reading of `value` for the state `read`,
    /// whose variance is `noise`. A state with no variance and a reading
    /// with no noise leave nothing to correct.
    fn correct(&mut self, read: State, value: f64, noise: f64) {
        let spread = self.covariance[read][read] + noise;
        if spread <= 0.0 {
            return;
        }
        let residual = value - self.state[read];
        let seen = self.covariance[read];
        for row in State::ALL {
            let gain = seen[row] / spread;
            self.state[row] += gain * residual;
            for column in State::ALL {
                self.covariance[row][column] -= gain * seen[column];
            }
        }
    }

    /// Move a negative `bounded` state to zero, and each other state by
    /// what the covariance ties to that move. Power cools no board and no
    /// rail gives heat back, and a cut of one state alone leaves the
    /// other states to explain it.
    fn bound(&mut self, bounded: State) {
        let below = self.state[bounded];
        let spread = self.covariance[bounded][bounded];
        if below >= 0.0 || spread <= 0.0 {
            return;
        }
        for row in State::ALL {
            self.state[row] -= self.covariance[row][bounded] / spread * below;
        }
        self.state[bounded] = 0.0;
    }

    /// The power of a sample with no reading, in watts. It is the load
    /// of the filter, because the median judged each reading that the
    /// filter took.
    fn unread_power(&self) -> f64 {
        self.state[State::Load]
    }

    /// The rise from the air to the heatsink at full duty for each watt.
    fn air_rise(&self) -> f64 {
        libm::exp(self.state[State::Ratio]) * self.state[State::Inner]
    }

    /// The airflow that holds the board at `rise` degrees above ambient
    /// at `power`, or `None` when no airflow can.
    fn airflow_for(&self, power: f64, rise: f64) -> Option<f64> {
        let room = rise - self.state[State::Inner] * power;
        (room > 0.0).then(|| (self.air_rise() * power / room).max(0.0))
    }
}

/// The power of the rail in one sample, as the loop knows it.
#[derive(Clone, Copy)]
pub(crate) enum Load {
    /// The supply measured it in this sample.
    Measured(Power),
    /// The supply measured a power before and gave none in this sample.
    Lost,
    /// The supply gave no power above zero yet.
    Unread,
}

/// The heat balance with a setpoint and the floor of the duty.
pub(crate) struct HeatBalance {
    target: Temperature,
    min_fan_pwm: FanPwm,
    filter: Filter,
}

impl HeatBalance {
    pub(crate) fn from_config(config: &CoolingConfig) -> Self {
        Self {
            target: config.target.temp,
            min_fan_pwm: FanPwm::from_percent(config.min_fan_pwm),
            filter: Filter::new(),
        }
    }

    /// Take the setpoint and the floor of `config`. The filter stays for
    /// a new source of the temperature too: the scales of the old source
    /// start the fan nearer its duty than a filter with none.
    pub(crate) fn reconfigure(&mut self, config: &CoolingConfig) {
        self.target = config.target.temp;
        self.min_fan_pwm = FanPwm::from_percent(config.min_fan_pwm);
    }

    /// Mark a gap in the samples, so the filter takes its temperatures
    /// again and keeps what it learned of the machine. A caller that
    /// skipped samples uses it.
    pub(crate) fn forget_input(&mut self) {
        self.filter.unseat();
    }

    /// The conductance from the heatsink to the air at `duty`, or `None`
    /// before the filter has an inner rise.
    pub(crate) fn conductance(&self, duty: FanPwm) -> Option<ThermalConductance> {
        let resistance = self.filter.air_rise();
        (resistance > 0.0)
            .then(|| ThermalConductance::from_watts_per_celsius_f64(airflow(duty) / resistance))
    }

    /// The next duty from the latest sample, where `duty` is the duty
    /// that the fan ran at since the sample before. `None` is a sample
    /// that gives the balance no power to count a duty by, and the
    /// caller then runs the fan at full.
    pub(crate) fn update(
        &mut self,
        temp: Temperature,
        load: Load,
        ambient: Temperature,
        duty: FanPwm,
    ) -> Option<FanPwm> {
        let measured = match load {
            // The load of a board with no power reading is not known,
            // and full is the one duty that is safe at each load.
            Load::Unread => return None,
            Load::Lost => None,
            Load::Measured(power) => Some(power.as_watts()),
        };
        let ambient = ambient.celsius_f64();
        self.filter.update(
            temp.celsius_f64(),
            Input {
                power: measured,
                airflow: airflow(duty),
                ambient,
            },
        );

        if self.filter.state[State::Inner] <= 0.0 {
            // With no inner rise the filter cannot estimate a load, so a
            // lost reading then has the case of a board with none.
            measured?;
            // A board that is no warmer than the air shows the filter no
            // rise at any duty, so the fan takes the floor and the board
            // warms until it shows one.
            if temp.celsius_f64() <= ambient {
                return Some(self.min_fan_pwm);
            }
            // A filter with no inner rise has no duty to give, so the fan
            // keeps the duty it has: the full one of the wait, or the one
            // of the law before.
            return Some(duty.max(self.min_fan_pwm));
        }
        let floor = f64::from(self.min_fan_pwm.percent());
        let rise = self.target.celsius_f64() - ambient;
        let power = measured.unwrap_or_else(|| self.filter.unread_power());
        let needed = self.filter.airflow_for(power, rise);
        let percent = needed.map_or(FULL_DUTY, duty_for).clamp(floor, FULL_DUTY);
        // Clamped to the floor and 100 above, so the cast is safe.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(FanPwm::from_percent(libm::round(percent) as u8))
    }
}
