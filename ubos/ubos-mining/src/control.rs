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

//! Lifecycle status and commands for the mining subsystem.
//!
//! Chain frequencies belong to `crate::stats`; the shared rail
//! setpoint belongs to `ubos_psu`. Only the miner writes lifecycle status.

use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::{Receiver, Watch};
use embassy_time::{Duration, Timer};
use ubos_core::units::Power;
use ubos_logging::info;
use ubos_metrics::Metric;
use ubos_metrics::metric;
use ubos_metrics::value::Flag;

use crate::stats::Chains;

#[cfg(test)]
#[path = "tests/control.rs"]
mod tests;

type CSMutex = CriticalSectionRawMutex;

/// Capacity for lifecycle subscriptions, including the OTA wait.
const WATCH_CAPACITY: usize = 5;

/// Command queue depth. Fire-and-forget callers may overlap; the
/// channel buffers ahead of the work loop and back-pressures
/// `send()` once full.
pub(crate) const CMD_CHANNEL_DEPTH: usize = 4;

type StateWatch = Watch<CSMutex, MiningState, WATCH_CAPACITY>;

type CommandChannel = Channel<CSMutex, Message, CMD_CHANNEL_DEPTH>;

type ShutdownSignal = Signal<CSMutex, ()>;

static STATE_WATCH: StateWatch = Watch::new();

/// The accounting of every wired chain, as the consumers outside this
/// crate read it. The actor of each chain sends the entry of its chain
/// when it confirms a frequency and at each publish interval, and the
/// miner sends it when the presence of a chain changes.
pub(crate) static CHAINS_WATCH: Watch<CSMutex, Chains, 0> = Watch::new();

/// The input power a power tuner plans for, `None` while none runs.
static POWER_TARGET_WATCH: Watch<CSMutex, Option<Power>, 0> = Watch::new();

pub(crate) static COMMAND_CHANNEL: CommandChannel = Channel::new();

static SHUTDOWN: ShutdownSignal = Signal::new();

/// Mining lifecycle status, separate from hardware readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningState {
    /// Chips are held in reset with the rail off until a pool slot
    /// holds a job. Entered at boot and after every rail cut.
    WaitingForPool,
    /// Bring-up is in progress; chips can already be powered.
    Starting,
    /// Every present chain has started receiving work.
    Running,
    /// Chips are held in reset, or no mining hardware is configured.
    Stopped,
    /// Chips are held in reset because the temperature that the fan
    /// control follows is missing. A reading or a start from the manager ends
    /// it.
    NoTemperature,
    /// Chips are held in reset because a chain of the machine failed and
    /// the config does not allow a failed chain. A start from the manager
    /// ends it.
    ChainFailed,
}

impl MiningState {
    /// The camelCase wire string for this state used in the REST API
    /// and as the `state` label of the `miner_state` metric.
    #[must_use]
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::WaitingForPool => "waitingForPool",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::NoTemperature => "noTemperature",
            Self::ChainFailed => "chainFailed",
        }
    }

    /// Whether the rail is off and the miner starts nothing by itself
    /// before something outside it changes, which is what an OTA waits
    /// for.
    #[must_use]
    pub fn is_stopped(self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::NoTemperature | Self::ChainFailed
        )
    }

    /// Every state, in lifecycle order. The miner pushes one series
    /// per entry.
    pub(crate) const ALL: [Self; 6] = [
        Self::WaitingForPool,
        Self::Starting,
        Self::Running,
        Self::Stopped,
        Self::NoTemperature,
        Self::ChainFailed,
    ];
}

/// Commands sent through the mining Handle. Outside crates construct
/// them through [`Handle`], never by spelling a variant.
#[derive(Clone)]
pub enum Message {
    /// Stop the work loop. What ends the stop is "Stop/start edges" in
    /// the docs of [`crate::miner`].
    Stop,
    /// Ask the machine to start again, which the same section bounds.
    Start,
}

/// Per-task subscription returned by [`Handle::subscribe`].
pub type MiningSubscription = Receiver<'static, CSMutex, MiningState, WATCH_CAPACITY>;

/// The input power a power tuning plans for, after the miner scaled it to
/// the present chains. It is zero while no power tuning runs, so a panel
/// draws the target and its absence on one series.
pub(crate) fn power_target(target: Option<Power>) -> Metric {
    metric!(
        "tuner_power_target_watts",
        target.unwrap_or(Power::from_mw(0))
    )
}

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("mining");

/// Consumer-side handle. It holds no data: a firmware takes it once and
/// passes a copy to each task that uses it.
#[derive(Clone, Copy)]
pub struct Handle(());

/// The right to run the miner.
///
/// It is not `Copy`, so a firmware that gives it to one miner cannot give
/// it to a second.
pub struct Runner(());

