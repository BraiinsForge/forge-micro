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

//! The context of the fan states: the config, the two laws and the duty.

use ubos_config::{Config, CoolingConfig, FanMode, PidTarget, Source, Statistic};
use ubos_core::units::{FanPwm, Power, Temperature, ThermalConductance};
use ubos_logging::info;
use ubos_thermal::PidTemperature;

use crate::PidTuning;
use crate::balance::{HeatBalance, Load};
use crate::machine::Sample;
use crate::pid::TempControl;

/// The configured percent flows straight through, so a fixed 0 stops
/// the fan while the rail is on: [`ubos_config::CoolingConfig::min_fan_pwm`]
/// bounds the PID output and is the duty of an idle fan.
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
        config.min_fan_pwm,
        config.fixed_fan_pwm
    );
}

/// What a config change moved, of what the states read.
pub(crate) enum Change {
    /// The fan mode.
    Mode,
    /// The kind or the statistic of the PID target, in the same mode.
    Target,
    /// Neither of them.
    Neither,
}

/// What selects the temperature that thermal publishes for a target.
fn selection(target: PidTarget) -> (Source, Statistic) {
    (target.source, target.statistic)
}

/// The air temperature that the loop takes for a board with no ambient
/// sensor. An error in it moves what the heat balance learns of the
/// machine, and the balance still brings the temperature to the target.
pub(crate) const AMBIENT: Temperature = Temperature::from_celsius(25);

/// What the loop last read of the rail and of the air, which stands for
/// a reading that a sample lacks.
pub(crate) struct Inputs {
    power: Option<Power>,
    /// The air changes in hours, so the last reading stands for one that
    /// left the window of thermal.
    ambient: Option<Temperature>,
}

impl Inputs {
    pub(crate) const fn new() -> Self {
        Self {
            power: None,
            ambient: None,
        }
    }

    /// The load and the air of one sample, from the `power` and the
    /// `ambient` that the loop read in it.
    pub(crate) fn take(
        &mut self,
        power: Option<Power>,
        ambient: Option<Temperature>,
    ) -> (Option<Load>, Temperature) {
        // A supply with no power sensor reads zero on each sample, so a
        // zero is a measured power only after a power above it.
        let measured = power.filter(|power| self.power.is_some() || power.as_watts() > 0.0);
        self.power = measured.or(self.power);
        self.ambient = ambient.or(self.ambient);
        let load = measured.map(Load::Measured).or(self.power.map(Load::Held));
        (load, self.ambient.unwrap_or(AMBIENT))
    }
}

/// What the fan states borrow to do their work: the config, the PID,
/// the heat balance and the duty. Each write of the duty is a method here, so the states
/// name what they do to the fan and hold none of its parts.
pub(crate) struct Context {
    config: CoolingConfig,
    control: TempControl,
    balance: HeatBalance,
    inputs: Inputs,
    /// Whether the balance waits for a power since the fan last came to
    /// the law, which the log says once for each change.
    waits: bool,
    /// Survives between steps: a control tick in auto raises it to the
    /// floor and otherwise leaves it.
    pwm: FanPwm,
}

impl Context {
    /// Start at the configured floor, or at the fixed duty. Either
    /// percent flows straight through, so a configured 0 holds the fan
    /// stopped until the first reading.
    pub(crate) fn new(config: &Config, tuning: PidTuning) -> Self {
        let cooling = config.cooling.clone();
        let pwm = match cooling.mode {
            FanMode::Auto | FanMode::Balance => FanPwm::from_percent(cooling.min_fan_pwm),
            FanMode::Fixed => fixed_pwm(&cooling),
        };
        Self {
            control: TempControl::from_config(&cooling, tuning),
            balance: HeatBalance::from_config(&cooling),
            inputs: Inputs::new(),
            waits: false,
            config: cooling,
            pwm,
        }
    }

    pub(crate) fn config(&self) -> &CoolingConfig {
        &self.config
    }

    pub(crate) fn pwm(&self) -> FanPwm {
        self.pwm
    }

