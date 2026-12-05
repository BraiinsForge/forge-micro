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

//! The fan decision: the duty of each step, the states that keep the PID
//! from the fan, and the config the loop runs on.

use embassy_time::Duration;
use ubos_config::{Config, CoolingConfig, FanMode, PidTarget};
use ubos_core::units::{FanPwm, Temperature};
use ubos_logging::info;
use ubos_thermal::PidTemperature;

use crate::PidTuning;
use crate::pid::TempControl;

#[cfg(test)]
#[path = "tests/decide.rs"]
mod tests;

/// The configured percent flows straight through, so a fixed 0 stops
/// the fan: [`ubos_config::PidConfig::min_fan_pwm`] bounds PID output
/// only.
fn fixed_pwm(config: &CoolingConfig) -> FanPwm {
    FanPwm::from_percent(config.fixed_fan_pwm)
}

/// Log the whole resulting state, not the field that moved: it is what
/// an operator reading the log wants, and it needs no branching.
pub(crate) fn log_cooling(prefix: &str, config: &CoolingConfig) {
    info!(
        "{} (mode={}, target={} {} {}°C, floor={}%, fixed={}%)",
        prefix,
        config.mode.as_str(),
        config.target.source.as_str(),
        config.target.statistic.as_str(),
        config.target.temp.celsius_f64(),
        config.pid.min_fan_pwm,
        config.fixed_fan_pwm
    );
}

/// Cadence at which the loop wakes independently of the thermal task:
/// it reads the tach, republishes telemetry and takes the dangerous
/// temperature flag and a new fixed duty.
pub(crate) const CONTROL_INTERVAL: Duration = Duration::from_secs(1);

/// What drives the fan. `Dangerous` overrides the PID and the fixed
/// duty alike, so a low fixed duty costs hashrate, not the board.
///
/// ```text
/// NoMeasurement -(PID temperature)-> Pid
/// Pid -(no PID temperature)-> NoMeasurement
/// Pid -(a new kind or statistic)-> NoMeasurement
/// Pid or NoMeasurement -(fixed mode)-> Fixed
/// Fixed -(auto mode)-> NoMeasurement
/// any -(dangerous flag)-> Dangerous
/// Dangerous -(flag clear, then a reading)-> Pid, NoMeasurement or Fixed
/// ```
///
/// A reading here is one of the target that the loop follows. A reading
/// of another target changes no state, see [`Cooling::on_reading`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// The PID drives the fan, and this is the temperature of its last
    /// step.
    Pid(Temperature),
    /// Fixed mode: the configured duty drives the fan, whatever thermal
    /// measures.
    Fixed,
    /// Auto mode with no temperature of the PID target, so the PID
    /// commands nothing and the fan keeps its duty above the floor. A
    /// boot and an idle board are in this state, and so is the step
    /// after [`Cooling::reconfigure`] replaced the target.
    NoMeasurement,
    /// The dangerous temperature flag is set, so the fan runs at full
    /// until the flag clears and a reading follows. Mining cuts the rail
    /// on the flag, which stops the readings that the PID would follow.
    Dangerous,
}

impl State {
    /// The state a mode is in before a reading of it arrives.
    fn before_a_reading(mode: FanMode) -> Self {
        match mode {
            FanMode::Auto => Self::NoMeasurement,
            FanMode::Fixed => Self::Fixed,
        }
    }
}

/// What the PID follows on a reading: its target and the value that
/// thermal measured for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PidInput {
    pub(crate) target: PidTarget,
    pub(crate) measured: Temperature,
}

/// The fan decision, apart from the hardware. Nothing
/// here awaits, so every transition is a plain call a test can drive.
pub(crate) struct Cooling {
    pub(crate) config: CoolingConfig,
    control: TempControl,
    state: State,
    /// Survives between steps: a control tick in auto raises it to the
    /// floor and otherwise leaves it.
    pub(crate) pwm: FanPwm,
}

impl Cooling {
    /// Start at the configured floor, or at the fixed duty. Either
    /// percent flows straight through, so a configured 0 holds the fan
    /// stopped until the first reading.
    pub(crate) fn new(config: &Config, tuning: PidTuning) -> Self {
        let cooling = config.cooling.clone();
        let pwm = match cooling.mode {
            FanMode::Auto => FanPwm::from_percent(cooling.pid.min_fan_pwm),
            FanMode::Fixed => fixed_pwm(&cooling),
        };
        Self {
            control: TempControl::from_config(&cooling, tuning),
            state: State::before_a_reading(cooling.mode),
            config: cooling,
            pwm,
        }
    }

