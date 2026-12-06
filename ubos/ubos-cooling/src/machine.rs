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

//! The fan states as a machine of the `transitions` crate. Each state is
//! a type that declares the states it leads to, so the code cannot take a
//! transition that no state declares.

use embassy_time::Instant;
use transitions::{State, machine, successors};
use ubos_config::{CoolingConfig, FanMode};
use ubos_core::units::Temperature;

use crate::context::{Change, Context};

#[cfg(test)]
#[path = "tests/machine.rs"]
mod tests;

/// What one step of the machine answers. No state waits, so one poll
/// finishes a step.
#[derive(Clone, Copy)]
pub(crate) enum Event<'a> {
    /// The cooling section of a published config. Each state chooses
    /// what it leads to on it.
    Config(&'a CoolingConfig),
    /// A reading of the target that the loop follows arrived from
    /// thermal. A reading without a temperature means that no reading of
    /// the target's kind is inside the window of the thermal filter.
    Reading(Option<Temperature>),
    /// The control tick, independent of the thermal task. It is the only
    /// cadence of a fixed duty, so a new one reaches the fan within one
    /// `CONTROL_INTERVAL`.
    Tick,
    /// The dangerous temperature flag is set. The loop sends it on each
    /// wake while the flag is set, in place of the event of that wake,
    /// so the fan answers the flag within one `CONTROL_INTERVAL`.
    Danger,
}

/// What the states run against: the context, the event of one step and
/// the time of it. It lives for that step, so a state cannot run without
/// an event.
pub(crate) struct Step<'a> {
    pub(crate) context: &'a mut Context,
    pub(crate) event: Event<'a>,
    /// The loop owns the clock and gives the present time with each
    /// step, so a state measures a time and one poll still finishes it.
    #[expect(dead_code, reason = "no state reads the time yet")]
    pub(crate) now: Instant,
}

/// Auto mode with no temperature of the PID target, so the PID commands
/// nothing and the fan keeps its duty above the floor. A boot and an idle
/// board are in this state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoMeasurement;

/// Auto mode with the PID on the fan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pid {
    /// The temperature of the last PID step, for the metrics.
    pub(crate) measured: Temperature,
}

/// Fixed mode: the configured duty drives the fan, whatever thermal
/// measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fixed;

/// The dangerous temperature flag is set, so the fan runs at full until
/// the flag clears and a reading follows. Mining cuts the rail on the
/// flag, which stops the readings of the dies, so the state stands until
/// something measures again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dangerous;

successors! {
    /// What [`NoMeasurement`] may lead to.
    pub(crate) enum NoMeasurementNext {
        /// A step that brings no temperature of the target.
        Stay(NoMeasurement),
        /// A temperature of the target arrived.
        Measure(Pid),
        /// The config changed to fixed mode.
        Fix(Fixed),
        /// The dangerous temperature flag is set.
        Danger(Dangerous),
    }
}

successors! {
    /// What [`Pid`] may lead to.
    pub(crate) enum PidNext {
        /// A step that leaves the PID on the fan.
        Follow(Pid),
        /// A reading of the target without a temperature.
        Lose(NoMeasurement),
        /// The config changed the kind or the statistic of the target,
        /// and no reading of the new target has arrived.
        Replace(NoMeasurement),
        /// The config changed to fixed mode.
        Fix(Fixed),
        /// The dangerous temperature flag is set.
        Danger(Dangerous),
    }
}

successors! {
    /// What [`Fixed`] may lead to.
    pub(crate) enum FixedNext {
        /// A step that leaves the config in fixed mode.
        Stay(Fixed),
        /// The config changed to auto mode, and no reading of it has
        /// arrived.
        Release(NoMeasurement),
        /// The dangerous temperature flag is set. It overrides the fixed
        /// duty as it overrides the PID, so a low fixed duty costs
        /// hashrate, not the board.
        Danger(Dangerous),
    }
}

successors! {
    /// What [`Dangerous`] may lead to.
    pub(crate) enum DangerousNext {
        /// A step that brings no reading of the target, which a config
        /// change and a flag that stays set are too.
        Hold(Dangerous),
        /// A temperature of the target arrived in auto mode.
        Recover(Pid),
        /// A reading of the target without a temperature, in auto mode.
        Blind(NoMeasurement),
        /// A reading of the target in fixed mode.
        Fix(Fixed),
    }
}

