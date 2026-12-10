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

use embassy_time::{Duration, Instant};
use transitions::{State, machine, successors};
use ubos_config::{CoolingConfig, FanMode};
use ubos_core::units::{Power, Temperature};
use ubos_logging::info;

use crate::context::{Change, Context};

#[cfg(test)]
#[path = "tests/machine.rs"]
mod tests;

/// What the PSU says of the hashboard rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rail {
    /// The rail is on or can be on, so the control drives the fan.
    On,
    /// The PSU confirmed a cut, so the board makes no heat and the fan
    /// idles.
    Cut,
}

/// One temperature of the PID target, with what the loop read beside
/// it.
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) temp: Temperature,
    /// The power of the rail, when the supply has one that the balance
    /// can use.
    pub(crate) power: Option<Power>,
    /// The air temperature, on a board that measures it.
    pub(crate) ambient: Option<Temperature>,
}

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
    Reading(Option<Sample>),
    /// The rail at this wake. Each wake brings it, so a state takes the
    /// rail it already stands for as no change.
    Rail(Rail),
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
    pub(crate) now: Instant,
}

/// Auto or balance mode with no temperature of the PID target, so
/// neither law commands and the fan keeps its duty above the floor. A board is in this
/// state from its boot or from a rail that came on to its first
/// temperature, and whenever the reading of the target is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoMeasurement;

/// Auto or balance mode with the law of the mode on the fan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Regulate {
    /// The temperature of the last step of the law, for the metrics.
    pub(crate) measured: Temperature,
}

/// Fixed mode: the configured duty drives the fan, whatever thermal
/// measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fixed;

/// The dangerous temperature flag is set with the rail on, so the fan
/// runs at full until the flag clears and a reading follows. Mining cuts
/// the rail on the flag, and a board with no power makes no more heat, so
/// the cut leads to [`Hold`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dangerous;

/// How long the fan keeps its duty after the rail goes off, before it
/// runs at the floor. The board is still hot from the mining then: the
/// duty that cooled the mining carries that heat away, and an unchanged
/// duty cools the board without a thermal shock.
pub(crate) const RAIL_OFF_HOLD: Duration = Duration::from_secs(60);

/// The rail is cut, so the fan keeps its duty for [`RAIL_OFF_HOLD`] in
/// both modes. The dangerous temperature flag still raises the duty to
/// full here, because the loop can see the cut before it sees the flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hold {
    /// The time of the cut, which the hold counts from.
    pub(crate) since: Instant,
}

/// The rail is off and the hold is over, so the fan runs at the floor in
/// both modes: a fixed duty is the operator's answer to the heat of
/// mining, and a board with no power makes none. The dangerous
/// temperature flag stays set until the operator clears it, so a fan that
/// followed it here would run at full for as long as the board waits for
/// the operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Idle;

successors! {
    /// What [`NoMeasurement`] may lead to.
    pub(crate) enum NoMeasurementNext {
        /// A step that brings no temperature of the target.
        Stay(NoMeasurement),
        /// A temperature of the target arrived.
        Measure(Regulate),
        /// The config changed to fixed mode.
        Fix(Fixed),
        /// The dangerous temperature flag is set.
        Danger(Dangerous),
        /// The rail went off.
        Cut(Hold),
    }
}

successors! {
    /// What [`Regulate`] may lead to.
    pub(crate) enum RegulateNext {
        /// A step that leaves the law on the fan.
        Follow(Regulate),
        /// A reading of the target without a temperature.
        Lose(NoMeasurement),
        /// The config changed the kind or the statistic of the target, or
        /// changed to the other law, and no reading of it has arrived.
        Replace(NoMeasurement),
        /// The config changed to fixed mode.
        Fix(Fixed),
        /// The dangerous temperature flag is set.
        Danger(Dangerous),
        /// The rail went off.
        Cut(Hold),
    }
}

successors! {
    /// What [`Fixed`] may lead to.
    pub(crate) enum FixedNext {
        /// A step that leaves the config in fixed mode.
        Stay(Fixed),
        /// The config changed to auto or balance mode, and no reading of
        /// it has arrived.
        Release(NoMeasurement),
        /// The dangerous temperature flag is set. It overrides the fixed
        /// duty as it overrides the PID, so a low fixed duty costs
        /// hashrate, not the board.
        Danger(Dangerous),
        /// The rail went off.
        Cut(Hold),
    }
}

