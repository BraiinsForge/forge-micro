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

//! One chain of the machine as the miner sees it: the handle that
//! commands it, its bring-up, and its presence.
//!
//! [`Handle`] holds the command queue and the counters of a chain. The
//! miner sends each command, and the [`crate::Chain`] of the chain
//! receives it. [`super::presence`] is the pure decision table the enumeration
//! loop drives. The per-chain accounting the API, the display and the
//! metrics store receive is `crate::stats`.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, Instant, Timer};
use embedded_io::ErrorKind;
use portable_atomic::{AtomicU64, Ordering};
use ubos_asic::ChipError;
use ubos_core::index::HashboardIndex;
use ubos_core::units::{Frequency, Hashrate};
use ubos_logging::{Debug2Format, error, warn};
use ubos_metrics::Metric;
use ubos_metrics::catalog::HASHBOARD_LABEL;
use ubos_metrics::metric;
use ubos_metrics::value::{Count, Flag};

use crate::control::CHAINS_WATCH;
use crate::miner::MinerError;
use crate::stats::{ChainFailure, ChainPresence, ChainSnapshot, ChainStats};

use super::presence::{self, Action};

#[cfg(test)]
#[path = "tests/handle.rs"]
mod tests;

/// How long a chain is held in reset between two bring-up attempts.
/// Shorter than `miner::RESET_HOLD`, which settles a whole machine's
/// rail: here the rail is up and only one chain restarts.
const RETRY_RESET_HOLD: Duration = Duration::from_millis(100);

/// How long a chain is left alone after the reset release before the
/// next enumerate, so a chip that was mute on the attempt before has the
/// time to boot that the first try did not give it. The same value as
/// `miner::RETRY_DELAY`, which settles the machine after a failed
/// bring-up.
const RETRY_SETTLE: Duration = Duration::from_secs(5);

/// The chips a chain answered at its last enumeration, which is zero for
/// a chain that answered none. Grafana divides it by `chips_expected`, and
/// the verdict on the chain stays in `hashboard_present`.
fn chips_discovered(chain: u8, found: u8) -> Metric {
    metric!("chips_discovered", Count(u64::from(found)))
        .label(HASHBOARD_LABEL, chain)
        .constant()
}

/// Outbound command from a [`Handle`] handle to the server task. Replies
/// come back through [`Handle::reply`].
#[derive(Debug, Clone)]
pub(crate) enum SerialMessage {
    /// Re-arm the line at the chip's boot baud and clear pending work and
    /// driver state.
    Reset,
    /// Reset and enumerate the chain; the reply carries the chip count.
    ResetEnumerate,
    /// Configure the enumerated chain to its safe-boot operating point,
    /// switching to the fast UART.
    Configure,
    /// Read every chip's temperature and core voltage once, for the
    /// first reading after enumeration. The reply fails when no chip
    /// answered.
    PvtSweep,
    /// Program the hash-clock frequency.
    SetFrequency(Frequency),
    /// Begin dispatching work at `period`. The ticker's first tick, and
    /// so the first dispatch, comes one full period after the command.
    StartSendingWork(Duration),
    /// Ask whether the scheduler would dispatch work from the slots that
    /// hold a job. Answered from the session's work receivers without
    /// touching the chips, so it is valid while the chain sits in reset.
    WorkAvailable,
    /// Hold the chips in reset with the reset pin of the chain.
    EnterReset,
    /// Release the chips from reset.
    ExitReset,
    /// Move the mode line of the chain from configuring to hashing.
    EnterWorkMode,
    /// Record why the bring-up of the chain failed. The chain is the one
    /// writer of its failure, and the miner decides this one.
    Fail(ChainFailure),
    /// Tell the server task to exit its loop.
    #[cfg(test)]
    Terminate,
}

/// Reply from the server task to a [`Handle`] caller. The caller mutex
/// serialises issuers, so the single reply slot never interleaves.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Reply {
    /// Result of a command with no payload.
    Unit(Result<(), ErrorKind>),
    /// Enumerated chip count.
    Count(u8),
    /// Result of a bring-up or frequency-programming command.
    Freq(Result<(), ChipError>),
    /// Answer to [`SerialMessage::WorkAvailable`].
    Flag(bool),
}

/// Depth of the command channel feeding the serial actor. A const
/// generic on the channel field, so it cannot be an associated const of
/// `Handle`.
const CMD_QUEUE_DEPTH: usize = 16;

