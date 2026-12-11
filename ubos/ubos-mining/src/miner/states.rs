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

//! The states of the miner: each is a type whose `run` does the work of the
//! state and returns the next state.

use core::mem::{Discriminant, discriminant};

use embassy_futures::join::join_array;
use embassy_futures::select::{Either3, select3};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use transitions::{State, successors};
use ubos_config::{ConfigSubscription, Tuning};
use ubos_cooling::FanDemand;
use ubos_logging::{Debug2Format, error, info, warn};

use super::BRING_UP_CYCLES;
use super::machine::Context;
use super::pool::{POOL_POLL_PERIOD, PoolWatch};
use super::temperature::{FIRST_READING_GRACE, danger_cleared, or_never, temperature_present};
use crate::control::{Message, MiningState};
use crate::tuner::MachineTuner;

/// Plans in a row that may fail before the miner treats the tuner as
/// faulted and re-runs bring-up. A plan that writes to the hardware
/// clears the count; one that writes nothing, a wait or a value already
/// held, leaves it.
pub(super) const PLAN_FAILURE_BUDGET: u8 = 3;

/// Settling time held between each reset / PSU transition during
/// the bring-up sequence.
const RESET_HOLD: Duration = Duration::from_secs(5);

/// Wait between a failed bring-up and the next attempt. Long enough
/// for the chip's rail to fully discharge and any transient cable /
/// board glitch to clear.
const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Check that this machine has a tuner for the configured tuning.
pub(super) struct Choose;