    /// What the PID follows, for the metrics. `None` in every state but
    /// `Pid`.
    pub(crate) fn pid_input(&self) -> Option<PidInput> {
        let State::Pid(measured) = self.state else {
            return None;
        };
        Some(PidInput {
            target: self.config.target,
            measured,
        })
    }

    /// Take a published config. An unchanged cooling section returns
    /// before logging, so an unrelated config update is silent here.
    pub(crate) fn reconfigure(&mut self, updated: &Config) {
        let new = &updated.cooling;
        let old = &self.config;
        if new == old {
            return;
        }
        let mode_changed = new.mode != old.mode;
        // The accumulated integral describes a loop that a new mode or
        // floor ends, so either rebuilds the controller. Anything else
        // only moves the setpoint.
        if mode_changed || new.pid.min_fan_pwm != old.pid.min_fan_pwm {
            self.control.reconfigure(new);
        } else {
            self.control.set_target(new.target.temp);
        }
        log_cooling("cooling: updated", new);
        // No reading of the new target or mode has arrived, so the PID
        // follows nothing. `Dangerous` stands until a reading ends it.
        let replaced = mode_changed
            || (new.target.source, new.target.statistic)
                != (old.target.source, old.target.statistic);
        if replaced && self.state != State::Dangerous {
            self.state = State::before_a_reading(new.mode);
        }
        self.config = new.clone();
    }

    /// The temperature the PID follows arrived from thermal. `None`
    /// means no reading of the target's kind is inside the window of the
    /// thermal filter, and the fan keeps its duty. A fixed duty ignores the
    /// reading.
    ///
    /// The reading names the kind and the statistic thermal selected it by.
    /// Thermal and this loop take a config change on their own schedules, so a
    /// reading can answer a target this loop has already left. The duty then
    /// stands until the next reading, because a value of another kind would
    /// reach the PID as its input.
    ///
    /// A run of readings without a measurement skips the PID update. The
    /// input smoother and the derivative restart on the return to
    /// `Pid` from `NoMeasurement` or `Dangerous`, because a stale
    /// value in either would drive the fan on every tick until its smoother
    /// caught up.
    pub(crate) fn on_reading(&mut self, reading: PidTemperature) -> FanPwm {
        let PidTarget {
            source, statistic, ..
        } = self.config.target;
        if (reading.source, reading.statistic) != (source, statistic) {
            return self.pwm;
        }
        self.pwm = match (self.config.mode, reading.temp) {
            // Fixed ignores the reading and never advances the PID; the
            // mode transition back to auto rebuilds the controller, so no
            // state is carried across.
            (FanMode::Fixed, _) => {
                self.state = State::Fixed;
                fixed_pwm(&self.config)
            }
            (FanMode::Auto, None) => {
                self.state = State::NoMeasurement;
                self.pwm
            }
            (FanMode::Auto, Some(temp)) => {
                if !matches!(self.state, State::Pid(_)) {
                    self.control.forget_input();
                }
                self.state = State::Pid(temp);
                self.control.update(temp)
            }
        };
        self.pwm
    }

    /// The dangerous temperature flag is set, so the fan runs at full. The
    /// loop takes this step in place of the two others while the flag is
    /// set, so the fan answers the flag within one [`CONTROL_INTERVAL`].
    pub(crate) fn on_danger(&mut self) -> FanPwm {
        self.state = State::Dangerous;
        self.pwm = FanPwm::FULL;
        self.pwm
    }

    /// The control tick, independent of the thermal task. It is fixed
    /// mode's only cadence, so a new fixed duty reaches the fan within
    /// one [`CONTROL_INTERVAL`]. In auto it raises the fan to the floor
    /// instead, which is what the transition out of fixed needs: the PID
    /// commands nothing until the next reading, so a low fixed duty
    /// would otherwise hold for a whole sample interval after the
    /// operator left fixed mode. A duty above the floor stands until
    /// that reading.
    pub(crate) fn on_tick(&mut self) -> FanPwm {
        self.pwm = match self.state {
            // Full stands until a reading ends the state.
            State::Dangerous => self.pwm,
            State::Fixed => fixed_pwm(&self.config),
            // A fan that keeps its duty for want of a measurement still
            // takes a raised floor.
            State::Pid(_) | State::NoMeasurement => self
                .pwm
                .max(FanPwm::from_percent(self.config.pid.min_fan_pwm)),
        };
        self.pwm
    }
}