impl Handle {
    /// The firmware's one mining handle, and the runner of the miner. A
    /// second call panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> (Runner, Self) {
        TAKEN.take();
        (Runner(()), Self(()))
    }

    /// Most recent published state, or `None` before the first
    /// publish.
    #[must_use]
    pub fn state(&self) -> Option<MiningState> {
        STATE_WATCH.try_get()
    }

    /// Obtain a long-lived subscription. Call once per consumer task
    /// before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the underlying `Watch` has no free receiver slots.
    /// The cap `WATCH_CAPACITY` is a compile-time invariant sized to
    /// the consumer set; running out is a programming error.
    #[must_use]
    pub fn subscribe(&self) -> MiningSubscription {
        STATE_WATCH
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// The accounting of every wired chain, as last published. Empty
    /// before the first publish.
    #[must_use]
    pub fn chains(&self) -> Chains {
        CHAINS_WATCH.try_get().unwrap_or_default()
    }

    /// The input power the running power tuner plans for: the configured
    /// target scaled to the chains that are present. `None` until the
    /// tuner plans its first step of a run, after the rail is cut, and
    /// under a tuning with no power target.
    #[must_use]
    pub fn power_target(&self) -> Option<Power> {
        POWER_TARGET_WATCH.try_get().flatten()
    }

    /// Queue a stop of the work loop. Idempotent.
    pub async fn stop(&self) {
        COMMAND_CHANNEL.send(Message::Stop).await;
    }

    /// Queue a start from a previous stop. Idempotent.
    pub async fn start(&self) {
        COMMAND_CHANNEL.send(Message::Start).await;
    }

    /// Wait until the miner reports a state that
    /// [`MiningState::is_stopped`] names, and return `false` if that takes
    /// longer than `timeout`. A miner that never started is already stopped,
    /// so the wait returns at once.
    pub async fn wait_stopped(&self, timeout: Duration) -> bool {
        if self.state().is_none_or(MiningState::is_stopped) {
            return true;
        }
        let mut subscription = self.subscribe();
        let stopped = async { while !subscription.changed().await.is_stopped() {} };
        matches!(
            select(stopped, Timer::after(timeout)).await,
            Either::First(()),
        )
    }

    /// Request shutdown of the mining state machine from any state. The
    /// miner cuts the rail before [`Miner::run`](crate::Miner::run) returns.
    pub fn shutdown(&self) {
        SHUTDOWN.signal(());
    }
}

/// Each method takes the runner, so only its holder can call it.
#[allow(clippy::unused_self)]
impl Runner {
    /// Publish `state` as the miner's lifecycle status, on the watch every
    /// [`Handle::state`] and [`Handle::subscribe`] read. Crate-private, so
    /// the miner stays the only writer.
    pub(crate) fn publish(&self, state: MiningState) {
        STATE_WATCH.sender().send(state);
    }

    /// Publish `state` the way [`Self::publish`] does, and to the metrics
    /// store. The state changes seldom, so the miner calls this at each
    /// change and each series is a constant. `miner_state` has one series
    /// for each state, 1 on the current one, so a panel can map the sum to
    /// the phase. The series of the other states go first, so a scrape
    /// between two pushes never reads two states at 1.
    pub(crate) async fn publish_state(&self, state: MiningState) {
        self.publish(state);
        let others = MiningState::ALL
            .into_iter()
            .filter(|candidate| *candidate != state);
        for candidate in others.chain([state]) {
            metric!("miner_state", Flag(state == candidate))
                .label("state", candidate.as_api_str())
                .constant()
                .push()
                .await;
        }
    }

    /// Send `target` to the readers of [`Handle::power_target`] and to
    /// the metrics store. The miner calls it where it scales the target,
    /// so the series is a constant. It drops the series when the channel
    /// is full, because the miner scales the target outside any await,
    /// and the next step of the tuner sends it again.
    pub(crate) fn publish_power_target(&self, target: Power) {
        POWER_TARGET_WATCH.sender().send(Some(target));
        power_target(Some(target)).constant().try_push();
    }

    /// Send the end of the power target the way
    /// [`Self::publish_power_target`] sends a target. No step of the tuner
    /// follows a cut, so the push waits for room in the metrics channel.
    pub(crate) async fn publish_no_power_target(&self) {
        POWER_TARGET_WATCH.sender().send(None);
        power_target(None).constant().push().await;
    }

    /// Wait for a shutdown request. The future holds nothing of the runner, so
    /// the miner can wait on it while it borrows itself.
    pub(crate) fn shutdown_requested(&self) -> impl Future<Output = ()> + use<> {
        SHUTDOWN.wait()
    }

    /// Wait for a stop and drop every start before it, because a miner
    /// that is not stopped has nothing to start.
    pub(crate) fn stop_requested(&self) -> impl Future<Output = ()> + use<> {
        async { while !matches!(COMMAND_CHANNEL.receive().await, Message::Stop) {} }
    }

    /// Take the next stop or start.
    pub(crate) async fn next_message(&self) -> Message {
        COMMAND_CHANNEL.receive().await
    }

    /// Run the mining module of a deployment that has no chip: publish
    /// [`MiningState::Stopped`] and drain stop and start.
    ///
    /// The command channel is bounded, so a deployment that never reads it
    /// blocks every later sender, which is the manager task.
    pub async fn run_idle(self) -> ! {
        self.publish_state(MiningState::Stopped).await;
        info!("mining: idle loop active (no chip)");
        loop {
            self.next_message().await;
        }
    }
}