successors! { pub(super) enum ChooseNext { Missing(NoTuner), Found(Reset) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Choose
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = ChooseNext;

    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> ChooseNext {
        let tuning = context.config.get().await.miner.tuning;
        if T::select(&tuning, context.miner.board()).is_none() {
            return ChooseNext::Missing(NoTuner::missing(&tuning));
        }
        ChooseNext::Found(Reset)
    }
}

/// Put every chain in reset.
pub(super) struct Reset;

successors! { pub(super) enum ResetNext { Held(WaitForPool) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Reset
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = ResetNext;

    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> ResetNext {
        info!("mining: entering reset");
        crate::events::miner_reset();
        context.miner.hold_chains_in_reset().await;
        ResetNext::Held(WaitForPool)
    }
}

/// Hold every chain in reset until the scheduler would dispatch work.
pub(super) struct WaitForPool;

successors! { pub(super) enum WaitForPoolNext { Job(Enable) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for WaitForPool
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = WaitForPoolNext;

    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> WaitForPoolNext {
        info!("mining: waiting for a pool to hold a job");
        while !context.miner.pool_chain().work_available().await {
            Timer::after(POOL_POLL_PERIOD).await;
        }
        crate::events::pool_available();
        WaitForPoolNext::Job(Enable)
    }
}

/// Hold reset a little longer, then enable the rail.
pub(super) struct Enable;

successors! { pub(super) enum EnableNext { Enabled(ExitReset) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Enable
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = EnableNext;

    /// A failed enable is recorded and bring-up goes on, because enumeration
    /// finds a rail that did not come up.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> EnableNext {
        // Before the hold, which is longer than the fan takes to follow
        // the demand, so the fan has left its idle duty when the rail
        // comes on, whatever the enable answers.
        context.miner.cooling.set_demand(FanDemand::Normal);
        Timer::after(RESET_HOLD).await;
        info!("mining: enabling PSU");
        match context.miner.psu_handle.enable().await {
            Ok(()) => crate::events::psu_enabled(),
            Err(error) => {
                warn!("psu enable failed: {:?}", Debug2Format(&error));
                crate::events::psu_enable_failed();
            }
        }
        Timer::after(RESET_HOLD).await;
        EnableNext::Enabled(ExitReset)
    }
}

/// Release every chain from reset.
pub(super) struct ExitReset;

successors! { pub(super) enum ExitResetNext { Released(BringUp) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for ExitReset
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = ExitResetNext;

    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> ExitResetNext {
        info!("mining: exiting reset");
        for chain in context.miner.chains {
            chain.exit_reset().await;
        }
        Timer::after(RESET_HOLD).await;
        ExitResetNext::Released(BringUp)
    }
}

/// Enumerate and configure every chain.
pub(super) struct BringUp;

successors! {
    pub(super) enum BringUpNext {
        Present(AwaitTemperature),
        Retry(Recover),
        Park(Stopped),
        ChainFailed(Stopped),
    }
}

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for BringUp
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = BringUpNext;

    /// One chain's verdict is [`crate::chain::Handle::bring_up`]'s. A
    /// bring-up where no chain comes up present counts against
    /// `BRING_UP_CYCLES` whatever the config says, and a spent budget
    /// parks the machine in [`Stopped`], which waits for the start the
    /// manager sends for a Start that finds nothing stopped.
    ///
    /// A bring-up with a present chain and a failed one leads to
    /// [`Stopped`] too, unless the config allows a failed chain.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> BringUpNext {
        let miner = &mut *context.miner;
        let expected = miner.board().num_chips;
        join_array(miner.chains.map(|chain| chain.bring_up(expected))).await;
        if miner.chains.iter().any(|chain| chain.is_present()) {
            miner.empty_cycles = 0;
            // Read after the bring-up, which takes seconds, so a switch
            // the operator moved during it decides this stop.
            if !context.config.get().await.miner.allow_failed_chains
                && let Some(stopped) = miner.failed_chain_stop()
            {
                return BringUpNext::ChainFailed(stopped);
            }
            let present = miner.chains.iter().filter(|c| c.is_present()).count();
            crate::events::bring_up_completed(
                u8::try_from(present).unwrap_or(u8::MAX),
                u8::try_from(miner.chains.len()).unwrap_or(u8::MAX),
            );
            return BringUpNext::Present(AwaitTemperature);
        }
        if !miner.empty_cycle_spends_the_budget() {
            error!(
                "mining: no chain present on cycle {} of {}; cutting rail and retrying",
                miner.empty_cycles, BRING_UP_CYCLES
            );
            crate::events::bring_up_retried(miner.empty_cycles);
            return BringUpNext::Retry(Recover);
        }
        error!(
            "mining: no chain present in {} cycles; parking until start",
            BRING_UP_CYCLES
        );
        crate::events::chains_parked(BRING_UP_CYCLES);
        BringUpNext::Park(Stopped::until_start())
    }
}

/// Wait for the temperature that the cooling PID follows before any chain
/// is given work.
pub(super) struct AwaitTemperature;

successors! { pub(super) enum AwaitTemperatureNext { Read(StartWork), Missing(Stopped) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for AwaitTemperature
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = AwaitTemperatureNext;

    /// The wait stands here because the chips of a board whose chips
    /// measure the temperature answer only after [`BringUp`], and they hash
    /// only after [`StartWork`]. A missing PID temperature flag that
    /// stays set for [`FIRST_READING_GRACE`] leads to [`Stopped`], so a
    /// sensor that does not answer cannot leave the board powered with no
    /// reading.
    /// Thermal drops the dies of every chain on a rail cut, so no die
    /// from before the cut ends this wait.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> AwaitTemperatureNext {
        let thermal = context.miner.thermal;
        if with_timeout(FIRST_READING_GRACE, temperature_present(thermal))
            .await
            .is_err()
        {
            report_no_temperature();
            return AwaitTemperatureNext::Missing(Stopped::while_no_temperature());
        }
        AwaitTemperatureNext::Read(StartWork)
    }
}

/// Build the tuner, anchor the rail and start work on every present
/// chain.
pub(super) struct StartWork;

successors! {
    pub(super) enum StartWorkNext<T> { Missing(NoTuner), Failed(Recover), Started(Step<T>) }
}

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for StartWork
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = StartWorkNext<T>;

    /// The tuner is built at the end of bring-up, so a tuning that changed
    /// during bring-up to another tuner this machine has is the one that
    /// runs, without another power cycle.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> StartWorkNext<T> {
        let tuning = context.config.get().await.miner.tuning;
        let miner = &mut *context.miner;
        let Some(tuner) = T::select(&tuning, miner.board()) else {
            return StartWorkNext::Missing(NoTuner::missing(&tuning));
        };
        info!("mining: running work initialization");
        if let Err(error) = miner.start_chains().await {
            error!(
                "mining: work initialization error ({:?}); cutting rail and retrying",
                Debug2Format(&error)
            );
            crate::events::work_initialization_failed();
            return StartWorkNext::Failed(Recover);
        }
        crate::events::work_initialized();
        // Every present chain is enumerated, configured and clocked;
        // from here it only hashes. A board that addresses it
        // differently for the two moves its mode line now.
        for chain in miner.chains {
            if chain.is_present() {
                chain.enter_work_mode().await;
            }
        }
        StartWorkNext::Started(Step {
            run: Run {
                tuner,
                selected: Selected::of(&tuning),
                failures: 0,
                pool: PoolWatch::default(),
            },
        })
    }
}

/// Run one tuner step and apply its plan.
pub(super) struct Step<T> {
    pub(super) run: Run<T>,
}

