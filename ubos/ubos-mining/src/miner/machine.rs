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

//! The state machine of the miner: the sum type over its states, the
//! context they run against, and the one select that runs them.

use core::future::{Future, poll_fn};
use core::pin::pin;
use core::task::Poll;

use embassy_futures::select::{Either3, select3};
use embassy_time::{Duration, with_timeout};
use transitions::{Lift, Machine, machine, successors};
use ubos_config::ConfigSubscription;
use ubos_logging::{info, warn};

use super::Miner;
use super::states::{
    AwaitTemperature, BringUp, Choose, Enable, ExitReset, NoTuner, Recover, Reset, Settle,
    StartWork, Step, Stopped, WaitForPool, report_no_temperature,
};
use super::temperature::{LONGEST_PARK_HOLD, danger_raised, or_never, temperature_lost};
use crate::control::MiningState;
use crate::tuner::MachineTuner;

/// How long an interrupted hardware plan has to finish before the miner
/// drops it and asks for the rail cut. The PSU task then gives a call
/// still on the bus its own `COMMAND_GRACE` before it starts the cut.
pub(super) const INTERRUPT_TIMEOUT: Duration = Duration::from_millis(100);

impl<T, P, const CHAINS: usize> Miner<T, P, CHAINS>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    /// Drive the mining state machine from `Choose` until
    /// [`Handle::shutdown`](crate::Handle::shutdown) fires, which on bare metal is
    /// never. The cut before the first state means each board begins
    /// bring-up from a known-off supply, whatever the previous boot left
    /// it in.
    pub async fn run(&mut self, config: ubos_config::Handle) {
        self.publish_machine_facts().await;
        let mut subscription = config.subscribe();
        // This task is spawned before the configuration task, and the
        // first state reads the tuning through this subscription, so it
        // waits for the first published config.
        subscription.changed().await;
        self.cut_rail().await;
        let mut state = MinerState::Choose(Choose);
        self.mining.publish_state(state.mining_state()).await;
        while let Some(next) = self.advance(state, &mut subscription).await {
            state = next;
        }
    }

    /// Run `state` to its transition and return the next state, or `None`
    /// when [`Handle::shutdown`](crate::Handle::shutdown) ends the machine. The
    /// race runs first and the cut and the status publication follow it,
    /// so nothing cancels the cut halfway.
    pub(super) async fn advance(
        &mut self,
        state: MinerState<T>,
        config: &mut ConfigSubscription,
    ) -> Option<MinerState<T>> {
        let powered = state.powers_rail();
        let status = state.mining_state();
        let next = self.race(state, config).await;
        let next_powered = next.as_ref().is_some_and(MinerState::powers_rail);
        let cuts_on_entry = next.as_ref().is_some_and(MinerState::cuts_rail_on_entry);
        if (powered && !next_powered) || cuts_on_entry {
            self.cut_rail().await;
        }
        let next_status = next
            .as_ref()
            .map_or(MiningState::Stopped, MinerState::mining_state);
        if next_status != status {
            self.mining.publish_state(next_status).await;
        }
        next
    }

    /// Run `state` against SHUTDOWN and STOP, and return the next state, or
    /// `None` when SHUTDOWN wins. A STOP is a message from the manager, the
    /// dangerous temperature flag, or, in the states that
    /// [`MinerState::watches_temperature`] names, the missing control
    /// temperature flag.
    ///
    /// This is the only select of the machine. SHUTDOWN and STOP are read here
    /// for every state, and the state's own work decides every other
    /// transition. SHUTDOWN wins over a STOP that is ready at the same time.
    /// [`Stopped`] waits for the start itself, so no message is read here
    /// while the machine is stopped.
    ///
    /// A SHUTDOWN or STOP that arrives while [`Step`] waits on the hardware
    /// gives the plan [`INTERRUPT_TIMEOUT`] to finish, so a rail write
    /// already on the bus completes before the cut. A SHUTDOWN or STOP that is
    /// ready before [`Step`] starts ends it like any other state, so no new
    /// plan reaches the hardware after it. No message is read during that
    /// grace, so a later stop or start stays queued.
    async fn race(
        &mut self,
        state: MinerState<T>,
        config: &mut ConfigSubscription,
    ) -> Option<MinerState<T>> {
        let reads_stop = state.reads_stop();
        let grants_grace = state.grants_grace();
        let watches_temperature = state.watches_temperature();
        let shutdown = self.mining.shutdown_requested();
        let stop = reads_stop.then(|| self.mining.stop_requested());
        let thermal = self.thermal;
        let chains = self.chains;
        let last_park = move || {
            chains
                .iter()
                .filter_map(|chain| chain.last_parked(LONGEST_PARK_HOLD))
                .max()
        };
        {
            let mut context = Context {
                miner: &mut *self,
                config,
            };
            let mut work = pin!(state.run(&mut context));
            let mut shutdown = pin!(shutdown);
            let mut stop = pin!(or_never(stop.map(|from_manager| {
                let lost =
                    or_never(watches_temperature.then(|| temperature_lost(thermal, last_park)));
                next_stop(from_manager, danger_raised(thermal), lost)
            })));
            // Whether the work has waited on something, which a state that
            // writes to the hardware does from its first command on.
            let mut waited = false;
            let outcome = poll_fn(|cx| {
                if let Poll::Ready(()) = shutdown.as_mut().poll(cx) {
                    return Poll::Ready(Either3::First(()));
                }
                if let Poll::Ready(stopped) = stop.as_mut().poll(cx) {
                    return Poll::Ready(Either3::Second(stopped));
                }
                let polled = work.as_mut().poll(cx).map(Either3::Third);
                waited |= polled.is_pending();
                polled
            })
            .await;
            let (next, interrupted) = match outcome {
                Either3::First(()) => {
                    info!("mining: shutdown signalled");
                    (None, true)
                }
                Either3::Second(stopped) => {
                    warn!("mining: stop asserted");
                    (Some(Anywhere::Stop(stopped).lift()), true)
                }
                Either3::Third(next) => (Some(next), false),
            };
            if interrupted
                && grants_grace
                && waited
                && with_timeout(INTERRUPT_TIMEOUT, work.as_mut())
                    .await
                    .is_err()
            {
                warn!("mining: tuner cancellation timed out");
                crate::events::tuner_cancel_timed_out();
            }
            next
        }
    }
}