/// The command queue and the counters of one chain. The miner commands
/// the chain through it, and the [`crate::Chain`] of the chain serves it.
///
/// Construct as a `static`: every primitive inside is `const`-initialisable.
pub struct Handle {
    pub(crate) cmd: Channel<CriticalSectionRawMutex, (u32, SerialMessage), CMD_QUEUE_DEPTH>,
    /// Reply slot for the most recently answered command, tagged with the
    /// command's sequence number. The caller mutex serialises issuers so
    /// two callers cannot race on this single signal; the tag lets a
    /// caller discard the orphaned reply of a command whose issuer was
    /// cancelled between send and wait.
    pub(crate) reply: Signal<CriticalSectionRawMutex, (u32, Reply)>,
    /// Serialises caller-side `cmd.send + reply.wait` pairs so their reply
    /// slots never interleave, and carries the next command sequence
    /// number. `CriticalSectionRawMutex` rather than `NoopRawMutex` so
    /// `Handle` is `Sync` and can live as a workspace `static`.
    caller: Mutex<CriticalSectionRawMutex, u32>,
    /// This actor's index among the machine's hashboards, used to
    /// partition a pool-granted version-rolling mask so sibling chains
    /// never hash identical headers.
    index: HashboardIndex,
    /// Total hashboard count this machine has wired up, the other half
    /// of the version-mask partition.
    chains: usize,
    /// Latest pool dispatch weights, which the actor applies to its
    /// scheduler on its next pass through the loop.
    ///
    /// A `Watch` rather than a command, because the publisher is the
    /// pool-weights watcher and a command would make it wait behind a
    /// bring-up on the caller mutex, which runs for seconds. `send` takes
    /// a critical section and no await, so the watcher never blocks; the
    /// whole array moves under that one lock, so the actor cannot read a
    /// half-written set. One receiver, which the actor takes in
    /// [`crate::Chain::run`].
    pub(crate) pool_weights:
        Watch<CriticalSectionRawMutex, [u32; crate::consts::MAX_POOL_SLOTS], 1>,
    /// The counters of this chain. The actor and the miner write them.
    stats: ChainStats,
    /// The ticks of the clock at the start of the park that the actor of
    /// this chain stands in, and [`NO_PARK`] outside a park. A parked
    /// chain reads no die, which the miner must tell from a lost
    /// temperature.
    park_began: AtomicU64,
    /// The ticks of the clock at the end of the last park of this chain,
    /// and [`NO_PARK`] before the first one. The first die after a park
    /// comes later than its end, so the miner needs the time.
    park_ended: AtomicU64,
}

/// The value of `Handle::park_began` and of `Handle::park_ended` for a
/// park that is not there.
const NO_PARK: u64 = u64::MAX;

impl Handle {
    /// Construct a `Handle` for hashboard index `chain` of `chains` total
    /// chains the board wires up.
    ///
    /// # Panics
    ///
    /// Panics if `chains` is zero.
    #[must_use]
    pub const fn new(chain: HashboardIndex, chains: usize) -> Self {
        // The actor divides the publish interval by the count.
        assert!(chains > 0, "BUG: a Handle counts itself among the chains");
        Self {
            cmd: Channel::new(),
            reply: Signal::new(),
            caller: Mutex::new(0),
            index: chain,
            chains,
            pool_weights: Watch::new(),
            stats: ChainStats::new(),
            park_began: AtomicU64::new(NO_PARK),
            park_ended: AtomicU64::new(NO_PARK),
        }
    }

    /// Record whether the actor of this chain stands in a park.
    pub(crate) fn set_parked(&self, parked: bool) {
        let now = Instant::now().as_ticks();
        if parked {
            self.park_began.store(now, Ordering::Release);
            return;
        }
        // The end is stored first, so no reader finds a chain that
        // left its park with the end of an older park.
        self.park_ended.store(now, Ordering::Release);
        self.park_began.store(NO_PARK, Ordering::Release);
    }

    /// When the actor of this chain last stood in a park, and `None`
    /// for a chain that had no park. A parked chain stands in its park
    /// now, but no later than `longest` after the start of the park, so
    /// a park that does not end counts as one that ended then.
    pub(crate) fn last_parked(&self, longest: Duration) -> Option<Instant> {
        match self.park_began.load(Ordering::Acquire) {
            NO_PARK => {}
            began => {
                let now = Instant::now();
                let limit = Instant::from_ticks(began).checked_add(longest);
                return Some(limit.map_or(now, |limit| now.min(limit)));
            }
        }
        match self.park_ended.load(Ordering::Acquire) {
            NO_PARK => None,
            ticks => Some(Instant::from_ticks(ticks)),
        }
    }