successors! {
    pub(super) enum StepNext<T> {
        Superseded(Choose),
        ChainFailed(Stopped),
        Faulted(Recover),
        Applied(Settle<T>),
    }
}

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Step<T>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = StepNext<T>;

    /// A tuning that the running tuner does not serve leads to [`Choose`]
    /// before another plan, so an algorithm change takes effect when the
    /// plan before it is complete. A failed plan is planned again at the
    /// next step, from the settings the hardware confirmed.
    ///
    /// A failed chain leads to [`Stopped`] before another plan, unless the
    /// config read at this step allows one, so a switch that the operator
    /// turns off stops a machine that mines without a chain.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> StepNext<T> {
        let mut run = self.run;
        let snapshot = context.config.get().await;
        if !run.selected.serves(&snapshot.miner.tuning) {
            return StepNext::Superseded(Choose);
        }
        let miner = &mut *context.miner;
        if !snapshot.miner.allow_failed_chains
            && let Some(stopped) = miner.failed_chain_stop()
        {
            return StepNext::ChainFailed(stopped);
        }
        let readings = miner.readings(snapshot.thermal.dangerous.chip);
        let tuning = miner.scaled_tuning(snapshot.miner.tuning, &readings);
        let plan = run.tuner.step(&tuning, &readings, &(miner.read_platform)());
        match miner.apply_plan(&plan).await {
            Ok(true) => run.failures = 0,
            Ok(false) => {}
            Err(error) => {
                // The first failure of a sequence alone, because the log
                // line below holds each one and the last records a fault.
                if run.failures == 0 {
                    crate::events::tuner_plan_failed(crate::PlanFailure::from(&error));
                }
                run.failures += 1;
                warn!(
                    "mining: plan failed ({} of {}): {:?}",
                    run.failures,
                    PLAN_FAILURE_BUDGET,
                    Debug2Format(&error)
                );
                if run.failures >= PLAN_FAILURE_BUDGET {
                    crate::events::tuner_fault();
                    return StepNext::Faulted(Recover);
                }
            }
        }
        StepNext::Applied(Settle {
            run,
            until: Instant::now() + plan.delay,
        })
    }
}

/// Wait for the delay the last plan asked for.
pub(super) struct Settle<T> {
    pub(super) run: Run<T>,
    pub(super) until: Instant,
}

successors! {
    pub(super) enum SettleNext<T> {
        Elapsed(Step<T>),
        Superseded(Choose),
        PoolLost(Choose),
    }
}

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Settle<T>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = SettleNext<T>;

    /// A new target for the running tuner does not end the wait; it
    /// reaches the tuner at the next step.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> SettleNext<T> {
        let Self { mut run, until } = self;
        match select3(
            Timer::at(until),
            run.selected.superseded(context.config),
            run.pool.lost(context.miner.pool_chain()),
        )
        .await
        {
            Either3::First(()) => SettleNext::Elapsed(Step { run }),
            Either3::Second(()) => SettleNext::Superseded(Choose),
            Either3::Third(()) => {
                warn!("mining: no pool has held a job for the grace period; cutting rail");
                crate::events::pool_lost();
                SettleNext::PoolLost(Choose)
            }
        }
    }
}

/// Hold the rail off before the next bring-up.
pub(super) struct Recover;

