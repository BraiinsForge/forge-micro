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

//! Multi-chain mining lifecycle and execution of synchronous tuner plans.
//!
//! Bring-up holds the chains in reset with the rail off until the
//! scheduler would dispatch work, then configures every chain concurrently
//! and parks absent or faulted connectors.
//!
//! The miner applies bounded policy plans in decrease, rail, increase order.
//! Live targets take effect at the next step. A power target reaches a
//! tuner scaled to the chains that are present. A shutdown or a stop allows the current
//! plan a bounded wait, then cuts the rail without a shutdown ramp.
//!
//! # Mining state machine
//!
//! One `Miner` owns the PSU rail and every chain of the machine.
//! [`Miner::run`] is a state machine on the `transitions` crate: each state
//! is a type whose `run` does its work and returns the next state, and
//! `Miner::advance` runs one state at a time under the machine's only select.
//!
//! The rustdoc of this crate holds the rules of the machine.
//! Each rule is on the item that implements it.
//! The files are in `src/`:
//!
//! | Rule | Item | File |
//! |------|------|------|
//! | The order of the states | `MinerState` | `miner/machine.rs` |
//! | The work of one state and the states that follow it | The type of the state and its `successors!` list | `miner/states.rs` |
//! | How SHUTDOWN and STOP interrupt a state | `Miner::race` | `miner/machine.rs` |
//! | The grace that an interrupted plan gets | `INTERRUPT_TIMEOUT` | `miner/machine.rs` |
//! | The transitions that cut the rail | `MinerState::powers_rail` and `MinerState::cuts_rail_on_entry` | `miner/machine.rs` |
//! | The lifecycle status that the API reads | `MinerState::mining_state` | `miner/machine.rs` |
//! | What ends a stop | `Stopped` | `miner/states.rs` |
//! | The stop for a failed chain | `BringUp` and `Step` | `miner/states.rs` |
//! | The budget of failed plans | `PLAN_FAILURE_BUDGET` | `miner/states.rs` |
//! | The budget of bring-up cycles that find no chain | `BRING_UP_CYCLES` | `miner.rs` |
//! | The loss of the pool | `PoolWatch` | `miner/pool.rs` |
//! | The stop for a missing temperature | The module doc | `miner/temperature.rs` |
//!
//! # Stop/start edges via `ubos-manager`
//!
//! `ubos_manager::run_manager` is the only caller of `MiningHandle::stop`
//! and `MiningHandle::start`. The crate docs of `ubos-manager` hold the
//! stop contract: the messages, the reason that each message asserts, and
//! the edges that stop and start mining.
//!
//! `ubos-thermal` sends no message to the manager. `ubos-mining` stops by
//! itself on the dangerous temperature flag of `ubos-thermal`, and on its
//! missing control temperature flag. The manager cannot start a machine that
//! the overheat stop holds, and its start ends the missing temperature
//! stop. See "The overheat stop" in `docs/MINING.md` and "The missing
//! temperature stop" below.
//!
//! The mining command channel carries `Message::Stop` and `Message::Start`.
//! The active miner ignores redundant Start messages.
//! After Stop, the miner waits for Start or `Handle::shutdown`, and for the
//! dangerous temperature flag to clear if it is set.
//! A Start queued after Stop remains available to that wait.
//!
//! Frequency, voltage, and algorithm edits do not travel the command channel.
//! `Miner::run` subscribes to the configuration handle that it receives.
//! The miner reads the latest frequency and voltage target before each policy step.
//! These edits do not restart mining or interrupt initialization.
//! The rustdoc of `StartWork` and of `Step` says when an algorithm change takes effect.
//! Other configuration changes do not restart mining.
//!
//! ## The pool gate
//!
//! Pool reachability is not a stop reason. The miner gates itself: at
//! boot and after every rail cut it holds the chains in reset with the
//! rail off and publishes `MiningState::WaitingForPool` until the
//! scheduler would dispatch work. Availability comes from the work cells
//! of the `AsicSession`, as in `docs/MULTIPOOL_DESIGN.md`: a torn-down
//! session clears its cell. The miner asks the chain 0 serial actor,
//! which owns the receivers and the scheduler; the question touches no
//! chip. It asks the scheduler because only the scheduler knows which
//! slots it serves: a job in the fee slot alone is not dispatchable, so
//! it neither starts the miner nor keeps it running. While mining, a run
//! in which the scheduler would dispatch nothing for `POOL_LOSS_GRACE`
//! cuts the rail and returns to the wait, so a pool outage shorter than
//! the grace is only a dispatch gap.
//!
//! ## The missing temperature stop
//!
//! `ubos-thermal` publishes the missing control temperature flag. What sets
//! the flag and what clears it is the module doc of
//! `ubos/ubos-thermal/src/missing.rs`. The flag is no fault by itself,
//! and `ubos-mining` decides when it is one. The miner then stops with the
//! rail off and reports `MiningState::NoTemperature`.
//!
//! The rustdoc of each crate holds its part of the rules:
//!
//! | Rule | Item | File |
//! |------|------|------|
//! | When the miner watches the flag, how long it waits and what it does | The module doc | `ubos/ubos-mining/src/miner/temperature.rs` |
//! | The dies that thermal drops on a rail cut | `Handle::forget_chains` | `ubos/ubos-thermal/src/handle.rs` |
//! | What the fan does without a control temperature | `NoMeasurement` | `ubos/ubos-cooling/src/machine.rs` |
//! | What the fan does while the stop holds the rail off | `Hold`, `Idle` | `ubos/ubos-cooling/src/machine.rs` |
//! | How the fan learns that the rail is off | `Handle::is_rail_cut` | `ubos/ubos-psu/src/supply.rs` |
//!
//! A board whose chips measure the temperature has no reading while its
//! rail is off, so its stop does not end by itself. Every start that the
//! manager sends to the miner ends it, whatever made the manager send
//! one. The operator asks for one with
//! `POST /api/system/thermal/clear`: the API calls
//! `Handle::acknowledge()` and then sends `Start` to the manager. The
//! acknowledge does not move the missing flag.
//!
//! The manager holds no stop reason for this stop. The API reports it as
//! `temperatureUnreadable` while the miner reports `NoTemperature`, behind
//! `dangerousTemperature` and in front of every reason of the manager. A
//! bare `POST /api/system/start` during the stop is refused with 409, as
//! during the overheat stop, which `docs/MINING.md` holds.
//!
//! ## The failed chain stop
//!
//! A chain of the machine fails when the bring-up does not find it
//! present. An empty connector is a failed chain too, because it answers
//! with zero chips as a dead hashboard does.
//!
//! `ubos-mining` then cuts the rail, stops, and reports
//! `MiningState::ChainFailed`. It records the event `chain_failed` for
//! each failed chain. The `ChainFailure` in the snapshot of the chain
//! holds the cause.
//!
//! The rustdoc of this crate holds the rules, in `src/`:
//!
//! | Rule | Item | File |
//! |------|------|------|
//! | Which chain is a failed chain | `chain::Handle::has_failed` | `chain/handle.rs` |
//! | What the miner does after a bring-up | `BringUp` | `miner/states.rs` |
//! | What the miner does when the config changes during a run | `Step` | `miner/states.rs` |
//! | What ends the stop | `Stopped::while_chain_failed` | `miner/states.rs` |
//!
//! The stop does not end by itself. A start from the manager ends it,
//! and the miner then starts a new bring-up. The manager sends that start
//! for `POST /api/system/start` from the operator. It also sends one when
//! its last stop reason clears, for example after a firmware update that
//! did not complete. The manager holds no stop reason for this stop. The
//! API reports it as `chainFailed`, behind `dangerousTemperature` and in
//! front of `UserRequest`. Each other reason of the manager is reported in
//! front of it, because a start does not end that reason.
//!
//! The stop reads only the result of the bring-up. A serial line that
//! reports its end gets no stop of its own, and that is a decision. The
//! serial port of a board has no end: a hashboard that fails during a run
//! becomes silent, and the firmware cannot tell a lost line from a dead
//! hashboard. A stop for the end of a line would thus run on no board.
//! The task of the chain still records `ChainFailure::LineLost` in the
//! snapshot of the chain, and the miner does not read it.
//!
//! A bring-up that finds no chain is a different case. It keeps the
//! budget of `BRING_UP_CYCLES` and then parks the machine, so a machine
//! with one chain behaves the same with the stop and without it.
//!
//! The config field `miner.allow_failed_chains` turns the stop off for a
//! chain that the bring-up did not find present. The machine then mines
//! with the chains that are present. The field is off in a new config and
//! in a stored config that converts up. The miner reads the field after
//! each bring-up and at each step of the tuner. It does not read the
//! field while it is stopped, so a stop that already holds the machine
//! still needs a start.
//!
//! A machine that mines with that field on plans for a scaled power
//! target: before a policy reads a power target, the miner scales the
//! target to the chains that are present, in `Miner::scaled_tuning`.
//! A machine with 2 of 3 chains thus plans for two thirds of the configured input power.
//! [`crate::Handle::power_target`] gives the scaled target to the API.
//! When the scaled target is less than the lowest input power that the
//! configuration accepts, the tuner records `tuner_power_limit_exceeded`,
//! and the run stays at the lowest frequency until the next bring-up.