    /// One actor per chain of a machine with `N` chains, as the `static`
    /// a board owns: `static CHAINS: [Handle; N] = Handle::table();`.
    ///
    /// The repeat expression builds `N` actors that all claim chain
    /// zero, and the loop then writes each its own index. Only the index
    /// is assigned, so nothing the repeat built is overwritten whole and
    /// const evaluation has no value to drop.
    ///
    /// # Panics
    ///
    /// Panics if `N` is more than 256. An `N` of zero fails the build,
    /// by the assertion of [`Self::new`].
    #[must_use]
    pub const fn table<const N: usize>() -> [Self; N] {
        let mut slots = [const { Self::new(HashboardIndex(0), N) }; N];
        assert!(N <= 256, "a table holds at most 256 hashboards");
        let mut chain = 0;
        while chain < N {
            #[allow(clippy::cast_possible_truncation)]
            let index = HashboardIndex(chain as u8);
            slots[chain].index = index;
            chain += 1;
        }
        slots
    }

    /// This actor's index among the machine's hashboards.
    #[must_use]
    pub const fn index(&self) -> HashboardIndex {
        self.index
    }

    /// The machine's hashboard count as this actor was built with it.
    /// [`crate::Miner::new`] checks it against the count the board
    /// declares, since an actor that partitions the version mask for a
    /// different number of chains would hand a sibling chain the same
    /// headers to hash.
    #[must_use]
    pub const fn chains(&self) -> usize {
        self.chains
    }

    pub(crate) const fn stats(&self) -> &ChainStats {
        &self.stats
    }

    /// Every counter of this chain at this moment.
    #[must_use]
    pub(crate) fn snapshot(&self) -> ChainSnapshot {
        self.stats.snapshot()
    }

    /// Send the accounting of this chain again, when the miner published
    /// the chain before. A chain of a machine whose miner did not start
    /// stays out of [`crate::Handle::chains`], so a reader sees no chain
    /// there.
    pub(crate) fn refresh(&self) {
        // Read before the send, because the watch runs the closure with
        // interrupts off and the read decays the hashrate.
        self.refresh_with(self.stats.hashrate());
    }

    /// [`Self::refresh`] with `hashrate` in place of the estimate of the
    /// chain, for an actor that will not hash until its next publish.
    pub(crate) fn refresh_with(&self, hashrate: Hashrate) {
        CHAINS_WATCH.sender().send_modify(|published| {
            if let Some(published) = published {
                // Read under the lock of the watch. The miner and the actor
                // of the chain both send, and the later send must not store
                // the older presence.
                let snapshot = self.stats.snapshot_with(hashrate);
                published.refresh(self.index, snapshot);
            }
        });
    }

    /// Send the presence of this chain to the readers of
    /// [`crate::Handle::chains`] and to the metrics store. The presence
    /// changes seldom, so the miner calls this at each change and the
    /// series is a constant.
    pub(crate) async fn publish_presence(&self) {
        self.refresh();
        self.presence().push().await;
    }

    pub(crate) fn presence(&self) -> Metric {
        metric!(
            "hashboard_present",
            Flag(self.stats.presence().is_present())
        )
        .label(HASHBOARD_LABEL, self.index.slot())
        .constant()
    }

    pub(crate) fn frequency(&self) -> Metric {
        metric!("frequency_hertz", self.stats.frequency())
            .label(HASHBOARD_LABEL, self.index.slot())
            .constant()
    }

    pub(crate) fn hashrate(&self, rate: Hashrate) -> Metric {
        metric!("hashrate_hps", rate).label(HASHBOARD_LABEL, self.index.slot())
    }

    /// Take the caller mutex, push a command stamped with a fresh
    /// sequence number, and await the reply tagged with that same number.
    /// The mutex guarantees the reply slot belongs to this caller; the
    /// tag guards against cancellation. The miner races serial commands
    /// against SHUTDOWN and stop, so a caller can be dropped between `send`
    /// and its reply, leaving its command in flight; the server still
    /// answers it exactly once, and the next caller must discard that
    /// orphan rather than consume it as its own.
    pub(crate) async fn cmd_reply(&self, msg: SerialMessage) -> Reply {
        let mut next_seq = self.caller.lock().await;
        let seq = *next_seq;
        *next_seq = seq.wrapping_add(1);
        self.reply.reset();
        self.cmd.send((seq, msg)).await;
        loop {
            let (reply_seq, reply) = self.reply.wait().await;
            if reply_seq == seq {
                return reply;
            }
            // An orphaned reply to a cancelled predecessor: drop it and
            // keep waiting for this command's own answer.
        }
    }