successors! {
    /// The loop sends the dangerous temperature flag as an event, so
    /// each state handles it in its own `run` and no transition applies
    /// to every state.
    pub(crate) enum Anywhere {}
}

machine! {
    /// What drives the fan.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum FanMachine {
        NoMeasurement(NoMeasurement),
        Pid(Pid),
        Fixed(Fixed),
        Dangerous(Dangerous),
    }
    anywhere = Anywhere;
}

impl FanMachine {
    /// The state a mode is in before a reading of it arrives.
    pub(crate) fn before_a_reading(mode: FanMode) -> Self {
        match mode {
            FanMode::Auto => Self::NoMeasurement(NoMeasurement),
            FanMode::Fixed => Self::Fixed(Fixed),
        }
    }
}

impl Pid {
    /// Hand the fan to the PID from another state.
    fn enter(context: &mut Context, temp: Temperature) -> Self {
        context.restart_input();
        Self::follow(context, temp)
    }

    /// Advance the PID by `temp`.
    fn follow(context: &mut Context, temp: Temperature) -> Self {
        context.follow(temp);
        Self { measured: temp }
    }
}

impl Dangerous {
    /// Set the fan to full.
    fn enter(context: &mut Context) -> Self {
        context.full();
        Self
    }
}

impl<'a> State<Step<'a>> for NoMeasurement {
    type Next = NoMeasurementNext;

    async fn run(self, step: &mut Step<'a>) -> NoMeasurementNext {
        match step.event {
            Event::Config(new) => match step.context.take_config(new) {
                Change::Mode => return NoMeasurementNext::Fix(Fixed),
                Change::Target | Change::Neither => {}
            },
            // A fan that keeps its duty for want of a measurement still
            // takes a raised floor.
            Event::Tick => step.context.raise_to_floor(),
            Event::Danger => return NoMeasurementNext::Danger(Dangerous::enter(step.context)),
            Event::Reading(None) => {}
            Event::Reading(Some(temp)) => {
                return NoMeasurementNext::Measure(Pid::enter(step.context, temp));
            }
        }
        NoMeasurementNext::Stay(self)
    }
}

impl<'a> State<Step<'a>> for Pid {
    type Next = PidNext;

    async fn run(self, step: &mut Step<'a>) -> PidNext {
        match step.event {
            Event::Config(new) => match step.context.take_config(new) {
                Change::Mode => return PidNext::Fix(Fixed),
                Change::Target => return PidNext::Replace(NoMeasurement),
                Change::Neither => {}
            },
            Event::Tick => step.context.raise_to_floor(),
            Event::Danger => return PidNext::Danger(Dangerous::enter(step.context)),
            Event::Reading(None) => return PidNext::Lose(NoMeasurement),
            Event::Reading(Some(temp)) => {
                return PidNext::Follow(Self::follow(step.context, temp));
            }
        }
        PidNext::Follow(self)
    }
}

impl<'a> State<Step<'a>> for Fixed {
    type Next = FixedNext;

    /// Take the fixed duty on a reading or a tick. The change back to
    /// auto mode rebuilds the controller, so the PID carries nothing
    /// across this state.
    async fn run(self, step: &mut Step<'a>) -> FixedNext {
        match step.event {
            Event::Config(new) => match step.context.take_config(new) {
                Change::Mode => return FixedNext::Release(NoMeasurement),
                Change::Target | Change::Neither => {}
            },
            Event::Danger => return FixedNext::Danger(Dangerous::enter(step.context)),
            Event::Reading(_) | Event::Tick => step.context.take_fixed_duty(),
        }
        FixedNext::Stay(self)
    }
}

impl<'a> State<Step<'a>> for Dangerous {
    type Next = DangerousNext;

    /// The state stands in both modes, so it reads the mode of the config
    /// to choose the state that a reading leads to.
    async fn run(self, step: &mut Step<'a>) -> DangerousNext {
        let temp = match step.event {
            Event::Reading(temp) => temp,
            Event::Tick | Event::Danger => return DangerousNext::Hold(self),
            Event::Config(new) => {
                step.context.take_config(new);
                return DangerousNext::Hold(self);
            }
        };
        match (step.context.config().mode, temp) {
            (FanMode::Fixed, _) => {
                step.context.take_fixed_duty();
                DangerousNext::Fix(Fixed)
            }
            (FanMode::Auto, None) => DangerousNext::Blind(NoMeasurement),
            (FanMode::Auto, Some(temp)) => DangerousNext::Recover(Pid::enter(step.context, temp)),
        }
    }
}