successors! {
    /// What [`Dangerous`] may lead to.
    pub(crate) enum DangerousNext {
        /// A step that brings no reading of the target, which a config
        /// change and a flag that stays set are too.
        Stay(Dangerous),
        /// A temperature of the target arrived in auto or balance mode.
        Recover(Regulate),
        /// A reading of the target without a temperature, in auto or
        /// balance mode.
        Blind(NoMeasurement),
        /// A reading of the target in fixed mode.
        Fix(Fixed),
        /// The rail went off, so nothing on the board makes more heat.
        /// The hold keeps the full duty.
        Cut(Hold),
    }
}

successors! {
    /// What [`Hold`] may lead to.
    pub(crate) enum HoldNext {
        /// A step inside the hold.
        Stay(Hold),
        /// The hold is over.
        Rest(Idle),
        /// The rail came on in auto mode. The fan keeps its duty until the
        /// first temperature, as it keeps the floor from a boot, and that
        /// temperature takes [`NoMeasurementNext::Measure`], which
        /// restarts the input smoother.
        Resume(NoMeasurement),
        /// The rail came on in fixed mode.
        Fix(Fixed),
    }
}

successors! {
    /// What [`Idle`] may lead to.
    pub(crate) enum IdleNext {
        /// A step that leaves the rail off.
        Stay(Idle),
        /// The rail came on in auto mode, as [`HoldNext::Resume`].
        Resume(NoMeasurement),
        /// The rail came on in fixed mode.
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
        Regulate(Regulate),
        Fixed(Fixed),
        Dangerous(Dangerous),
        Hold(Hold),
        Idle(Idle),
    }
    anywhere = Anywhere;
}

impl FanMachine {
    /// The state a mode is in before a reading of it arrives.
    pub(crate) fn before_a_reading(mode: FanMode) -> Self {
        match mode {
            FanMode::Auto | FanMode::Balance => Self::NoMeasurement(NoMeasurement),
            FanMode::Fixed => Self::Fixed(Fixed),
        }
    }
}

impl Regulate {
    /// Hand the fan to the law of the mode from another state.
    fn enter(context: &mut Context, sample: Sample) -> Self {
        context.restart_input();
        Self::follow(context, sample)
    }

    /// Advance the law of the mode by `sample`.
    fn follow(context: &mut Context, sample: Sample) -> Self {
        context.follow(sample);
        Self {
            measured: sample.temp,
        }
    }
}

impl Dangerous {
    /// Set the fan to full.
    fn enter(context: &mut Context) -> Self {
        context.full();
        Self
    }
}

impl Hold {
    /// Start the hold at `now`, with the duty the fan has.
    fn enter(now: Instant) -> Self {
        info!(
            "cooling: rail off, the fan keeps its duty for {} s and then runs at the floor",
            RAIL_OFF_HOLD.as_secs()
        );
        Self { since: now }
    }
}

impl Idle {
    /// Set the fan to the floor.
    fn enter(context: &mut Context) -> Self {
        context.take_floor();
        Self
    }
}

/// Log that the rail came on, which [`Hold`] and [`Idle`] both lead from.
fn log_rail_on() {
    info!("cooling: rail on, the fan follows the control again");
}

impl<'a> State<Step<'a>> for NoMeasurement {
    type Next = NoMeasurementNext;

    async fn run(self, step: &mut Step<'a>) -> NoMeasurementNext {
        match step.event {
            Event::Config(new) => match step.context.take_config(new) {
                Change::Mode if step.context.is_fixed() => {
                    return NoMeasurementNext::Fix(Fixed);
                }
                Change::Mode | Change::Target | Change::Neither => {}
            },
            // A fan that keeps its duty for want of a measurement still
            // takes a raised floor.
            Event::Tick => step.context.raise_to_floor(),
            Event::Danger => return NoMeasurementNext::Danger(Dangerous::enter(step.context)),
            Event::Rail(Rail::Cut) => return NoMeasurementNext::Cut(Hold::enter(step.now)),
            Event::Rail(Rail::On) | Event::Reading(None) => {}
            Event::Reading(Some(sample)) => {
                return NoMeasurementNext::Measure(Regulate::enter(step.context, sample));
            }
        }
        NoMeasurementNext::Stay(self)
    }
}

