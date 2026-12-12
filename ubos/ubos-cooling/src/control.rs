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

//! The fan decision: the machine of the fan states, and the step each
//! wake of the loop takes on it.

use embassy_time::{Duration, Instant};
use transitions::Machine;
use ubos_config::{Config, CoolingConfig, PidTarget};
use ubos_core::units::{FanPwm, Power, Temperature, ThermalConductance};
use ubos_thermal::PidTemperature;

use crate::PidTuning;
use crate::context::Context;
use crate::machine::{Event, FanMachine, Rail, Regulate, Sample, Step};

#[cfg(test)]
#[path = "tests/decide.rs"]
mod tests;

/// Cadence at which the loop wakes independently of the thermal task:
/// it reads the tach, republishes telemetry and takes the dangerous
/// temperature flag and a new fixed duty.
pub(crate) const CONTROL_INTERVAL: Duration = Duration::from_secs(1);

/// What the PID follows on a reading: its target and the value that
/// thermal measured for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PidInput {
    pub(crate) target: PidTarget,
    pub(crate) measured: Temperature,
}

/// The fan decision, apart from the hardware: the context and the
/// machine that runs on it, with one method for each wake of the loop.
/// Each wake is one [`Event`] and one run of the machine, so no code
/// outside this type sets its state.
pub(crate) struct Cooling {
    context: Context,
    machine: FanMachine,
}

impl Cooling {
    /// Start in the state a mode is in before a reading of it arrives.
    pub(crate) fn new(config: &Config, tuning: PidTuning) -> Self {
        let context = Context::new(config, tuning);
        let machine = FanMachine::before_a_reading(context.config().mode);
        Self { context, machine }
    }

    pub(crate) fn config(&self) -> &CoolingConfig {
        self.context.config()
    }

    pub(crate) fn pwm(&self) -> FanPwm {
        self.context.pwm()
    }

    /// What the PID or the balance follows, for the metrics. `None` in
    /// every state but [`Regulate`].
    pub(crate) fn pid_input(&self) -> Option<PidInput> {
        let FanMachine::Regulate(Regulate { measured }) = self.machine else {
            return None;
        };
        Some(PidInput {
            target: self.context.config().target,
            measured,
        })
    }

    /// The conductance that the balance holds, for the metrics. `None`
    /// while a state other than [`Regulate`] or a mode other than the
    /// balance drives the fan, and before the balance has one, so the
    /// series shows what drives the fan.
    pub(crate) fn conductance(&self) -> Option<ThermalConductance> {
        let FanMachine::Regulate(_) = self.machine else {
            return None;
        };
        self.context.conductance()
    }

    /// Take a published config.
    pub(crate) async fn reconfigure(&mut self, updated: &Config, now: Instant) {
        self.step(Event::Config(&updated.cooling), now).await;
    }

    /// Take a reading from thermal, with the power of the rail when the
    /// supply has one that the balance can use, and with the air
    /// temperature on a board that measures it. A reading of a target
    /// that the loop has left is no event, so no state can take its
    /// value: see [`Context::follows`].
    pub(crate) async fn on_reading(
        &mut self,
        reading: PidTemperature,
        power: Option<Power>,
        ambient: Option<Temperature>,
        now: Instant,
    ) -> FanPwm {
        if !self.context.follows(reading) {
            return self.context.pwm();
        }
        let sample = reading.temp.map(|temp| Sample {
            temp,
            power,
            ambient,
        });
        self.step(Event::Reading(sample), now).await
    }

    /// Take the rail at this wake, as [`Event::Rail`] describes.
    pub(crate) async fn on_rail(&mut self, rail: Rail, now: Instant) {
        self.step(Event::Rail(rail), now).await;
    }

    /// Take the control tick.
    pub(crate) async fn on_tick(&mut self, now: Instant) -> FanPwm {
        self.step(Event::Tick, now).await
    }

    /// Take the dangerous temperature flag: see [`Event::Danger`].
    pub(crate) async fn on_danger(&mut self, now: Instant) -> FanPwm {
        self.step(Event::Danger, now).await
    }

    /// Run the machine on one event at `now` and answer the duty it
    /// leaves.
    async fn step(&mut self, event: Event<'_>, now: Instant) -> FanPwm {
        let mut step = Step {
            context: &mut self.context,
            event,
            now,
        };
        self.machine = self.machine.run(&mut step).await;
        self.context.pwm()
    }
}
