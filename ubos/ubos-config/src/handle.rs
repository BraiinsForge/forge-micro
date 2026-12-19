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

//! The two ends of the config store and the statics between them:
//! [`Handle`] for every task that reads or changes the configuration,
//! and [`Runner`] for the one task that stores and publishes it.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::{Receiver, Watch};
use embassy_time::{Duration, Instant, with_timeout};
use portable_atomic::{AtomicBool, AtomicU64, Ordering};

use crate::{
    Config, ConfigUpdate, Message, MiningInfo, NetworkConfig, NetworkMode, PoolEntry, StagedConfig,
    fee, pool,
};

#[cfg(test)]
#[path = "tests/handle.rs"]
mod tests;

/// Subscriber capacity for the config watch, with spare.
const WATCH_SUBSCRIBERS: usize = 8;

/// Receiver slots that tasks hold while they wait in [`Handle::current`]
/// for the first publish. It covers every task that can wait: cooling,
/// thermal, net control, the pool-weights watcher, one stratum session for
/// each pool slot, the serve task and the dashboard of the front panel,
/// with spare slots.
const FIRST_PUBLISH_WAITERS: usize = 32;

/// Receiver slots of the config watch: the subscribers and the waiters.
const WATCH_CAPACITY: usize = WATCH_SUBSCRIBERS + FIRST_PUBLISH_WAITERS;

const COMMAND_CHANNEL_DEPTH: usize = 4;

type CSMutex = CriticalSectionRawMutex;

/// Watch carrying the committed [`Config`], never the unconfirmed
/// network preview, so an update built from `current()` cannot carry a
/// preview into flash.
type ConfigWatch = Watch<CSMutex, Config, WATCH_CAPACITY>;

static STATE_WATCH: ConfigWatch = Watch::new();

/// `ubos-net` is the one subscriber, plus a spare.
const NETWORK_WATCH_CAPACITY: usize = 2;

/// Watch carrying the network the live stack should hold: the preview
/// while a confirm window is armed, the committed network otherwise.
/// Separate from `STATE_WATCH` so the preview reaches the stack without
/// reaching flash. Published on transitions only, never at boot.
type NetworkWatch = Watch<CSMutex, NetworkConfig, NETWORK_WATCH_CAPACITY>;

static NETWORK_WATCH: NetworkWatch = Watch::new();

type ConfigCommandChannel = Channel<CSMutex, Message, COMMAND_CHANNEL_DEPTH>;

static COMMAND_CHANNEL: ConfigCommandChannel = Channel::new();

/// One per session slot, one for the weights watcher, one spare.
const GENERATION_WATCH_CAPACITY: usize = pool::POOL_SLOTS + 2;

/// Bumped after each persisted [`Message::Update`], so every stratum
/// session tears down at once instead of on its next error. A `Watch`,
/// not a `Signal`, because every session task must see every bump.
type GenerationWatch = Watch<CSMutex, u32, GENERATION_WATCH_CAPACITY>;

static GENERATION_WATCH: GenerationWatch = Watch::new();

/// How long [`Handle::downgrade`] waits for the config task to store the
/// record of the staged image. A config task that does not answer must
/// not keep the board from the reboot, with mining already stopped.
const DOWNGRADE_TIMEOUT: Duration = Duration::from_secs(5);

/// The answer [`crate::run()`] signals once it has downgraded the
/// config. It serves one waiter, which the OTA handler is: the handler
/// calls [`Handle::downgrade`] under the OTA target lock, which admits
/// one upload at a time.
static DOWNGRADE_DONE: Signal<CSMutex, ()> = Signal::new();

/// The pending network preview. Atomics, because the API handlers read
/// it without awaiting the config task.
struct PendingStatus {
    /// Uptime-seconds deadline of the preview, or 0.
    deadline_secs: AtomicU64,
    /// The preview is static; meaningful only while one is armed.
    is_static: AtomicBool,
}

impl PendingStatus {
    const fn new() -> Self {
        Self {
            deadline_secs: AtomicU64::new(0),
            is_static: AtomicBool::new(false),
        }
    }
}

static PENDING_STATUS: PendingStatus = PendingStatus::new();

/// A receiver of each published [`Config`]. A task takes one from
/// [`Handle::subscribe`] and keeps it for its whole life.
pub type ConfigSubscription = Receiver<'static, CSMutex, Config, WATCH_CAPACITY>;