mod error;
mod machine;
mod pool;
mod states;
mod temperature;

#[cfg(test)]
#[path = "tests/miner.rs"]
mod tests;

use core::cmp::Ordering;

use crate::stats::ChainPresence;
use embassy_futures::join::join_array;
use embassy_time::{Duration, Instant, with_timeout};
use ubos_config::{PowerTarget, Tuning};
use ubos_core::units::{Frequency, Power, Temperature, Voltage};
use ubos_logging::{Debug2Format, error, warn};
use ubos_machine::{HashboardDescriptor, MachineDescriptor};
use ubos_metrics::metric;
use ubos_metrics::value::Count;
use ubos_psu::{Error as PsuError, Handle as PsuHandle, PsuFailure};
use ubos_tuner::{ChainReadings, Plan, Readings};

use crate::chain;
use crate::control::{CHAINS_WATCH, Runner};

use crate::tuner::MachineTuner;

pub use error::{MinerError, PlanFailure};

/// Bring-up cycles the machine spends while no chain comes up
/// present, before it parks instead of cutting the rail again. It is the
/// outer budget over each cycle's own `ENUMERATE_ATTEMPTS`: it buys the
/// rail cut a chain-level retry cannot perform, and bounds it, because a
/// machine with nothing behind its connectors would otherwise cycle the
/// rail for as long as it is powered.
const BRING_UP_CYCLES: u8 = 3;