    // The caller mutex serialises issuers and the server signals exactly
    // one reply per command, tagged with the command's sequence number;
    // cmd_reply discards tags it did not issue. A reply of the wrong
    // variant under a matching tag is therefore a protocol bug in this
    // file, not a runtime condition — the accessors below panic rather
    // than masking it as a result.

    fn unit(reply: Reply) -> Result<(), ErrorKind> {
        match reply {
            Reply::Unit(result) => result,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// End the task of this chain. Nothing in a firmware ends one.
    #[cfg(test)]
    pub(crate) async fn terminate(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::Terminate).await)
    }

    /// Replace the scheduler's per-slot dispatch weights.
    ///
    /// Publishes to [`Self::pool_weights`] instead of sending a command,
    /// so it neither waits for a reply nor takes the caller mutex: the
    /// weights watcher must not sit behind a bring-up that runs for
    /// seconds. The actor applies them on its next pass through the loop,
    /// so a stopped chain picks them up when it next runs.
    pub(crate) fn set_pool_weights(&self, weights: [u32; crate::consts::MAX_POOL_SLOTS]) {
        self.pool_weights.sender().send(weights);
    }

    /// Re-arm the line at the chip's boot baud and clear pending work
    /// and driver state.
    pub(crate) async fn reset(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::Reset).await)
    }

    /// Reset and enumerate the chain, returning the chip count.
    pub(crate) async fn reset_and_enumerate(&self) -> u8 {
        match self.cmd_reply(SerialMessage::ResetEnumerate).await {
            Reply::Count(count) => count,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Configure the enumerated chain to its safe-boot operating point.
    pub(crate) async fn configure(&self) -> Result<(), ChipError> {
        match self.cmd_reply(SerialMessage::Configure).await {
            Reply::Freq(result) => result,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Read every chip's temperature and core voltage once. Reports
    /// `TimedOut` when no chip answered, which the miner treats as a
    /// failed bring-up step.
    pub(crate) async fn pvt_sweep(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::PvtSweep).await)
    }

    /// Program the hash-clock frequency.
    pub(crate) async fn set_frequency(&self, freq: Frequency) -> Result<(), ChipError> {
        match self.cmd_reply(SerialMessage::SetFrequency(freq)).await {
            Reply::Freq(result) => result,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Begin dispatching work at `period`.
    pub(crate) async fn start_sending_work(&self, period: Duration) -> Result<(), ErrorKind> {
        Self::unit(
            self.cmd_reply(SerialMessage::StartSendingWork(period))
                .await,
        )
    }

    /// True when the scheduler would dispatch work from the slots that
    /// hold a job. A slot the scheduler never dispatches from, such as
    /// the fee slot, does not count, so the answer is the same one a work
    /// tick would find. The session is shared by every chain, so one
    /// actor answers for the machine.
    ///
    /// The round trip through the actor keeps the session's slot-count
    /// generic out of this non-generic `static`, which a direct read of
    /// the work receivers would push into every handle.
    pub(crate) async fn work_available(&self) -> bool {
        match self.cmd_reply(SerialMessage::WorkAvailable).await {
            Reply::Flag(available) => available,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Hold the chips of this chain in reset. The task of the chain owns
    /// the pin, so a task that is parked or busy answers late.
    pub(crate) async fn enter_reset(&self) {
        let _ = Self::unit(self.cmd_reply(SerialMessage::EnterReset).await);
    }

    /// Have the chain record `failure` as its last one.
    async fn fail(&self, failure: ChainFailure) {
        let _ = Self::unit(self.cmd_reply(SerialMessage::Fail(failure)).await);
    }

    /// Release the chips of this chain from reset.
    pub(crate) async fn exit_reset(&self) {
        let _ = Self::unit(self.cmd_reply(SerialMessage::ExitReset).await);
    }

    /// Tell the chain that it is configured and clocked and only hashes
    /// from here; see [`crate::reset::ResetPin::enter_work_mode`].
    pub(crate) async fn enter_work_mode(&self) {
        let _ = Self::unit(self.cmd_reply(SerialMessage::EnterWorkMode).await);
    }

    /// True for a chain the most recent enumeration found present, read
    /// from the published accounting.
    pub(crate) fn is_present(&self) -> bool {
        self.stats.presence().is_present()
    }

    /// True for a chain the machine counts as failed, which is one the
    /// last bring-up did not find present. An empty connector counts,
    /// because it answers with zero chips as a dead hashboard does.
    pub(crate) fn has_failed(&self) -> bool {
        !self.is_present()
    }

    /// Reset, enumerate and configure this chain, retrying to the
    /// budget, and publish the presence the attempts settled on.
    ///
    /// A configured chain has every chip's temperature and core voltage
    /// read once, so the thermal loop is not blind through the ramp that
    /// follows; a short count, a refused configuration, or a sweep no
    /// chip answered spends one attempt of the budget instead. Each
    /// retry pulses the chain's hardware reset before the next attempt,
    /// because a refused configuration can leave the chip on the fast
    /// UART, where a boot-baud enumerate reads no chips and the decision
    /// table would file a real board as absent.
    pub(crate) async fn bring_up(&self, expected: u8) {
        let index = self.index.0;
        let mut attempt = 1u8;
        let (presence, found) = loop {
            let _ = self.reset().await;
            let found = self.reset_and_enumerate().await;
            // Every attempt, so a chain that came up short of its
            // descriptor is readable from the event log rather than only
            // over the debug link.
            crate::events::chain_enumerated_chips(index, found, expected);
            let (presence, action) = match presence::transition(found, expected, attempt) {
                (presence, Action::Continue) => match self.configure_and_sweep().await {
                    Ok(()) => (presence, Action::Continue),
                    Err(error) => {
                        warn!(
                            "mining: chain {} refused its configuration ({:?}) (attempt {})",
                            self.index,
                            Debug2Format(&error),
                            attempt
                        );
                        crate::events::chain_configure_failed(index, attempt);
                        presence::configure_failed(found, attempt)
                    }
                },
                decided => decided,
            };
            match action {
                Action::Continue | Action::Park => break (presence, found),
                Action::Retry => {
                    if found != expected {
                        warn!(
                            "mining: chain {} enumerated {} chips, expected {} (attempt {})",
                            self.index, found, expected, attempt
                        );
                    }
                    // The re-arm at the top of the next attempt moves only
                    // the host side of the line, so the chip keeps
                    // whatever state the failed attempt left it in; the
                    // pulse and hold here gives it a clean boot, and the
                    // driver's own retries absorb one that boots slower.
                    self.enter_reset().await;
                    Timer::after(RETRY_RESET_HOLD).await;
                    self.exit_reset().await;
                    Timer::after(RETRY_SETTLE).await;
                    attempt += 1;
                }
            }
        };
        self.stats.set_presence(presence);
        if let ChainPresence::Faulted { found } = presence {
            self.fail(if found == expected {
                ChainFailure::ConfigRefused
            } else {
                ChainFailure::ChipCount { found, expected }
            })
            .await;
        }
        self.publish_presence().await;
        chips_discovered(index, found).push().await;
        match presence {
            ChainPresence::Present { .. } => {}
            ChainPresence::Absent => {
                self.enter_reset().await;
                crate::events::chain_absent(index);
            }
            ChainPresence::Faulted { found } => {
                self.enter_reset().await;
                if found == expected {
                    error!(
                        "mining: chain {} refused its configuration on every attempt; parking",
                        self.index
                    );
                } else {
                    error!(
                        "mining: chain {} has {} chips, expected {}; parking",
                        self.index, found, expected
                    );
                    crate::events::chain_chip_count_mismatch(index, found, expected);
                }
            }
            ChainPresence::Unknown => {
                unreachable!("BUG: bring-up loop exits only on Continue or Park")
            }
        }
    }

    /// Configure this enumerated chain to its safe-boot operating point
    /// on the fast UART, then read every chip's temperature and core
    /// voltage once.
    ///
    /// A sweep that no chip answered fails here rather than passing, so
    /// the caller spends an attempt on it. Presence is what the thermal
    /// loop measures a chain's silence from, and a chain that reached
    /// `Present` with nothing read would have the loop hold the reading
    /// from before its last rail cut through the whole ramp.
    async fn configure_and_sweep(&self) -> Result<(), MinerError> {
        self.configure().await?;
        self.pvt_sweep().await?;
        Ok(())
    }
}
