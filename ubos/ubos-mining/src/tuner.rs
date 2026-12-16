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

//! Tuning policies driven by the miner through [`ubos_tuner::Tuner`].
//!
//! Policies calculate plans. The miner owns initialization, reading collection,
//! command ordering, cancellation, and teardown. Serial actors and the PSU own
//! their confirmed settings.
//!
//! [`MachineTuner`] is the seam between the two: the firmware names the
//! machine's tuner set as the type parameter of [`crate::Miner`], and the
//! miner runs whichever tuner that set selects for the configuration.
//!
//! ## Policy and hardware boundary
//!
//! `ubos-tuner` defines the shared `Tuner`, `Readings`, and `Plan` types.
//! The fixed and power policies stay in [`fixed`] and [`power_ramp`].
//! Each returns commands and a delay without hardware access or asynchronous waits.
//! An empty plan leaves the operating point unchanged and schedules another step.
//! It does not signal completion to the mining loop.
//!
//! Each serial actor records its chain's frequency after a successful command.
//! The PSU task records the voltage a successful PSU command sets.
//!
//! The firmware names the tuner set as the `T` of `Miner` and the third argument of `miner_task!`.
//! `Tuners` serves both the fixed and the power-ramp policy, and `FixedTuner` serves the fixed policy alone.
//! The `TunerSet` of each board names one of them, and the doc of that item gives the reason.
//! The loop drives all connectors through `MachineTuner<CHAINS>`.
//! Each present chain supplies its frequency, chip count, hottest temperature, and smoothed hashrate.
//! Absent and faulted connectors have `None` entries in `Readings::chains`.
//! The miner also supplies the PSU snapshot, the last confirmed voltage command, and the configured dangerous die temperature.
//! `Readings::voltage` comes directly from the PSU record.
//! Telemetry can lag or show voltage droop.
//!
//! What the platform reports beyond `Readings` arrives as the set's `PlatformReadings`.
//! The firmware passes the function that reads them as the fourth argument of `miner_task!`.
//! The miner calls it once per step and passes the result to the tuner, which reads nothing itself.
//! Both shared policies take `()`, and the three-argument form of the macro supplies it.
//!
//! What a tuner holds for a reader outside the miner is the set's `State`.
//! The miner reads it from the set after each step and gives it to the function that the firmware passes as the fifth argument of `miner_task!`.
//! It gives `None` to that function at each cut of the rail, where it also ends the power target, so the board holds a state only while the tuner runs.
//! The miner reads no field of the state, so a set outside this repository can state what only its reader knows.
//! Both shared policies state nothing, and the shorter forms of the macro supply a function that takes nothing.
//!
//! The set lists the tuners it offers in `MachineTuner::TUNERS`: each one's name, the `Tuning` variant it reads, and whether a power tuner reads the efficiency.
//! The firmware passes the list to `MachineDescriptor::bounds`, so the config accepts only a tuning one of these tuners reads, and the mining form shows only these tuners and the fields they read.
//! The machine states the other ranges: the PSU descriptor holds the input-power range a power target may ask for, and the voltage range runs from the lowest output of the PSU to the rail ceiling of the hashboard.
//! The frequency range is the chip's own.
//! A new config starts on the `DefaultTuning` the firmware passes to `HashboardDescriptor::mining_info`.
//! At boot, a stored tuning outside the accepted ranges is clamped into them, and one that no listed tuner reads is replaced by the default tuning; the rest of the stored config is kept.
//!
//! Tests exercise the same policy and plan executor as the mining loop.

use ubos_config::{FrequencyVoltageTarget, TunerInfo, Tuning};
use ubos_core::units::{Efficiency, Frequency, Power, Voltage};
use ubos_machine::HashboardDescriptor;
use ubos_tuner::{Plan, Readings};

#[cfg(test)]
#[path = "tests/tuners.rs"]
mod tests;

/// Tuner-facing snapshot of the active frequency and voltage target.
///
/// `Copy` so the miner can pass it by value into the trait methods
/// without lifetime-managing a borrow against its own `Config`
/// subscription.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FixedTarget {
    pub(crate) frequency: Frequency,
    pub(crate) voltage: Voltage,
}

impl From<FrequencyVoltageTarget> for FixedTarget {
    fn from(target: FrequencyVoltageTarget) -> Self {
        Self {
            frequency: target.frequency,
            voltage: target.voltage,
        }
    }
}

/// Tuner-facing snapshot of the active [`ubos_config::PowerTarget`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PowerTarget {
    pub(crate) input_power: Power,
    pub(crate) efficiency: Efficiency,
}

