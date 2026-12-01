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

//! The fan decision: the duty of each step, the holds that keep the PID
//! from the fan, and the config the loop runs on.

use embassy_time::Duration;
use ubos_config::{Config, CoolingConfig, FanMode};
use ubos_config::{PidTarget, Source, Statistic};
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

/// Fold a published cooling config into the controller. A mode or floor
/// change rebuilds it, since the accumulated integral describes a loop
/// that no longer exists; anything else only moves the setpoint, which
/// is idempotent. An unchanged cooling section returns before logging,
/// so an unrelated config update is silent here.
fn refresh_control(control: &mut TempControl, old: &CoolingConfig, new: &CoolingConfig) {
    if new == old {
        return;
    }
    let rebuild = new.mode != old.mode || new.pid.min_fan_pwm != old.pid.min_fan_pwm;
    if rebuild {
        control.reconfigure(new);
    } else {
        control.set_target(new.target.temp);
    }
    log_cooling("cooling: updated", new);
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

/// Why the PID does not drive the fan. A hold at full overrides the PID
/// and the fixed duty alike, so a low fixed duty costs hashrate, not the
/// board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    None,
    /// The last reading carried no measurement, so the fan keeps the duty
    /// it has. Mining stops on the missing temperature, so the heat that
    /// the duty answers decreases. An idle board is in this state, because
    /// the window of its thermal filter holds no reading.
    NoMeasurement,
    /// The dangerous temperature flag is set, so the fan runs at full
    /// until the flag clears and a reading follows. Mining cuts the rail
    /// on the flag, which stops the readings that the PID would follow.
    Dangerous,
}

/// What the PID follows on a reading: a statistic of one kind of
/// reading, its value, and the setpoint it is held at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PidInput {
    pub(crate) source: Source,
    pub(crate) statistic: Statistic,
    pub(crate) temp: Temperature,
    pub(crate) target: Temperature,
}

/// The fan decision, apart from the hardware. Nothing
/// here awaits, so every transition is a plain call a test can drive.
pub(crate) struct Cooling {
    pub(crate) config: CoolingConfig,
    control: TempControl,
    hold: Hold,
    /// Survives between steps: a control tick in auto raises it to the
    /// floor and otherwise leaves it.
    pub(crate) pwm: FanPwm,
    /// What the PID followed on the last measurement.
    pid_input: Option<PidInput>,
    /// The dangerous temperature flag, as thermal last published it.
    dangerous: bool,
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
            config: cooling,
            hold: Hold::None,
            pwm,
            pid_input: None,
            dangerous: false,
        }
    }

    /// Take the dangerous temperature flag, which the loop reads before
    /// each step.
    pub(crate) fn set_dangerous(&mut self, dangerous: bool) {
        self.dangerous = dangerous;
    }

    /// What the PID follows, for the metrics. `None` under
    /// [`FanMode::Fixed`] and under a hold.
    pub(crate) fn pid_input(&self) -> Option<PidInput> {
        let driving = self.config.mode == FanMode::Auto && self.hold == Hold::None;
        self.pid_input.filter(|_| driving)
    }

    pub(crate) fn reconfigure(&mut self, updated: &Config) {
        refresh_control(&mut self.control, &self.config, &updated.cooling);
        // The first reading of another kind would reach the input smoother
        // as a jump, so the smoother starts afresh, as after a hold.
        if updated.cooling.target.source != self.config.target.source {
            self.control.forget_input();
        }
        self.config = updated.cooling.clone();
    }

    /// The temperature the PID follows arrived from thermal. `None`
    /// means no reading of the target's kind is inside the window of the
    /// thermal filter, and the fan keeps its duty. A fixed duty ignores the
    /// reading. The dangerous temperature flag holds the fan at full over
    /// both.
    ///
    /// The reading names the kind and the statistic thermal selected it by.
    /// Thermal and this loop take a config change on their own schedules, so a
    /// reading can answer a target this loop has already left. The duty then
    /// stands until the next reading, because a value of another kind would
    /// reach the PID as its input.
    ///
    /// A run of readings without a measurement skips the PID update. The
    /// input smoother and the derivative restart after any hold, because a
    /// stale value in either would drive the fan on every tick until its
    /// smoother caught up.
    pub(crate) fn on_reading(&mut self, reading: PidTemperature) -> FanPwm {
        let PidTarget {
            source,
            statistic,
            temp: target,
        } = self.config.target;
        if self.dangerous {
            return self.hold_for_danger();
        }
        if (reading.source, reading.statistic) != (source, statistic) {
            return self.pwm;
        }
        self.pwm = match (self.config.mode, reading.temp) {
            // Fixed ignores the reading and never advances the PID; the
            // mode transition back to auto rebuilds the controller, so no
            // state is carried across.
            (FanMode::Fixed, _) => {
                self.leave_hold();
                fixed_pwm(&self.config)
            }
            (FanMode::Auto, None) => {
                self.hold = Hold::NoMeasurement;
                self.pwm
            }
            (FanMode::Auto, Some(temp)) => {
                self.leave_hold();
                let pid_input = PidInput {
                    source,
                    statistic,
                    temp,
                    target,
                };
                self.pid_input = Some(pid_input);
                self.control.update(pid_input.temp)
            }
        };
        self.pwm
    }

    /// Hold the fan at full while the dangerous temperature flag is set.
    fn hold_for_danger(&mut self) -> FanPwm {
        self.hold = Hold::Dangerous;
        self.pwm = FanPwm::FULL;
        self.pwm
    }

    /// Leave a hold on a reading that measured, restarting the input
    /// smoother and the derivative, see [`Self::on_reading`].
    fn leave_hold(&mut self) {
        if self.hold != Hold::None {
            self.control.forget_input();
        }
        self.hold = Hold::None;
    }

    /// The control tick, independent of the thermal task: full while the
    /// dangerous temperature flag is set, so the fan answers the flag
    /// within one [`CONTROL_INTERVAL`].
    ///
    /// Otherwise this tick is fixed mode's only cadence, so a new fixed
    /// duty reaches the fan within one [`CONTROL_INTERVAL`]. In auto it
    /// raises the fan to the floor instead, which is what the transition
    /// out of fixed needs: the PID commands nothing until the next
    /// reading, so a low fixed duty would otherwise hold for a whole
    /// sample interval after the operator left fixed mode. A duty above
    /// the floor stands until that reading.
    pub(crate) fn on_tick(&mut self) -> FanPwm {
        if self.dangerous {
            return self.hold_for_danger();
        }
        // A hold at full stands until a reading ends it. A fan that keeps
        // its duty for want of a measurement still takes a new fixed duty
        // and a raised floor.
        if self.hold != Hold::Dangerous {
            self.pwm = match self.config.mode {
                FanMode::Fixed => fixed_pwm(&self.config),
                FanMode::Auto => self
                    .pwm
                    .max(FanPwm::from_percent(self.config.pid.min_fan_pwm)),
            };
        }
        self.pwm
    }
}