/// Wait for what stops a machine that is not stopped, and return the state
/// it leads to. Only a stop from the manager needs a start from the
/// manager.
async fn next_stop(
    from_manager: impl Future<Output = ()>,
    danger_raised: impl Future<Output = ()>,
    temperature_lost: impl Future<Output = ()>,
) -> Stopped {
    match select3(from_manager, danger_raised, temperature_lost).await {
        Either3::First(()) => Stopped::until_start(),
        Either3::Second(()) => Stopped::while_dangerous(),
        Either3::Third(()) => {
            report_no_temperature();
            Stopped::while_no_temperature()
        }
    }
}

/// What a state runs against: the miner, and the configuration
/// subscription the state reads the tuning through. The subscription is
/// a borrow, so a test drives the machine from a configuration of its
/// own.
pub(super) struct Context<'m, T, P, const CHAINS: usize>
where
    T: MachineTuner<CHAINS>,
    P: Copy + 'static,
{
    pub(super) miner: &'m mut Miner<T, P, CHAINS>,
    pub(super) config: &'m mut ConfigSubscription,
}

machine! {
    /// The state the miner is in. A run takes the variants from `Choose`
    /// to `Settle` in this order and then alternates `Step` and `Settle`,
    /// and `Recover`, `NoTuner` and `Stopped` each end a run and lead back
    /// to `Choose`.
    pub(super) enum MinerState<T> {
        Choose(Choose),
        Reset(Reset),
        WaitForPool(WaitForPool),
        Enable(Enable),
        ExitReset(ExitReset),
        BringUp(BringUp),
        AwaitTemperature(AwaitTemperature),
        StartWork(StartWork),
        Step(Step<T>),
        Settle(Settle<T>),
        Recover(Recover),
        NoTuner(NoTuner),
        Stopped(Stopped),
    }
    anywhere = Anywhere;
}

successors! {
    /// The transitions that interrupt every state.
    pub(super) enum Anywhere { Stop(Stopped) }
}

impl<T> MinerState<T> {
    /// Whether the rail is up or about to be raised in this state, so
    /// leaving for a state that holds it off cuts it. [`Reset`] and
    /// [`WaitForPool`] count with the rail still off, so a stop or a
    /// shutdown during the pool wait cuts it again.
    pub(super) fn powers_rail(&self) -> bool {
        match self {
            Self::Reset(_)
            | Self::WaitForPool(_)
            | Self::Enable(_)
            | Self::ExitReset(_)
            | Self::BringUp(_)
            | Self::AwaitTemperature(_)
            | Self::StartWork(_)
            | Self::Step(_)
            | Self::Settle(_) => true,
            Self::Choose(_) | Self::Recover(_) | Self::NoTuner(_) | Self::Stopped(_) => false,
        }
    }

    /// Whether entering this state cuts the rail whatever state came
    /// before.
    ///
    /// [`NoTuner`] and [`Stopped`] can hold indefinitely on the first pass
    /// after boot, where the only cut so far is the one in [`Miner::run`],
    /// and that cut only logs a failed disable. Cutting again on entry
    /// means a board that boots under an unusable tuning or a queued stop
    /// never holds with a rail that nobody confirmed down.
    pub(super) fn cuts_rail_on_entry(&self) -> bool {
        matches!(self, Self::NoTuner(_) | Self::Stopped(_))
    }

    /// Whether the select reads STOP while this state runs. [`Stopped`]
    /// reads the messages itself.
    pub(super) fn reads_stop(&self) -> bool {
        !matches!(self, Self::Stopped(_))
    }

    /// Whether a SHUTDOWN or STOP lets this state finish the command it waits
    /// on before the cut. Only [`Step`] writes plans to the hardware.
    pub(super) fn grants_grace(&self) -> bool {
        matches!(self, Self::Step(_))
    }

    /// Whether the loss of the temperature that the fan control follows
    /// stops this state. See [`super::temperature`] for the rule.
    pub(super) fn watches_temperature(&self) -> bool {
        matches!(self, Self::StartWork(_) | Self::Step(_) | Self::Settle(_))
    }

    /// The lifecycle status the API and the metrics report for this state.
    pub(super) fn mining_state(&self) -> MiningState {
        match self {
            Self::Reset(_) | Self::WaitForPool(_) => MiningState::WaitingForPool,
            Self::Enable(_)
            | Self::ExitReset(_)
            | Self::BringUp(_)
            | Self::AwaitTemperature(_)
            | Self::StartWork(_) => MiningState::Starting,
            Self::Step(_) | Self::Settle(_) => MiningState::Running,
            Self::Stopped(stopped) => stopped.mining_state(),
            Self::Choose(_) | Self::Recover(_) | Self::NoTuner(_) => MiningState::Stopped,
        }
    }
}