impl From<ubos_config::PowerTarget> for PowerTarget {
    fn from(target: ubos_config::PowerTarget) -> Self {
        Self {
            input_power: target.input_power,
            efficiency: target.efficiency,
        }
    }
}

/// The tuners one machine can run.
///
/// [`Tuning`] names a kind of tuning and carries its target. Which tuner
/// serves a kind is the machine's own answer, and a machine need not
/// answer every kind, so [`select`](Self::select) may decline one.
///
/// Configuration belongs to the runner, outside the shared
/// [`Tuner`](ubos_tuner::Tuner) contract: an implementation converts the
/// configured target into its tuner's own target type. The miner reads
/// what the platform reports beyond [`Readings`] through a function the
/// firmware supplies, and passes it as `platform`.
pub trait MachineTuner<const CHAINS: usize>: Sized {
    /// What the machine's platform reports beyond [`Readings`].
    type PlatformReadings;

    /// What the set states of its tuner to a reader outside the miner,
    /// which is `()` for a set that states nothing.
    type State;

    /// The tuners [`select`](Self::select) builds, in the order the
    /// mining form shows them. The firmware passes this list to
    /// `MachineDescriptor::bounds`, and the config accepts only a [`Tuning`]
    /// that one of these tuners reads.
    const TUNERS: &'static [TunerInfo];

    /// The tuner `tuning` selects on a machine whose hashboards are
    /// `board`, or `None` when the machine has no tuner for it. Called
    /// once per bring-up cycle.
    ///
    /// An implementation answers `Some` only for a variant its
    /// [`step`](Self::step) serves. The miner cannot check that: a
    /// machine that accepts a variant it then plans nothing for mines at
    /// whatever the bring-up left, indefinitely and without a word.
    ///
    /// `board` is the only descriptor `select` receives, so a policy that
    /// needs the chip's frequency grid or the rail ceiling, as the fixed
    /// policy does, is built from it. One that names its own machine can
    /// ignore it.
    fn select(tuning: &Tuning, board: &'static HashboardDescriptor) -> Option<Self>;

    /// Plan the next move.
    ///
    /// `tuning` is read again before every step, so a new target reaches
    /// the tuner here rather than through a restart. A power target
    /// arrives scaled to the chains that are present, so an implementation
    /// plans for it as it is. The miner passes
    /// only the variant [`select`](Self::select) accepted, because it
    /// builds a new tuner when the variant changes. An implementation
    /// still answers for any variant, since this trait is public and the
    /// miner is not its only possible caller; commanding nothing is the
    /// answer for a variant it has no target in.
    fn step(
        &mut self,
        tuning: &Tuning,
        readings: &Readings<CHAINS>,
        platform: &Self::PlatformReadings,
    ) -> Plan<CHAINS>;

    /// What the tuner holds after its last step, or `None` when it has
    /// nothing to state. The miner reads it after each step.
    fn state(&self) -> Option<Self::State> {
        None
    }
}

/// The fixed and the power-ramp policy, for a machine that serves both kinds.
///
/// Each policy is a tuner set of its own that declines the other kind,
/// for a machine that serves only its kind. This set delegates to them,
/// so each policy alone decides which kind it serves.
pub enum Tuners {
    /// The policy that holds one frequency and voltage, for a
    /// [`Tuning`] with a fixed target.
    Fixed(fixed::FixedTuner),
    /// The policy that ramps the clock to an input power, for a
    /// [`Tuning`] with a power target.
    PowerRamp(power_ramp::PowerRampTuner),
}

impl<const CHAINS: usize> MachineTuner<CHAINS> for Tuners {
    type PlatformReadings = ();
    type State = ();

    const TUNERS: &'static [TunerInfo] =
        &[fixed::FixedTuner::INFO, power_ramp::PowerRampTuner::INFO];

    fn select(tuning: &Tuning, board: &'static HashboardDescriptor) -> Option<Self> {
        match tuning {
            Tuning::Fixed(_) => MachineTuner::<CHAINS>::select(tuning, board).map(Self::Fixed),
            Tuning::Power(_) => MachineTuner::<CHAINS>::select(tuning, board).map(Self::PowerRamp),
        }
    }

    fn step(&mut self, tuning: &Tuning, readings: &Readings<CHAINS>, (): &()) -> Plan<CHAINS> {
        match self {
            Self::Fixed(tuner) => tuner.step(tuning, readings, &()),
            Self::PowerRamp(tuner) => tuner.step(tuning, readings, &()),
        }
    }
}

pub mod fixed;
pub mod power_ramp;