successors! { pub(super) enum RecoverNext { Retry(Choose) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Recover
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = RecoverNext;

    async fn run(self, _context: &mut Context<'_, T, P, CHAINS>) -> RecoverNext {
        Timer::after(RETRY_DELAY).await;
        RecoverNext::Retry(Choose)
    }
}

/// Hold the rail off until the tuning variant changes, because this machine
/// has no tuner for the configured tuning.
pub(super) struct NoTuner {
    /// The tuning variant that has no tuner here.
    selected: Selected,
}

impl NoTuner {
    fn missing(tuning: &Tuning) -> Self {
        crate::events::tuner_unavailable();
        Self {
            selected: Selected::of(tuning),
        }
    }
}

successors! { pub(super) enum NoTunerNext { Configured(Choose) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for NoTuner
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = NoTunerNext;

    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> NoTunerNext {
        self.selected.superseded(context.config).await;
        NoTunerNext::Configured(Choose)
    }
}

/// Hold the rail off until nothing holds the machine: a start, after a
/// stop from the manager, after a park or after a failed chain, a clear
/// dangerous temperature flag, and after a stop for a missing temperature
/// a clear missing PID temperature flag or a start.
pub(super) struct Stopped {
    holds: Holds,
}

/// What holds the machine with the rail off. The dangerous temperature
/// flag is read where thermal keeps it, so the manager cannot start a
/// machine that the flag holds.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Holds {
    /// The manager owes a start.
    start: bool,
    /// The missing PID temperature flag holds the machine. Only a stop
    /// for that flag waits for it, because on a board whose chips measure
    /// the temperature the flag is set whenever the rail is off. Such a
    /// board gets no reading while it is stopped, so a start ends this
    /// hold too.
    temperature: bool,
    /// A failed chain stopped the machine. Only a start ends this hold,
    /// because a bring-up that the machine repeats by itself finds the
    /// same chain.
    chain: bool,
}

impl Holds {
    const NONE: Self = Self {
        start: false,
        temperature: false,
        chain: false,
    };

    /// The lifecycle status of a machine that these hold.
    const fn mining_state(self) -> MiningState {
        if self.temperature {
            return MiningState::NoTemperature;
        }
        if self.chain {
            return MiningState::ChainFailed;
        }
        MiningState::Stopped
    }
}

impl Stopped {
    /// The state after a stop from the manager or after a park.
    pub(super) const fn until_start() -> Self {
        Self {
            holds: Holds {
                start: true,
                ..Holds::NONE
            },
        }
    }

    /// The state after a chain failed and the config allows none.
    /// `Miner::failed_chain_stop` builds it and reports it.
    pub(super) const fn while_chain_failed() -> Self {
        Self {
            holds: Holds {
                chain: true,
                ..Holds::NONE
            },
        }
    }

    /// The state after the dangerous temperature flag was set, with no
    /// stop from the manager.
    pub(super) const fn while_dangerous() -> Self {
        Self { holds: Holds::NONE }
    }

    /// The state after the temperature that the cooling PID follows was
    /// lost during a run or did not arrive before one. The transition
    /// that leads here reports it with [`report_no_temperature`].
    pub(super) const fn while_no_temperature() -> Self {
        Self {
            holds: Holds {
                temperature: true,
                ..Holds::NONE
            },
        }
    }

    /// The lifecycle status of this stop.
    pub(super) const fn mining_state(&self) -> MiningState {
        self.holds.mining_state()
    }
}

/// Report the stop for a missing temperature, on the transition into it.
pub(super) fn report_no_temperature() {
    error!("mining: no temperature reading; rail cut");
    crate::events::temperature_unreadable();
}

successors! { pub(super) enum StoppedNext { Start(Choose) } }

impl<T, P, const CHAINS: usize> State<Context<'_, T, P, CHAINS>> for Stopped
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    type Next = StoppedNext;

    /// A started machine has been asked for the whole budget of empty
    /// bring-up cycles again, so the count starts from zero.
    async fn run(self, context: &mut Context<'_, T, P, CHAINS>) -> StoppedNext {
        info!("mining: rail down; awaiting start");
        let thermal = context.miner.thermal;
        let mut holds = self.holds;
        while holds != Holds::NONE || thermal.is_dangerous() {
            let reported = holds.mining_state();
            match select3(
                context.miner.mining.next_message(),
                or_never(thermal.is_dangerous().then(|| danger_cleared(thermal))),
                or_never(holds.temperature.then(|| temperature_present(thermal))),
            )
            .await
            {
                Either3::First(Message::Stop) => holds.start = true,
                Either3::First(Message::Start) => holds = Holds::NONE,
                Either3::Second(()) => {}
                Either3::Third(()) => holds.temperature = false,
            }
            // The status follows what still holds the machine.
            let state = holds.mining_state();
            let held = holds != Holds::NONE || thermal.is_dangerous();
            if held && state != reported {
                context.miner.mining.publish_state(state).await;
            }
        }
        info!("mining: started; restarting bring-up");
        context.miner.empty_cycles = 0;
        StoppedNext::Start(Choose)
    }
}

/// What a mining run carries from step to step. [`StartWork`] builds it,
/// and the run ends when it is dropped.
pub(super) struct Run<T> {
    pub(super) tuner: T,
    /// The tuning variant `tuner` was built from.
    pub(super) selected: Selected,
    pub(super) failures: u8,
    pub(super) pool: PoolWatch,
}

/// A tuning variant, which stands for the tuner built from it. A new
/// target within the variant reaches the running tuner at its next step,
/// and another variant needs another tuner.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Selected(Discriminant<Tuning>);

impl Selected {
    pub(super) fn of(tuning: &Tuning) -> Self {
        Self(discriminant(tuning))
    }

    fn serves(self, tuning: &Tuning) -> bool {
        self == Self::of(tuning)
    }

    async fn superseded(self, subscription: &mut ConfigSubscription) {
        while self.serves(&subscription.changed().await.miner.tuning) {}
    }
}
