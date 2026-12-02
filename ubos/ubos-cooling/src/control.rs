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

//! The fan decision: the duty of each step, the two failsafes that hold
//! the fan at full, and the config the loop runs on.

use embassy_time::{Duration, Instant};
use ubos_config::{Config, CoolingConfig, FanMode};
use ubos_config::{PidTarget, Source, Statistic};
use ubos_core::units::{FanPwm, Temperature};
use ubos_logging::info;
use ubos_thermal::{PidTemperature, SAMPLE_INTERVAL};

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
/// it reads the tach, republishes telemetry and checks the staleness
/// failsafe. Short, so it adds little to the detection latency that
/// [`STALE_TIMEOUT`] dominates.
pub(crate) const CONTROL_INTERVAL: Duration = Duration::from_secs(1);

/// Thermal silence after which the task is stalled and the fan forced
/// to full: 7 sample intervals. A live thermal task publishes on every
/// tick, so the window only has to outlast a late tick, and a tick is late
/// by as long as its sample runs: a sensor array waits out a read timeout
/// for each sensor that does not answer. A false stall runs the fan at
/// full. A wedged task runs at most this plus one [`CONTROL_INTERVAL`],
/// since the check runs on the control tick. Across that window the fan
/// holds the configured floor or fixed duty, so a board that configures
/// either to 0 gets no airflow until it closes.
pub(crate) const STALE_TIMEOUT: Duration = Duration::from_millis(SAMPLE_INTERVAL.as_millis() * 7);

/// Why the fan is held at full. A hold overrides the PID and the fixed
/// duty alike, so a low fixed duty costs hashrate, not the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    None,
    /// The last reading carried no measurement, so the fan parks at full
    /// rather than following a value never measured. The control tick
    /// hands nothing back in between, which would cycle it. An idle
    /// board is in this state, because the window of its thermal filter
    /// holds no reading.
    NoMeasurement,
    /// No reading inside the stale window, so the PID can no longer be
    /// trusted.
    Stalled,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) pwm: FanPwm,
    pub(crate) note: Option<Note>,
}

/// A [`Hold::Stalled`] transition, logged once each way.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Note {
    /// Carries the silence measured.
    Stalled(Duration),
    /// A reading arrived after a stall. One carrying no measurement
    /// still clears it: the task is alive to have sent it.
    Recovered,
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

/// The fan decision, apart from the hardware and the clock. Nothing
/// here awaits, so every transition is a plain call a test can drive.
pub(crate) struct Cooling {
    pub(crate) config: CoolingConfig,
    control: TempControl,
    hold: Hold,
    /// Survives between steps: a control tick in auto raises it to the
    /// floor and otherwise leaves it.
    pub(crate) pwm: FanPwm,
    last_reading: Instant,
    /// What the PID followed on the last measurement.
    pid_input: Option<PidInput>,
}

impl Cooling {
    /// Start at the configured floor, or at the fixed duty. Either
    /// percent flows straight through, so a configured 0 holds the fan
    /// stopped until the first reading.
    pub(crate) fn new(config: &Config, tuning: PidTuning, now: Instant) -> Self {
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
            last_reading: now,
            pid_input: None,
        }
    }

    /// What the PID follows, for the metrics. `None` under
    /// [`FanMode::Fixed`] and while a failsafe holds the fan at full.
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

    /// The temperature the PID follows arrived from thermal at `now`. `None`
    /// means no reading of the target's kind is inside the window of the
    /// thermal filter, and it holds a fixed duty at full as it holds the PID.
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
    pub(crate) fn on_reading(&mut self, reading: PidTemperature, now: Instant) -> Step {
        self.last_reading = now;
        let note = (self.hold == Hold::Stalled).then_some(Note::Recovered);
        let PidTarget {
            source,
            statistic,
            temp: target,
        } = self.config.target;
        if (reading.source, reading.statistic) != (source, statistic) {
            // The stall ends on this reading as on any other, and the
            // fan stays at full until a reading steers it, so the
            // recovery is reported once.
            if self.hold == Hold::Stalled {
                self.pwm = self.hold_full();
            }
            return Step {
                pwm: self.pwm,
                note,
            };
        }
        self.pwm = match (self.config.mode, reading.temp) {
            (_, None) => self.hold_full(),
            // Fixed ignores the reading and never advances the PID; the
            // mode transition back to auto rebuilds the controller, so no
            // state is carried across.
            (FanMode::Fixed, Some(_)) => {
                self.leave_hold();
                fixed_pwm(&self.config)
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
        Step {
            pwm: self.pwm,
            note,
        }
    }

    /// Hold the fan at full on a reading that left nothing to steer by.
    fn hold_full(&mut self) -> FanPwm {
        self.hold = Hold::NoMeasurement;
        FanPwm::FULL
    }

    /// Leave a hold on a reading that measured, restarting the input
    /// smoother and the derivative, see [`Self::on_reading`].
    fn leave_hold(&mut self) {
        if self.hold != Hold::None {
            self.control.forget_input();
        }
        self.hold = Hold::None;
    }

    /// The control tick, independent of the thermal task: full when that
    /// task has gone silent past the stale window.
    ///
    /// Otherwise this tick is fixed mode's only cadence, so a new fixed
    /// duty reaches the fan within one [`CONTROL_INTERVAL`]. In auto it
    /// raises the fan to the floor instead, which is what the transition
    /// out of fixed needs: the PID commands nothing until the next
    /// reading, so a low fixed duty would otherwise hold for a whole
    /// sample interval after the operator left fixed mode. A duty above
    /// the floor stands until that reading.
    pub(crate) fn on_tick(&mut self, now: Instant) -> Step {
        let silence = now.duration_since(self.last_reading);
        if silence >= STALE_TIMEOUT {
            let note = (self.hold != Hold::Stalled).then_some(Note::Stalled(silence));
            self.hold = Hold::Stalled;
            self.pwm = FanPwm::FULL;
            return Step {
                pwm: self.pwm,
                note,
            };
        }
        if self.hold == Hold::None {
            self.pwm = match self.config.mode {
                FanMode::Fixed => fixed_pwm(&self.config),
                FanMode::Auto => self
                    .pwm
                    .max(FanPwm::from_percent(self.config.pid.min_fan_pwm)),
            };
        }
        Step {
            pwm: self.pwm,
            note: None,
        }
    }
}