/// A receiver of each network config that goes on the live stack, from
/// [`Handle::subscribe_network`].
pub type NetworkSubscription = Receiver<'static, CSMutex, NetworkConfig, NETWORK_WATCH_CAPACITY>;

/// A receiver of the update generation, a counter that moves after each
/// stored update, from [`Handle::subscribe_generation`].
pub type GenerationSubscription = Receiver<'static, CSMutex, u32, GENERATION_WATCH_CAPACITY>;

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("config");

/// Consumer-side handle. It proves the firmware took it, and a copy goes
/// to each task that reads the configuration, so a task's arguments show
/// what it talks to. It holds the [`MiningInfo`] of the firmware, which
/// is the one value here that no task changes.
#[derive(Clone, Copy)]
pub struct Handle(&'static MiningInfo);

/// The right to run the task that stores and publishes the configuration.
///
/// It is not `Copy`, so a firmware that gives it to one task cannot give
/// it to a second.
pub struct Runner(&'static MiningInfo);

#[allow(clippy::unused_self)]
impl Runner {
    pub(crate) const fn mining_info(&self) -> &'static MiningInfo {
        self.0
    }

    pub(crate) fn publish(&self, config: Config) {
        STATE_WATCH.sender().send(config);
    }

    pub(crate) async fn next_message(&self) -> Message {
        COMMAND_CHANNEL.receive().await
    }

    /// Put `network` on the live stack.
    pub(crate) fn publish_network(&self, network: NetworkConfig) {
        NETWORK_WATCH.sender().send(network);
    }

    /// Publish the next update generation and return it.
    pub(crate) fn bump_generation(&self) -> u32 {
        let generation = GENERATION_WATCH.try_get().map_or(1, |g| g.wrapping_add(1));
        GENERATION_WATCH.sender().send(generation);
        generation
    }

    /// Answer the [`Handle::downgrade`] that waits.
    pub(crate) fn downgrade_done(&self) {
        DOWNGRADE_DONE.signal(());
    }

    /// Record a preview of `network` that reverts at `deadline`.
    pub(crate) fn arm_pending(&self, network: &NetworkConfig, deadline: Instant) {
        // The mode goes first, so a reader that sees the deadline sees the
        // matching mode.
        PENDING_STATUS.is_static.store(
            matches!(network.mode, NetworkMode::Static { .. }),
            Ordering::Relaxed,
        );
        // Rounded up, so the reported seconds stay positive until the timer
        // fires.
        PENDING_STATUS
            .deadline_secs
            .store(deadline.as_millis().div_ceil(1000), Ordering::Relaxed);
    }

    /// Record that no preview is pending.
    pub(crate) fn clear_pending(&self) {
        PENDING_STATUS.deadline_secs.store(0, Ordering::Relaxed);
        PENDING_STATUS.is_static.store(false, Ordering::Relaxed);
    }
}

impl Handle {
    /// The firmware's one config handle, and the runner of the task that
    /// stores and publishes the configuration. The store validates
    /// against the bounds of `info` and a new config starts on its
    /// default tuning. A second call panics.
    #[must_use]
    #[track_caller]
    pub fn take(info: &'static MiningInfo) -> (Runner, Self) {
        TAKEN.take();
        (Runner(info), Self(info))
    }

    /// The chips, the tuning defaults and the bounds of the firmware,
    /// as the board stated them at the take.
    #[must_use]
    pub const fn mining_info(&self) -> &'static MiningInfo {
        self.0
    }

    /// Returns the most recently published config, and waits for the
    /// first publish when the config task has made none yet.
    ///
    /// A task that starts before the config task has read the store
    /// waits here, so it never runs on values that the board did not
    /// state. The wait holds a receiver of the watch until the publish
    /// and gives it back on return.
    ///
    /// # Panics
    ///
    /// Panics if more tasks wait than `FIRST_PUBLISH_WAITERS` allows.
    pub async fn current(&self) -> Config {
        if let Some(config) = STATE_WATCH.try_get() {
            return config;
        }
        STATE_WATCH
            .receiver()
            .expect("BUG: first-publish waiters exhausted the receiver slots; raise FIRST_PUBLISH_WAITERS")
            .get()
            .await
    }

    /// The most recently published config, `None` before the first
    /// publish. It is for a reader that only shows a value, which has
    /// no reason to wait for the config task.
    #[must_use]
    pub fn try_current(&self) -> Option<Config> {
        STATE_WATCH.try_get()
    }

    /// The entry a session slot runs: the fee pool's at the fee slot, the
    /// operator's elsewhere. Owned, because the fee entry is built on each
    /// read, and its worker name follows the operator pools the board runs.
    pub async fn pool_slot(&self, slot: usize) -> Option<PoolEntry> {
        let current = self.current().await;
        if let Some(fee) = fee::FEE_SLOT.try_get()
            && fee.slot == slot
        {
            let operator = &current.pool[..fee.slot.min(current.pool.len())];
            return Some(fee.pool.entry(operator));
        }
        current.pool.get(slot).cloned()
    }

    /// The `GET /api/config` body: the current config with the fee entry
    /// and its share beside the operator's list.
    pub async fn view(&self) -> ConfigUpdate {
        let current = self.current().await;
        let mut view = ConfigUpdate::from_config(&current);
        if let Some(fee) = fee::FEE_SLOT.try_get() {
            let operator = &current.pool[..fee.slot.min(current.pool.len())];
            view.fee = Some(fee.pool.entry(operator));
            view.fee_permille = Some(fee.pool.permille);
        }
        view
    }

    /// One per consumer task.
    ///
    /// # Panics
    ///
    /// When the `Watch` has no free receiver slot.
    #[must_use]
    pub fn subscribe(&self) -> ConfigSubscription {
        STATE_WATCH
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// The published configuration, or the first one when none is
    /// published yet. It holds a receiver slot for the time of the call.
    ///
    /// # Panics
    ///
    /// When the `Watch` has no free receiver slot.
    pub async fn changed(&self) -> Config {
        let mut subscription = self.subscribe();
        subscription.changed().await
    }

    /// Subscription to the effective-network watch, which publishes on
    /// transitions only, so the first `changed()` blocks until one.
    ///
    /// # Panics
    ///
    /// When the `Watch` has no free receiver slot.
    #[must_use]
    pub fn subscribe_network(&self) -> NetworkSubscription {
        NETWORK_WATCH
            .receiver()
            .expect("BUG: NETWORK_WATCH receiver slots exhausted; raise NETWORK_WATCH_CAPACITY")
    }

    /// Queue `message` for the config task, and wait while the channel is
    /// full.
    pub async fn send(&self, message: Message) {
        COMMAND_CHANNEL.send(message).await;
    }

    /// `false` when the channel is full, so an HTTP handler can answer
    /// busy instead of blocking.
    #[must_use]
    pub fn try_send(&self, message: Message) -> bool {
        COMMAND_CHANNEL.try_send(message).is_ok()
    }

    /// Downgrade the config for the image that an OTA staged, and wait
    /// until the config task has stored the record that the image reads.
    /// Returns `false` when the task is busy or does not answer within
    /// `DOWNGRADE_TIMEOUT`.
    ///
    /// The task stores nothing after the downgrade, so the caller reboots
    /// into the image next. The message goes out without an await,
    /// because a `Message` is as large as a `Config` and an awaited send
    /// would hold one in the future of the caller.
    pub async fn downgrade(&self, staged: StagedConfig) -> bool {
        DOWNGRADE_DONE.reset();
        if !self.try_send(Message::Downgrade(staged)) {
            return false;
        }
        with_timeout(DOWNGRADE_TIMEOUT, DOWNGRADE_DONE.wait())
            .await
            .is_ok()
    }

    /// Seconds left in the network confirm window, or 0.
    #[must_use]
    pub fn pending_seconds_remaining(&self) -> u64 {
        let deadline = PENDING_STATUS.deadline_secs.load(Ordering::Relaxed);
        if deadline == 0 {
            return 0;
        }
        deadline.saturating_sub(Instant::now().as_secs())
    }

    /// `Some(true)` for a pending static preview, `Some(false)` for DHCP,
    /// `None` when nothing is pending.
    #[must_use]
    pub fn pending_mode_is_static(&self) -> Option<bool> {
        if self.pending_seconds_remaining() == 0 {
            return None;
        }
        Some(PENDING_STATUS.is_static.load(Ordering::Relaxed))
    }

    /// Subscription to the update generation; see `GenerationWatch`.
    ///
    /// # Panics
    ///
    /// When the `Watch` has no free receiver slot.
    #[must_use]
    pub fn subscribe_generation(&self) -> GenerationSubscription {
        GENERATION_WATCH.receiver().expect(
            "BUG: GENERATION_WATCH receiver slots exhausted; raise GENERATION_WATCH_CAPACITY",
        )
    }
}