    /// Whether `reading` answers the target that the loop follows.
    /// Thermal and this loop take a config change on their own schedules,
    /// so a reading can answer a target this loop has already left, and
    /// its value would reach the PID as an input of another kind.
    pub(crate) fn follows(&self, reading: PidTemperature) -> bool {
        (reading.source, reading.statistic) == selection(self.config.target)
    }

    /// Raise the duty to the floor, which a tick in auto mode does. The
    /// PID commands nothing until the next reading, so a low fixed duty
    /// would otherwise hold for a whole sample interval after the
    /// operator left fixed mode.
    pub(crate) fn raise_to_floor(&mut self) {
        self.pwm = self.pwm.max(self.floor());
    }

    /// Set the duty to the floor, from above and from below, which an
    /// idle fan does. A board with no power makes no heat, so the floor
    /// is enough in both modes, and a fan below the floor tends to stop,
    /// which leaves a warm board with no airflow.
    pub(crate) fn take_floor(&mut self) {
        self.pwm = self.floor();
    }

    fn floor(&self) -> FanPwm {
        FanPwm::from_percent(self.config.min_fan_pwm)
    }

    /// Take the configured fixed duty.
    pub(crate) fn take_fixed_duty(&mut self) {
        self.pwm = fixed_pwm(&self.config);
    }

    /// Set the fan to full.
    pub(crate) fn full(&mut self) {
        self.pwm = FanPwm::FULL;
    }

    /// Restart what each law holds of its input, which a state does when
    /// it hands the fan to the law of the mode: the input smoother and
    /// the derivative of the PID, and the temperatures of the balance. A
    /// stale value in the PID would drive the fan on every tick until its
    /// smoother caught up.
    pub(crate) fn restart_input(&mut self) {
        self.control.forget_input();
        self.balance.forget_input();
        self.waits = false;
    }

    /// Advance the law of the mode by `sample` and take its output as the
    /// duty.
    pub(crate) fn follow(&mut self, sample: Sample) {
        let (load, ambient) = self.inputs.take(sample.power, sample.ambient);
        self.pwm = match self.config.mode {
            FanMode::Balance => {
                self.log_wait(load.is_none());
                self.balance.update(sample.temp, load, ambient, self.pwm)
            }
            FanMode::Auto | FanMode::Fixed => self.control.update(sample.temp),
        };
    }

    /// Say why the fan of the balance runs at full, and when that ends.
    fn log_wait(&mut self, waits: bool) {
        if waits == self.waits {
            return;
        }
        self.waits = waits;
        if waits {
            info!("cooling: the supply gave no power above zero, so the fan runs at full");
        } else {
            info!("cooling: the supply gave a power, so the heat balance has the fan");
        }
    }

    /// Whether the config holds the fan at the fixed duty.
    pub(crate) fn is_fixed(&self) -> bool {
        self.config.mode == FanMode::Fixed
    }

    /// The conductance that the balance holds at the present duty, in
    /// balance mode.
    pub(crate) fn conductance(&self) -> Option<ThermalConductance> {
        if self.config.mode != FanMode::Balance {
            return None;
        }
        self.balance.conductance(self.pwm)
    }

    /// Take the cooling section of a published config, which is the part
    /// of a config change that every state shares. An unchanged section
    /// returns before logging, so an unrelated config update is silent
    /// here.
    pub(crate) fn take_config(&mut self, new: &CoolingConfig) -> Change {
        let old = &self.config;
        if new == old {
            return Change::Neither;
        }
        let mode_changed = new.mode != old.mode;
        let target_changed = selection(new.target) != selection(old.target);
        // The accumulated integral describes a loop that a new mode or
        // floor ends, so either rebuilds the controller. Anything else
        // only moves the setpoint.
        if mode_changed || new.min_fan_pwm != old.min_fan_pwm {
            self.control.reconfigure(new);
        } else {
            self.control.set_target(new.target.temp);
        }
        self.balance.reconfigure(new);
        log_cooling("cooling: updated", new);
        self.config = new.clone();
        if mode_changed {
            return Change::Mode;
        }
        if target_changed {
            return Change::Target;
        }
        Change::Neither
    }
}
