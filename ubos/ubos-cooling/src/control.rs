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

//! The fan decision: the states that keep the PID from the fan, and the
//! step each wake of the loop takes.

use embassy_time::Duration;
use ubos_config::{Config, CoolingConfig, FanMode, PidTarget};
use ubos_core::units::{FanPwm, Temperature};
use ubos_thermal::PidTemperature;

use crate::PidTuning;
use crate::context::{Change, Context};

#[cfg(test)]
#[path = "tests/decide.rs"]
mod tests;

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
/// of another target changes no state, see [`Context::follows`].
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

/// The fan decision, apart from the hardware: the context and the state
/// that runs on it, with one method for each wake of the loop. Nothing
/// here awaits, so every transition is a plain call a test can drive.
pub(crate) struct Cooling {
    context: Context,
    state: State,
}

impl Cooling {
    /// Start in the state a mode is in before a reading of it arrives.
    pub(crate) fn new(config: &Config, tuning: PidTuning) -> Self {
        let context = Context::new(config, tuning);
        let state = State::before_a_reading(context.config().mode);
        Self { context, state }
    }

    pub(crate) fn config(&self) -> &CoolingConfig {
        self.context.config()
    }

    pub(crate) fn pwm(&self) -> FanPwm {
        self.context.pwm()
    }

    /// What the PID follows, for the metrics. `None` in every state but
    /// `Pid`.
    pub(crate) fn pid_input(&self) -> Option<PidInput> {
        let State::Pid(measured) = self.state else {
            return None;
        };
        Some(PidInput {
            target: self.context.config().target,
            measured,
        })
    }

    /// Take a published config. No reading of a new target or mode has
    /// arrived, so the PID follows nothing after either. `Dangerous`
    /// stands until a reading ends it.
    pub(crate) fn reconfigure(&mut self, updated: &Config) {
        let replaced = matches!(
            self.context.take_config(&updated.cooling),
            Change::Mode | Change::Target
        );
        if replaced && self.state != State::Dangerous {
            self.state = State::before_a_reading(self.context.config().mode);
        }
    }

    /// The temperature the PID follows arrived from thermal. `None`
    /// means no reading of the target's kind is inside the window of the
    /// thermal filter, and the fan keeps its duty. A fixed duty ignores
    /// the reading.
    pub(crate) fn on_reading(&mut self, reading: PidTemperature) -> FanPwm {
        if !self.context.follows(reading) {
            return self.context.pwm();
        }
        match (self.context.config().mode, reading.temp) {
            // Fixed never advances the PID; the mode transition back to
            // auto rebuilds the controller, so no state is carried across.
            (FanMode::Fixed, _) => {
                self.state = State::Fixed;
                self.context.take_fixed_duty();
            }
            (FanMode::Auto, None) => self.state = State::NoMeasurement,
            (FanMode::Auto, Some(temp)) => {
                if !matches!(self.state, State::Pid(_)) {
                    self.context.restart_input();
                }
                self.state = State::Pid(temp);
                self.context.follow(temp);
            }
        }
        self.context.pwm()
    }

    /// The dangerous temperature flag is set, so the fan runs at full. The
    /// loop takes this step in place of the two others while the flag is
    /// set, so the fan answers the flag within one [`CONTROL_INTERVAL`].
    pub(crate) fn on_danger(&mut self) -> FanPwm {
        self.state = State::Dangerous;
        self.context.full();
        self.context.pwm()
    }

    /// The control tick, independent of the thermal task. It is fixed
    /// mode's only cadence, so a new fixed duty reaches the fan within
    /// one [`CONTROL_INTERVAL`]. A duty above the floor stands until
    /// the next reading.
    pub(crate) fn on_tick(&mut self) -> FanPwm {
        match self.state {
            // Full stands until a reading ends the state.
            State::Dangerous => {}
            State::Fixed => self.context.take_fixed_duty(),
            // A fan that keeps its duty for want of a measurement still
            // takes a raised floor.
            State::Pid(_) | State::NoMeasurement => self.context.raise_to_floor(),
        }
        self.context.pwm()
    }
}