impl<'a> State<Step<'a>> for Regulate {
    type Next = RegulateNext;

    async fn run(self, step: &mut Step<'a>) -> RegulateNext {
        match step.event {
            Event::Config(new) => match step.context.take_config(new) {
                Change::Mode if step.context.is_fixed() => return RegulateNext::Fix(Fixed),
                Change::Mode | Change::Target => return RegulateNext::Replace(NoMeasurement),
                Change::Neither => {}
            },
            Event::Tick => step.context.raise_to_floor(),
            Event::Danger => return RegulateNext::Danger(Dangerous::enter(step.context)),
            Event::Rail(Rail::Cut) => return RegulateNext::Cut(Hold::enter(step.now)),
            Event::Rail(Rail::On) => {}
            Event::Reading(None) => return RegulateNext::Lose(NoMeasurement),
            Event::Reading(Some(sample)) => {
                return RegulateNext::Follow(Self::follow(step.context, sample));
            }
        }
        RegulateNext::Follow(self)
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
            Event::Rail(Rail::Cut) => return FixedNext::Cut(Hold::enter(step.now)),
            Event::Rail(Rail::On) => {}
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
        let sample = match step.event {
            Event::Reading(sample) => sample,
            Event::Rail(Rail::Cut) => return DangerousNext::Cut(Hold::enter(step.now)),
            Event::Tick | Event::Danger | Event::Rail(Rail::On) => {
                return DangerousNext::Stay(self);
            }
            Event::Config(new) => {
                step.context.take_config(new);
                return DangerousNext::Stay(self);
            }
        };
        match (step.context.config().mode, sample) {
            (FanMode::Fixed, _) => {
                step.context.take_fixed_duty();
                DangerousNext::Fix(Fixed)
            }
            (FanMode::Auto | FanMode::Balance, None) => DangerousNext::Blind(NoMeasurement),
            (FanMode::Auto | FanMode::Balance, Some(sample)) => {
                DangerousNext::Recover(Regulate::enter(step.context, sample))
            }
        }
    }
}

impl<'a> State<Step<'a>> for Hold {
    type Next = HoldNext;

    /// The state stands in both modes, so it reads the mode of the config
    /// to choose the state that the rail leads to when it comes on. Each
    /// other event is a wake that can end the hold.
    async fn run(self, step: &mut Step<'a>) -> HoldNext {
        match step.event {
            Event::Rail(Rail::On) => {
                log_rail_on();
                return match step.context.config().mode {
                    FanMode::Auto | FanMode::Balance => HoldNext::Resume(NoMeasurement),
                    FanMode::Fixed => {
                        step.context.take_fixed_duty();
                        HoldNext::Fix(Fixed)
                    }
                };
            }
            Event::Config(new) => {
                step.context.take_config(new);
            }
            Event::Danger => step.context.full(),
            Event::Rail(Rail::Cut) | Event::Reading(_) | Event::Tick => {}
        }
        if step.now.saturating_duration_since(self.since) < RAIL_OFF_HOLD {
            return HoldNext::Stay(self);
        }
        HoldNext::Rest(Idle::enter(step.context))
    }
}

impl<'a> State<Step<'a>> for Idle {
    type Next = IdleNext;

    /// The state stands in both modes, as [`Hold`] does.
    async fn run(self, step: &mut Step<'a>) -> IdleNext {
        match step.event {
            Event::Rail(Rail::On) => {
                log_rail_on();
                return match step.context.config().mode {
                    FanMode::Auto | FanMode::Balance => IdleNext::Resume(NoMeasurement),
                    FanMode::Fixed => {
                        step.context.take_fixed_duty();
                        IdleNext::Fix(Fixed)
                    }
                };
            }
            // A new floor in the config reaches an idle fan.
            Event::Config(new) => {
                step.context.take_config(new);
                step.context.take_floor();
            }
            Event::Rail(Rail::Cut) | Event::Reading(_) | Event::Tick | Event::Danger => {}
        }
        IdleNext::Stay(self)
    }
}