/// How long the miner waits for a chain to enter reset. A chain whose
/// task is parked for a flash write, busy in a command or ended answers
/// late or never, and the miner must go on without it.
const ENTER_RESET_TIMEOUT: Duration = Duration::from_secs(1);

/// The handles of the other subsystems that the miner commands or reads.
/// A board fills it once and gives it to the miner task, so the task
/// takes one argument for them.
#[derive(Clone, Copy)]
pub struct Subsystems {
    /// The PSU, whose rail the miner cuts and restores.
    pub psu: PsuHandle,
    /// The thermal task, whose danger and sensor state gate the work loop.
    pub thermal: ubos_thermal::Handle,
    /// The config task, whose tuning the miner follows.
    pub config: ubos_config::Handle,
}

/// The ASIC mining state machine driving the injected chip driver. `T`
/// is the machine's tuner set, and `P` the PSU family of its descriptor.
pub struct Miner<T, P, const CHAINS: usize>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    psu_handle: PsuHandle,
    /// The machine this miner drives. Its hashboard gives the chip facts
    /// that drive the tuner.
    machine: &'static MachineDescriptor<P>,
    chains: [&'static chain::Handle; CHAINS],
    /// Readings only this board's platform has. Read once per step and
    /// passed to the tuner.
    read_platform: fn() -> T::PlatformReadings,
    /// Where the board takes the state of the tuner. Called after each
    /// step, and with `None` at each cut of the rail, which ends a run.
    publish_tuner: fn(Option<T::State>),
    /// The mining handle the API reads; the miner publishes its lifecycle
    /// status and reads stop and start through it.
    mining: Runner,
    /// Where the miner reads the two temperature flags.
    thermal: ubos_thermal::Handle,
    /// Bring-up cycles that found no chain since the last one that did.
    /// Counts toward `BRING_UP_CYCLES`, and is cleared by every cycle
    /// that brings a chain up and by every start.
    empty_cycles: u8,
    /// The present chains the power target was last scaled to. It
    /// outlives a run, so the event of a change is recorded once and not
    /// at every start.
    scaled_to_chains: usize,
}

impl<T, P, const CHAINS: usize> Miner<T, P, CHAINS>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    /// Construct a `Miner` from the handles of the other subsystems, the
    /// descriptor of the machine, the handle of each chain of the
    /// machine, in chain order, the function that reads
    /// what the platform reports beyond the common readings, and the
    /// function that takes the state of the tuner.
    ///
    /// # Panics
    ///
    /// Panics if `machine` has a chain count other than `CHAINS`, or if
    /// a `chain::Handle` declares an index other than its position
    /// in `chains`, or a chain count other than `CHAINS`: an actor that
    /// counts the machine's chains differently partitions the version
    /// mask differently, and two chains would hash the same headers.
    /// Both fire in a release build, because a machine that is wired
    /// wrong must not mine. `CHAINS` above `crate::stats::MAX_CHAINS`,
    /// which a [`crate::stats::Chains`] snapshot has no slot for, fails
    /// to compile.
    pub fn new(
        subsystems: Subsystems,
        machine: &'static MachineDescriptor<P>,
        chains: [&'static chain::Handle; CHAINS],
        read_platform: fn() -> T::PlatformReadings,
        publish_tuner: fn(Option<T::State>),
        mining: Runner,
    ) -> Self {
        const {
            assert!(
                CHAINS <= crate::stats::MAX_CHAINS,
                "the machine has more chains than MAX_CHAINS"
            );
        }
        assert_eq!(
            machine.num_chains, CHAINS,
            "BUG: the miner is built for another number of chains than the machine has"
        );
        for (position, chain) in chains.iter().enumerate() {
            assert_eq!(
                chain.index().slot(),
                position,
                "BUG: chain {position} wired to a handle that declares another index"
            );
            assert_eq!(
                chain.chains(),
                CHAINS,
                "BUG: chain {position} wired to a handle that counts another number of chains"
            );
        }
        let miner = Self {
            psu_handle: subsystems.psu,
            machine,
            chains,
            read_platform,
            publish_tuner,
            mining,
            thermal: subsystems.thermal,
            empty_cycles: 0,
            scaled_to_chains: CHAINS,
        };
        // A chain refreshes its entry only after this call published
        // it.
        miner.publish_chains();
        miner
    }

    /// Send the accounting of every chain of the machine to the readers
    /// of [`crate::Handle::chains`], in chain order.
    fn publish_chains(&self) {
        let chains = self.chains.iter().map(|chain| chain.snapshot());
        CHAINS_WATCH.sender().send(chains.collect());
    }

    /// Publish the counts of hashboards, chips and voltage domains the
    /// machine is built with. One descriptor describes every chain, so the
    /// series carry no `hashboard` label.
    async fn publish_machine_facts(&self) {
        let board = self.board();
        metric!("chips_expected", Count(u64::from(board.num_chips)))
            .constant()
            .push()
            .await;
        metric!(
            "voltage_domains",
            Count(u64::from(board.num_voltage_domains))
        )
        .constant()
        .push()
        .await;
        metric!("hashboards", Count(self.machine.num_chains as u64))
            .constant()
            .push()
            .await;
    }

    /// The hashboard that every chain of the machine carries.
    fn board(&self) -> &'static HashboardDescriptor {
        &self.machine.hashboard
    }

    /// Count one bring-up cycle that brought no chain up, and report
    /// whether that spends `BRING_UP_CYCLES`.
    ///
    /// Free of I/O, so the budget is testable without the bring-up around it.
    fn empty_cycle_spends_the_budget(&mut self) -> bool {
        self.empty_cycles = self.empty_cycles.saturating_add(1);
        self.empty_cycles >= BRING_UP_CYCLES
    }

    /// The actor that answers pool questions for the machine. Every
    /// chain shares one session, so chain 0 speaks for all of them, and
    /// the question touches no chip, so its own presence does not matter.
    fn pool_chain(&self) -> &'static chain::Handle {
        self.chains[0]
    }

    /// Ask every chain to enter reset, and wait [`ENTER_RESET_TIMEOUT`]
    /// for each. The task of a chain owns its reset pin, so a chain that
    /// does not answer is logged and left as it is.
    async fn hold_chains_in_reset(&self) {
        join_array(self.chains.map(|chain| async move {
            if with_timeout(ENTER_RESET_TIMEOUT, chain.enter_reset())
                .await
                .is_err()
            {
                warn!(
                    "mining: chain {} did not enter reset in time",
                    chain.index()
                );
            }
        }))
        .await;
    }

    /// Put every chain in reset, drop the rail and let the fan idle.
    ///
    /// The order matters. Reset is asserted before the rail goes, so the
    /// chips are held rather than losing power mid-transaction. The task
    /// of a chain owns its reset pin, so the cut waits
    /// [`ENTER_RESET_TIMEOUT`] for each chain and then drops the rail. A
    /// chain that is parked or busy in a long command misses that time,
    /// and its chips then lose power out of reset: a rail that stays on
    /// is the worse fault, so the cut is late by that time at most. A
    /// failure to disable the PSU is logged; the chips remain in reset.
    ///
    /// A chain that was present is recorded as `Unknown` here: its
    /// enumeration is void once the reset is asserted, and the next
    /// bring-up decides it again. An absent or faulted chain keeps its
    /// verdict, so a parked connector still reads as parked while the
    /// machine is down. The store is a direct write rather than a
    /// command of the chain, so it holds for a chain that did not answer.
    ///
    /// Thermal is told last, so no die from before the cut stays in the
    /// chip temperature or in the peak of a chain.
    async fn cut_rail(&mut self) {
        self.hold_chains_in_reset().await;
        for chain in &self.chains {
            if chain.is_present() {
                chain.stats().set_presence(ChainPresence::Unknown);
            }
            chain.refresh();
        }
        match self.psu_handle.disable().await {
            Ok(()) => {}
            // A failed init has its own event, so each cut after it is
            // logged alone.
            Err(error @ PsuError::InitFailed(_)) => {
                warn!("psu disable failed: {:?}", Debug2Format(&error));
            }
            Err(error) => crate::events::psu_disable_failed(PsuFailure::from(&error)),
        }
        // The state of the tuner ends with the power target and no await
        // stands between them, so a reader on this executor never has one
        // without the other.
        (self.publish_tuner)(None);
        // After the cut, because a push waits for room in the metrics
        // channel.
        self.mining.publish_no_power_target().await;
        for chain in &self.chains {
            chain.publish_presence().await;
        }
        self.thermal.forget_chains();
    }

    /// The stop for a failed chain, or `None` when no chain failed. It
    /// records an event for each chain that failed, so the transition
    /// that takes the stop needs no report of its own.
    fn failed_chain_stop(&self) -> Option<states::Stopped> {
        let mut any = false;
        for chain in self.chains.iter().filter(|chain| chain.has_failed()) {
            let index = chain.index().0;
            error!("mining: chain {} failed; rail cut until start", index);
            crate::events::chain_failed(index);
            any = true;
        }
        any.then(states::Stopped::while_chain_failed)
    }

    /// Set the open-core rail and start work only on configured chains.
    async fn start_chains(&self) -> Result<(), MinerError> {
        const WORK_PERIOD: Duration = Duration::from_secs(1);
        self.psu_handle
            .set_voltage(self.board().max_rail_voltage())
            .await
            .map_err(|error| MinerError::Psu(PsuFailure::from(&error)))?;
        for chain in self.chains.iter().filter(|chain| chain.is_present()) {
            chain.start_sending_work(WORK_PERIOD).await?;
        }
        Ok(())
    }

    /// Collect each present chain's accounting, the PSU's confirmed voltage,
    /// and `dangerous_chip_temp`: the configured die temperature at which
    /// mining stops.
    ///
    /// The setpoint is present by construction. `start_chains` commands
    /// the open-core rail and [`states::StartWork`] leads to
    /// [`states::Step`] only after that command succeeded, and the PSU task
    /// records the voltage a successful command set before it answers.
    fn readings(&self, dangerous_chip_temp: Option<Temperature>) -> Readings<CHAINS> {
        Readings {
            now: Instant::now(),
            voltage: self
                .psu_handle
                .commanded_voltage()
                .expect("BUG: tuning starts only after a successful PSU voltage command"),
            psu: self.psu_handle.current(),
            dangerous_chip_temp,
            chains: self.chains.each_ref().map(|chain| {
                chain.is_present().then(|| ChainReadings {
                    chips: chain.stats().chips(),
                    frequency: chain.stats().frequency(),
                    hottest: self.thermal.chains().hottest(chain.index()),
                    hashrate: chain.stats().hashrate(),
                })
            }),
        }
    }

    /// How many chains of `readings` are present.
    fn present_chains(readings: &Readings<CHAINS>) -> usize {
        readings.chains.iter().flatten().count()
    }

    /// How many chains make the machine whole.
    fn expected_chains(&self) -> usize {
        self.machine.num_chains
    }

    /// `power` scaled to `present` of the expected chains, rounded down.
    ///
    /// A power target is for the whole machine, so a machine with fewer
    /// chains takes this share of it and no chain runs above its part.
    fn scale_power_to_chains(&self, power: Power, present: usize) -> Power {
        let expected = u64::try_from(self.expected_chains()).unwrap_or(u64::MAX);
        let present = u64::try_from(present).unwrap_or(u64::MAX);
        (u64::from(power.mw()) * present)
            .checked_div(expected)
            .and_then(|mw| u32::try_from(mw).ok())
            .map_or(power, Power::from_mw)
    }

    /// The tuning a tuner plans for: a power target scaled to the chains
    /// that `readings` holds, and any other tuning as it is.
    ///
    /// The scale takes the whole input power, and the power of the fans
    /// and the controller does not fall with the chains, so the chains
    /// get less than their share and never more.
    ///
    /// The scaled target has no floor. It can fall below the input power
    /// range that the config accepts, and the chains that stay can then
    /// sit at the lowest clock. That is the intended cost: a machine with
    /// a chain absent runs low rather than load a chain above its part.
    fn scaled_tuning(&mut self, tuning: Tuning, readings: &Readings<CHAINS>) -> Tuning {
        let Tuning::Power(target) = tuning else {
            return tuning;
        };
        let present = Self::present_chains(readings);
        if present != self.scaled_to_chains {
            self.scaled_to_chains = present;
            crate::events::tuner_power_target_scaled(
                u8::try_from(present).unwrap_or(u8::MAX),
                u8::try_from(self.expected_chains()).unwrap_or(u8::MAX),
            );
        }
        let input_power = self.scale_power_to_chains(target.input_power, present);
        self.mining.publish_power_target(input_power);
        Tuning::Power(PowerTarget {
            input_power,
            ..target
        })
    }

    /// Decreasing clocks precede the shared voltage change; increasing clocks follow it.
    ///
    /// Reports whether any command reached the hardware. A frequency for a
    /// connector with no chain, or a value the chain or the PSU already
    /// holds, is not a write.
    async fn apply_plan(&self, plan: &Plan<CHAINS>) -> Result<bool, MinerError> {
        let mut decreases = [None; CHAINS];
        let mut increases = [None; CHAINS];
        for (index, chain) in self.chains.iter().enumerate() {
            if !chain.is_present() {
                continue;
            }
            let Some(next) = plan.frequencies[index] else {
                continue;
            };
            let range = self.board().chip.frequency_range;
            let next = next.clamp(range.min(), range.max());
            match next.cmp(&chain.stats().frequency()) {
                Ordering::Less => decreases[index] = Some(next),
                Ordering::Greater => increases[index] = Some(next),
                Ordering::Equal => {}
            }
        }

        let slowed = self.set_frequencies(decreases).await?;
        // Only the ceiling is clamped here: it is board policy that can sit
        // above the PSU's own range, so nothing below needs to refuse it.
        // The floor is the PSU's, which returns `Error::OutOfRange` for a
        // rail under its range rather than reaching the hardware.
        let rail = self
            .set_voltage_if_different(
                plan.rail
                    .map(|rail| rail.min(self.board().max_rail_voltage())),
            )
            .await?;
        let quickened = self.set_frequencies(increases).await?;
        Ok(slowed || rail || quickened)
    }

    /// Reports whether any chain was written.
    async fn set_frequencies(
        &self,
        frequencies: [Option<Frequency>; CHAINS],
    ) -> Result<bool, MinerError> {
        let mut written = false;
        for (chain, next) in self.chains.iter().zip(frequencies) {
            if let Some(next) = next {
                chain.set_frequency(next).await?;
                written = true;
            }
        }
        Ok(written)
    }

    /// Reports whether the rail was written.
    async fn set_voltage_if_different(&self, voltage: Option<Voltage>) -> Result<bool, MinerError> {
        let Some(voltage) =
            voltage.filter(|next| Some(*next) != self.psu_handle.commanded_voltage())
        else {
            return Ok(false);
        };
        self.psu_handle
            .set_voltage(voltage)
            .await
            .map_err(|error| MinerError::Psu(PsuFailure::from(&error)))?;
        Ok(true)
    }
}
/// Task shell that runs the [`Miner`], over the board's types, because a
/// task cannot be generic.
///
/// [`Miner::run`] returns only when [`Handle::shutdown`](crate::Handle::shutdown) fires, which on bare
/// metal never happens. The shell parks afterwards for the same reason
/// `ubos_mining::chain_task` does.
///
/// The first argument is the machine descriptor. A board that knows its
/// machine only after boot writes `machine: <Psu>` there instead, and its
/// task then takes the descriptor as its last spawn argument.
///
/// The fourth and the fifth argument are the two functions of the tuner
/// set that the docs of [`tuner`](crate::tuner) name. The `machine:` form
/// takes neither.
#[macro_export]
macro_rules! miner_task {
    (@task $machine:expr, $chains:expr, $tuner:ty, $platform:expr, $publish:expr, $($spawned:tt)*) => {
        #[embassy_executor::task]
        pub async fn miner_task(
            chains: [&'static ubos_mining::chain::Handle; $chains],
            mining: ubos_mining::Runner,
            subsystems: ubos_mining::Subsystems,
            $($spawned)*
        ) -> ! {
            /// Park interval after the state machine returns.
            const PARK_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(60);

            let mut miner = ubos_mining::Miner::<$tuner, _, { $chains }>::new(
                subsystems, $machine, chains, $platform, $publish, mining,
            );
            miner.run(subsystems.config).await;
            defmt::info!("ubos-mining miner exited");
            loop {
                embassy_time::Timer::after(PARK_INTERVAL).await;
            }
        }
    };
    (machine: $psu:ty, $chains:expr, $tuner:ty) => {
        ubos_mining::miner_task!(
            @task machine, $chains, $tuner, || (), |_| (),
            machine: &'static ubos_machine::MachineDescriptor<$psu>,
        );
    };
    ($machine:expr, $chains:expr, $tuner:ty) => {
        ubos_mining::miner_task!($machine, $chains, $tuner, || ());
    };
    ($machine:expr, $chains:expr, $tuner:ty, $platform:expr) => {
        ubos_mining::miner_task!($machine, $chains, $tuner, $platform, |_| ());
    };
    ($machine:expr, $chains:expr, $tuner:ty, $platform:expr, $publish:expr) => {
        ubos_mining::miner_task!(@task $machine, $chains, $tuner, $platform, $publish,);
    };
}
