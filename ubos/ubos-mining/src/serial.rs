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

//! Single-task actor for the ASIC chain serial line.
//!
//! One task owns the full-duplex serial line and the in-flight work
//! registry; outside callers go through [`Handle`]'s typed methods to
//! reset the line, bring the chain up, retune the frequency, gate work
//! dispatch, or ask whether the scheduler has work to dispatch. The actor is
//! generic over the concrete [`ChipDriver`] the
//! caller injects and implements [`Transport`] over the UART, so the
//! vendor-specific framing and bring-up recipe live in `ubos-asic` or in
//! a vendor's own crate against that same seam. The actor holds a work
//! receiver for every pool slot of a
//! `&'static AsicSession<N>`; on each work tick a
//! [`crate::scheduler::Scheduler`] picks which slot's cell to dispatch
//! from, restricted to the slots that currently hold work, and every
//! diff-1 chip share feeds back into it so the delivered split tracks
//! the scheduler's configured policy. Found shares submit back to the
//! slot whose dispatch produced them via `AsicSession::submit_solution`.
//!
//! Every actor joins the [`Park`] that its `run` is given, which the board
//! owns and shares with the flash writers on the other core.

use core::fmt;
use core::ops::ControlFlow;

use embassy_futures::select::{Either5, select5};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::{DynReceiver, Watch};
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use embedded_io::ErrorKind;
use embedded_io_async::{Error as _, Read, Write};
use mining_protocol::hashing::hash_meets_target;
use portable_atomic::{AtomicBool, Ordering};
use serial_baudrate::BaudRate;
use stratum_client::{AsicSession, Solution, WorkAssignment};
use ubos_asic::{
    BaudRateError, ChainSolution, ChipDriver, ChipError, JobVersion, PollProgress, ResultMode,
    Transport, WorkJob, solution_hash,
};
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::{Frequency, Hashrate};
use ubos_logging::{Debug2Format, error, info, trace, warn};
use ubos_machine::HashboardDescriptor;
use ubos_metrics::Metric;
use ubos_metrics::catalog::{CHIP_ADDR_LABEL, HASHBOARD_LABEL, POOL_LABEL, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::{Count, Flag};

use crate::stats::{ChainFailure, ChainSnapshot, ChainStats};

#[cfg(test)]
#[path = "tests/serial.rs"]
mod tests;

use crate::control::CHAINS_WATCH;
use crate::park::Park;
use crate::registry::WorkRegistry;
use crate::scheduler::Scheduler;

/// How often a chain publishes its counters.
const PUBLISH_INTERVAL: Duration = Duration::from_secs(2);

/// The publishes of a chain between two reads of its dropped shares. A
/// chain behind a full pool queue can drop a share on each publish, and
/// an event for each one fills the event ring in minutes, so the event
/// carries the count of this many publishes. That is 60 seconds for a
/// chain that no park and no long command held.
const COUNT_EVENT_TICKS: u32 = 30;

/// Status turns in which the chain reads the die temperature of each
/// chip once. A turn covers as many chips as that needs, so thermal has
/// a reading of each die again before a die can cross a limit unseen.
const TEMPERATURE_LAP_TURNS: u8 = 5;

/// Status turns in which the chain reads the core voltage of each chip
/// once. Longer than the temperature lap, because the voltage follows
/// the rail and no control loop reads it.
const VOLTAGE_LAP_TURNS: u8 = 16;

/// Where a chain is in its two laps over the die sensors of its chips.
#[derive(Default)]
struct SensorLaps {
    /// The chips the chain enumerated, which are the chips a lap covers.
    chips: u8,
    next_temperature: u8,
    next_voltage: u8,
}

impl SensorLaps {
    /// Both laps at their start, over a chain of `chips`.
    fn over(chips: u8) -> Self {
        Self {
            chips,
            ..Self::default()
        }
    }
}

/// Polling time between status turns on a poll chip.
///
/// The chain's own sensors are a board's only thermometer on some
/// families, so the readings cannot be dropped, but they share the wire
/// with work. One turn per this much polling is every eighth poll on a
/// chip polled at sixty milliseconds and every poll on one polled at
/// this period or slower; on a long chain the sweep itself outlasts the
/// poll period, and the turn lands once per sweep.
const STATUS_TURN_PERIOD: Duration = Duration::from_millis(480);

/// The steady state of a poll family: the ticker between two reads of
/// one chip, and how many of those reads are left before the next
/// status turn. One object because the reload holds them together: a
/// countdown that reaches zero takes the turn and starts again at the
/// count the period implies.
struct PollCadence {
    ticker: Ticker,
    polls_per_turn: u8,
    countdown: u8,
    progress: PollProgress,
}

impl PollCadence {
    /// The cadence a family's stated poll period implies.
    ///
    /// # Panics
    ///
    /// Panics on a zero period, which would divide by zero below and is
    /// a driver bug rather than a runtime condition.
    fn every(period: Duration) -> Self {
        assert!(
            period.as_ticks() > 0,
            "BUG: poll family states a zero period"
        );
        // A family polled at or slower than the status period takes a
        // turn on every poll.
        let polls_per_turn = u8::try_from(STATUS_TURN_PERIOD.as_ticks() / period.as_ticks())
            .unwrap_or(u8::MAX)
            .max(1);
        Self {
            ticker: Ticker::every(period),
            polls_per_turn,
            countdown: polls_per_turn,
            progress: PollProgress::Complete,
        }
    }

    /// Wait for the next poll, and say whether it is the one that takes
    /// a status turn as well.
    async fn next(&mut self) -> bool {
        if self.progress == PollProgress::More {
            return false;
        }
        self.ticker.next().await;
        // Skip missed ticks after a slow sweep instead of catching up.
        self.ticker.reset();
        self.progress = PollProgress::More;
        self.countdown -= 1;
        if self.countdown > 0 {
            return false;
        }
        self.countdown = self.polls_per_turn;
        true
    }
}

/// Scratch buffer size for a single UART read on the push path. Pinned
/// to the seam's ingest contract so one full read can never decode into
/// more solutions than a batch carries.
const READ_CHUNK: usize = ubos_asic::MAX_INGEST_CHUNK;

/// Hex pretty-printer for trace logs. Wraps a byte slice and formats it
/// as `"AA BB CC"` under both `core::fmt::Display` and `defmt::Format`,
/// so the same `trace!("...{}...", HexBytes(...))` call site routes
/// correctly under either logging backend.
pub struct HexBytes<'a>(pub &'a [u8]);

impl fmt::Display for HexBytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

#[cfg(feature = "defmt")]
impl defmt::Format for HexBytes<'_> {
    fn format(&self, f: defmt::Formatter) {
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                defmt::write!(f, " ");
            }
            defmt::write!(f, "{:02X}", b);
        }
    }
}

/// Hex pretty printer that prints raw little-endian representation of block hash as a big-endian hex string that we commonly see
/// in bitcoin industry.
pub struct BlockHash<'a>(pub &'a [u8]);

impl fmt::Display for BlockHash<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0.iter().rev() {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

#[cfg(feature = "defmt")]
impl defmt::Format for BlockHash<'_> {
    fn format(&self, f: defmt::Formatter) {
        for b in self.0.iter().rev() {
            defmt::write!(f, "{:02x}", b);
        }
    }
}

/// Outbound command from a [`Handle`] handle to the server task. Replies
/// come back through [`Handle::reply`].
#[derive(Debug, Clone)]
pub enum SerialMessage {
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
    /// Stop dispatching work. On a push chip, in-flight responses still
    /// arrive through the always-armed read; a poll chip's ticker stops
    /// with the work, so results still latched in its nonce FIFO are not
    /// collected until work restarts.
    StopSendingWork,
    /// Ask whether the scheduler would dispatch work from the slots that
    /// hold a job. Answered from the session's work receivers without
    /// touching the chips, so it is valid while the chain sits in reset.
    WorkAvailable,
    /// Tell the server task to exit its loop.
    Terminate,
}

/// Reply from the server task to a [`Handle`] caller. The caller mutex
/// serialises issuers, so the single reply slot never interleaves.
#[derive(Debug, Clone, Copy)]
enum Reply {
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

/// The chip-side serial actor.
///
/// Construct as a `static`: every primitive inside is `const`-initialisable.
/// Callers send commands through the typed methods; the server task is
/// driven by [`Self::run`] on the same instance.
pub struct Handle {
    cmd: Channel<CriticalSectionRawMutex, (u32, SerialMessage), CMD_QUEUE_DEPTH>,
    /// Reply slot for the most recently answered command, tagged with the
    /// command's sequence number. The caller mutex serialises issuers so
    /// two callers cannot race on this single signal; the tag lets a
    /// caller discard the orphaned reply of a command whose issuer was
    /// cancelled between send and wait.
    reply: Signal<CriticalSectionRawMutex, (u32, Reply)>,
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
    /// [`Handle::run`].
    pool_weights: Watch<CriticalSectionRawMutex, [u32; crate::consts::MAX_POOL_SLOTS], 1>,
    /// The counters of this chain. The actor and the miner write them.
    stats: ChainStats,
    /// `true` while this actor is parked. Set and cleared by
    /// [`Handle::park_if_requested`]; read back by [`Handle::stand_down`]
    /// so an actor that dies mid-park still releases its
    /// parked count.
    parked: AtomicBool,
}

/// What the dispatch last saw of the pool's version grant.
#[derive(Default)]
struct VersionMaskWatch {
    /// The mask the last dispatched assignment granted.
    last: Option<u32>,
    /// Whether this chain was left idle by that grant.
    idle: bool,
}

/// The change of a chain between idle and working that a grant caused.
#[derive(Debug, PartialEq)]
enum MaskEdge {
    Idle,
    Usable,
}

impl VersionMaskWatch {
    /// Whether `mask` is a grant that the previous dispatch did not see.
    fn is_new(&mut self, mask: u32) -> bool {
        let new = self.last != Some(mask);
        self.last = Some(mask);
        new
    }

    /// The edge that a grant made, or `None` when the chain stays in the
    /// state it was in. A chain that starts on a usable grant has no edge.
    fn edge(&mut self, unsplittable: bool) -> Option<MaskEdge> {
        if self.idle == unsplittable {
            return None;
        }
        self.idle = unsplittable;
        Some(if unsplittable {
            MaskEdge::Idle
        } else {
            MaskEdge::Usable
        })
    }
}

/// [`Transport`] over the actor's UART. Frames written by the driver go
/// straight to the line; reads are bounded by the driver-supplied
/// timeout; the baud switch programs the driver-supplied rate verbatim —
/// each driver's host-rate hook already names a rate the host controller
/// can achieve, so no vendor rate mapping lives here.
struct SerialIo<'a, S> {
    serial: &'a mut S,
    /// Counts each read, write and flush error for the event of the
    /// chain, beside the log line of the error, and each frame that
    /// the driver wrote.
    stats: &'a ChainStats,
}

impl<S> Transport for SerialIo<'_, S>
where
    S: Read + Write + BaudRate,
{
    async fn write_all(&mut self, bytes: &[u8]) {
        trace!("TX ({} bytes): {}", bytes.len(), HexBytes(bytes));
        // A driver writes one frame in one call.
        match self.serial.write_all(bytes).await {
            Ok(()) => self.stats.add_tx_message(),
            Err(e) => {
                error!("Serial write error: {:?}", Debug2Format(&e));
                self.stats.add_uart_error();
            }
        }
    }

    async fn flush(&mut self) {
        if let Err(e) = self.serial.flush().await {
            error!("Serial flush error: {:?}", Debug2Format(&e));
            self.stats.add_uart_error();
        }
    }

    async fn read(&mut self, buf: &mut [u8], timeout_ms: u32) -> usize {
        // A read error is consumed and the read continues: serial drivers
        // queue line errors in order with the data, so a break or framing
        // error from an earlier event surfaces on whichever later read
        // pops it, with the bytes the caller wants behind it.
        //
        // `BufferedUart` reports one sticky RX error per read and masks
        // further RX interrupts until that read drains it, so this loops
        // at most once extra per real line event; a backend without that
        // interlock needs its own backoff here.
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return 0;
            };
            match with_timeout(remaining, self.serial.read(buf)).await {
                Ok(Ok(n)) => {
                    trace!("RX ({} bytes): {}", n, HexBytes(&buf[..n]));
                    return n;
                }
                Ok(Err(e)) => {
                    warn!("Serial read error: {:?}", Debug2Format(&e));
                    self.stats.add_uart_error();
                }
                Err(_) => return 0,
            }
        }
    }

    fn set_baud(&mut self, hz: u32) -> Result<(), BaudRateError> {
        if hz == 0 {
            error!("Refusing zero baud rate");
            return Err(BaudRateError);
        }
        info!("Serial baud rate changing to {}", hz);
        // The backend detail is logged here; the driver sees only the
        // opaque error and fails bring-up so the miner resets and
        // retries instead of mining on a misclocked line.
        if let Err(e) = self.serial.set_baudrate(hz) {
            error!("Serial baud switch failed: {:?}", Debug2Format(&e));
            return Err(BaudRateError);
        }
        Ok(())
    }

    async fn delay_ms(&mut self, ms: u32) {
        Timer::after(Duration::from_millis(u64::from(ms))).await;
    }
}

impl Handle {
    /// Construct a `Handle` for hashboard index `chain` of `chains` total
    /// chains the board wires up.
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
            parked: AtomicBool::new(false),
        }
    }

    /// One actor per chain of a machine with `N` chains, as the `static`
    /// a board owns: `static CHAINS: [Handle; N] = Handle::table();`.
    ///
    /// The repeat expression builds `N` actors that all claim chain
    /// zero, and the loop then writes each its own index. Only the index
    /// is assigned, so nothing the repeat built is overwritten whole and
    /// const evaluation has no value to drop.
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

    /// Pair each actor of a board's [`Self::table`] with the reset pin
    /// in the same position, in the shape [`crate::Miner::new`] takes.
    ///
    /// A board states its chain order once, as the order of `resets`,
    /// instead of writing an index per chain into a literal array of
    /// pairs. That literal is where a wiring slip can put one chain's
    /// actor against another's reset pin, which `Miner::new` then
    /// catches only at boot; here there is no index to get wrong.
    ///
    /// `array::map` applies in order, so element `chain` of the result
    /// pairs actor `chain` with reset pin `chain`.
    #[must_use]
    pub fn wire<R, const N: usize>(
        chains: &'static [Self; N],
        resets: [R; N],
    ) -> [(&'static Self, R); N] {
        let mut index = 0;
        resets.map(|reset| {
            let chain = &chains[index];
            index += 1;
            (chain, reset)
        })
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
    fn refresh_with(&self, hashrate: Hashrate) {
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

    /// Send the frequency of this chain the way [`Self::publish_presence`]
    /// sends its presence. The actor calls it where it confirms a
    /// frequency. It drops the series when the channel is full, because an
    /// actor that waits for the ingest task cannot park, and
    /// [`Self::publish`] sends the series again.
    fn publish_frequency(&self) {
        self.refresh();
        self.frequency().try_push();
    }

    /// Send a hashrate of zero for this chain alone, from an actor that
    /// parks. Every chain parks at the same moment and the requester keeps
    /// the ingest task from running, so the counters of every chain would
    /// overflow the metrics channel. The estimate of the chain stays,
    /// because a park can end after one flash write.
    fn publish_parked(&self) {
        self.refresh_with(Hashrate::default());
        self.hashrate(Hashrate::default()).try_push();
    }

    fn presence(&self) -> Metric {
        metric!(
            "hashboard_present",
            Flag(self.stats.presence().is_present())
        )
        .label(HASHBOARD_LABEL, self.index.slot())
        .constant()
    }

    fn frequency(&self) -> Metric {
        metric!("frequency_hertz", self.stats.frequency())
            .label(HASHBOARD_LABEL, self.index.slot())
            .constant()
    }

    fn hashrate(&self, rate: Hashrate) -> Metric {
        metric!("hashrate_hps", rate).label(HASHBOARD_LABEL, self.index.slot())
    }

    /// Send the counters of this chain to the readers of
    /// [`crate::Handle::chains`] and to the metrics store. The actor
    /// calls it every [`PUBLISH_INTERVAL`], because a chain counts a share
    /// far too often for a push on each change. Every series carries the
    /// `hashboard` label, and the pool work shares also carry the `pool`
    /// label. The presence and the frequency go with the counters, so the
    /// next publish repairs one that a full channel dropped.
    fn publish(&self, pool_slots: usize) {
        self.refresh();
        let stats = self.snapshot();
        let index = self.index.slot();
        self.presence().try_push();
        self.frequency().try_push();
        metric!("uart_desync_bytes", Count(u64::from(stats.desync_bytes)))
            .label(HASHBOARD_LABEL, index)
            .try_push();
        metric!("uart_errors", Count(u64::from(stats.uart_errors)))
            .label(HASHBOARD_LABEL, index)
            .try_push();
        metric!("uart_messages", Count(self.stats.tx_messages()))
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "tx")
            .try_push();
        metric!("uart_messages", Count(self.stats.rx_messages()))
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "rx")
            .try_push();
        self.hashrate(stats.hashrate).try_push();
        // The chain counts only the shares it found, so `valid` is the
        // one type of this series.
        metric!("hashboard_shares", stats.shares)
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "valid")
            .try_push();
        let limit = pool_slots.min(crate::consts::MAX_POOL_SLOTS);
        for (slot, shares) in stats.pool_shares.iter().take(limit).enumerate() {
            metric!("pool_work_shares", *shares)
                .label(HASHBOARD_LABEL, index)
                .label(POOL_LABEL, slot)
                .try_push();
        }
    }

    /// Take the caller mutex, push a command stamped with a fresh
    /// sequence number, and await the reply tagged with that same number.
    /// The mutex guarantees the reply slot belongs to this caller; the
    /// tag guards against cancellation. The miner races serial commands
    /// against SHUTDOWN and stop, so a caller can be dropped between `send`
    /// and its reply, leaving its command in flight; the server still
    /// answers it exactly once, and the next caller must discard that
    /// orphan rather than consume it as its own.
    async fn cmd_reply(&self, msg: SerialMessage) -> Reply {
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

    pub async fn terminate(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::Terminate).await)
    }

    /// Replace the scheduler's per-slot dispatch weights.
    ///
    /// Publishes to [`Self::pool_weights`] instead of sending a command,
    /// so it neither waits for a reply nor takes the caller mutex: the
    /// weights watcher must not sit behind a bring-up that runs for
    /// seconds. The actor applies them on its next pass through the loop,
    /// so a stopped chain picks them up when it next runs.
    pub fn set_pool_weights(&self, weights: [u32; crate::consts::MAX_POOL_SLOTS]) {
        self.pool_weights.sender().send(weights);
    }

    /// Re-arm the line at the chip's boot baud and clear pending work
    /// and driver state.
    pub async fn reset(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::Reset).await)
    }

    /// Reset and enumerate the chain, returning the chip count.
    pub async fn reset_and_enumerate(&self) -> u8 {
        match self.cmd_reply(SerialMessage::ResetEnumerate).await {
            Reply::Count(count) => count,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Configure the enumerated chain to its safe-boot operating point.
    pub async fn configure(&self) -> Result<(), ChipError> {
        match self.cmd_reply(SerialMessage::Configure).await {
            Reply::Freq(result) => result,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Read every chip's temperature and core voltage once. Reports
    /// `TimedOut` when no chip answered, which the miner treats as a
    /// failed bring-up step.
    pub async fn pvt_sweep(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::PvtSweep).await)
    }

    /// Program the hash-clock frequency.
    pub async fn set_frequency(&self, freq: Frequency) -> Result<(), ChipError> {
        match self.cmd_reply(SerialMessage::SetFrequency(freq)).await {
            Reply::Freq(result) => result,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Begin dispatching work at `period`.
    pub async fn start_sending_work(&self, period: Duration) -> Result<(), ErrorKind> {
        Self::unit(
            self.cmd_reply(SerialMessage::StartSendingWork(period))
                .await,
        )
    }

    /// Stop dispatching work.
    pub async fn stop_sending_work(&self) -> Result<(), ErrorKind> {
        Self::unit(self.cmd_reply(SerialMessage::StopSendingWork).await)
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
    pub async fn work_available(&self) -> bool {
        match self.cmd_reply(SerialMessage::WorkAvailable).await {
            Reply::Flag(available) => available,
            _ => unreachable!("BUG: serial reply variant mismatch"),
        }
    }

    /// Retires the worker: masks the chip-UART RX interrupt for good, then
    /// leaves the park with [`Park::leave`], which drops its live count.
    ///
    /// Once `run` returns nothing drains the UART, but the RX interrupt
    /// stays armed on the NVIC and a chip byte would still pend it —
    /// enough to wake the core out of the flash-pause `wfe` and fault it
    /// on suspended XIP. Masking removes that hazard for the rest of the
    /// image's life, which is what lets a flash write skip the park once
    /// [`Park::has_workers`] no longer counts this actor. The mask is
    /// published before the count so an observer cannot race an armed
    /// interrupt. If this actor was parked when it died, `leave` drops its
    /// parked count too and the `self.parked` flag is cleared, so
    /// a park request cannot wait forever on an actor that died mid-park.
    fn stand_down(&self, park: &Park, serial: &mut impl BaudRate) {
        serial.set_rx_irq_enabled(false);
        park.leave(self.parked.swap(false, Ordering::Release));
    }

    /// Publish this chain for the last time, from an actor that stops.
    /// The hashrate goes first, because no later publish decays it.
    fn publish_last(&self, pool_slots: usize) {
        self.stats.stop_hashrate();
        self.report_dropped_shares();
        self.publish(pool_slots);
    }

    /// Record the shares this chain dropped since the last call as one
    /// event.
    fn report_dropped_shares(&self) {
        let dropped = self.stats.take_dropped_shares();
        if dropped != 0 {
            crate::events::chain_shares_dropped(self.index.0, dropped);
        }
    }

    /// If a park was requested, park this actor until it is released and
    /// return `true`.
    ///
    /// Called at the top of the actor loop, before the select: `select4`
    /// is biased by arm order, so a continuously-ready UART read would
    /// starve the park arm forever if it were just another arm. Checking
    /// here first bounds the wait to at most one read. The poll path
    /// parks only between chunks, since cancelling mid-chunk could
    /// discard collected finds or interrupt a snapshot write, so a park
    /// whose timeout is shorter than a chunk fails closed.
    ///
    /// A bring-up command (`ResetEnumerate`, `Configure`) runs in
    /// `handle_command` to completion before a concurrent park is
    /// honoured, which can take seconds; `ubos-ota`'s
    /// `PARK_POLL_MAX_ATTEMPTS` budget is kept short for this reason,
    /// since sizing it to a multi-second bring-up would stall
    /// `embassy-net` on core 0 instead. The loop yields each iteration via
    /// `embassy_futures::yield_now`, so sibling chains on the same core
    /// reach their own park point and a test can drive it by polling the
    /// future manually.
    async fn park_if_requested(&self, park: &Park, serial: &mut impl BaudRate) -> bool {
        if !park.is_requested() {
            return false;
        }
        // A parked actor publishes nothing, so a reader would keep the
        // hashrate of the last publish for the whole park.
        self.publish_parked();
        // Mask the RX interrupt before acking the park. The requester runs a
        // flash erase/program with XIP suspended; a pending chip-UART RX
        // interrupt would otherwise wake this core out of the flash driver's
        // `wfe` pause and fault it fetching the pause loop from suspended
        // flash. Restored on release.
        serial.set_rx_irq_enabled(false);
        self.parked.store(true, Ordering::Release);
        park.enter();
        while park.is_requested() {
            embassy_futures::yield_now().await;
        }
        park.exit();
        self.parked.store(false, Ordering::Release);
        serial.set_rx_irq_enabled(true);
        true
    }

    /// Server entry point; see the module doc for the dispatch and
    /// accounting policy.
    ///
    /// Returns `Ok(())` when a [`SerialMessage::Terminate`] command was
    /// honoured, and `Err(BrokenPipe)` only on serial EOF; other read
    /// errors are absorbed inside the `SerialIo` transport and the read
    /// arm, so a transient FIFO overrun does not kill mining for the rest
    /// of the run.
    ///
    /// `board` and `driver` must describe the same chip: a caller wiring
    /// a board descriptor against the wrong driver panics on the assert
    /// below instead of tuning the wrong chip's frequency envelope.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    pub async fn run<S, C, const N: usize, const CHAINS: usize, Sch: Scheduler<N>>(
        &self,
        park: &'static Park,
        mut serial: S,
        session: &'static AsicSession<N, CHAINS>,
        board: &'static HashboardDescriptor,
        mut driver: C,
        mut scheduler: Sch,
        thermal: ubos_thermal::Handle,
    ) -> Result<(), ErrorKind>
    where
        S: Read + Write + BaudRate,
        C: ChipDriver,
    {
        // Every real wire-up points `board.chip` and `driver.descriptor()`
        // at the same chip static: the descriptors are `static`, never
        // `const`, so a reference into one resolves to a single fixed
        // address program-wide no matter how many `HashboardDescriptor`s
        // copy it. A caller pairing a board against a driver for a
        // different chip is a wiring bug, not a runtime condition.
        assert!(
            core::ptr::eq(board.chip, driver.descriptor()),
            "BUG: board descriptor and chip driver disagree on the chip"
        );
        // One receiver per pool slot; `dispatch_work` asks the scheduler
        // which cell to read at each work tick, so a pool switch needs no
        // participation from the stratum sessions.
        let mut work_receivers: [DynReceiver<'_, WorkAssignment>; N] =
            core::array::from_fn(|slot| {
                session
                    .work_receiver(slot)
                    .expect("BUG: AsicSession Watch must have a free receiver slot")
            });
        let mut registry = WorkRegistry::new(driver.work_slots());
        let mut work_ticker: Option<Ticker> = None;
        let mut poll_cadence: Option<PollCadence> = None;
        let mut sensor_laps = SensorLaps::default();
        let mut read_buf = [0u8; READ_CHUNK];
        // The version mask the last dispatched assignment granted, so a
        // grant this chain cannot split is reported once per grant
        // rather than once per work tick.
        let mut mask_watch = VersionMaskWatch::default();
        let mut pool_weights = self
            .pool_weights
            .receiver()
            .expect("BUG: a Handle's pool weights watch serves one actor");
        let mut park_wake = park.join();
        let stats = &self.stats;
        // A deadline and not a `Ticker`: a ticker fires once for every
        // interval that a park held this loop, and the chain would
        // publish that many times in a row when the park ends. Each
        // chain has its own phase in the interval, so the chains of a
        // machine never fill the metrics channel in one burst.
        let chains = u32::try_from(self.chains).unwrap_or(u32::MAX);
        let phase = PUBLISH_INTERVAL * u32::from(self.index.0) / chains;
        let mut publish_at = Instant::now() + PUBLISH_INTERVAL + phase;
        let mut publishes = 0u32;
        // The first values, so every series exists before the first
        // interval ends.
        self.publish(N);

        loop {
            // Honor a park request before the select; see park_if_requested.
            if self.park_if_requested(park, &mut serial).await {
                continue;
            }

            // Weights the pool watcher published since the last pass.
            // Read here rather than in a command, so the watcher never
            // waits on this actor; see `Handle::set_pool_weights`.
            if let Some(weights) = pool_weights.try_changed() {
                scheduler.set_weights(&weights);
            }

            // Checked here and not only as an arm, for the reason of
            // `park_if_requested`: a read that is always ready wins the
            // select on every pass.
            let now = Instant::now();
            if now >= publish_at {
                // Whole intervals, so the chain keeps its phase and a
                // park costs one publish.
                let late = now.saturating_duration_since(publish_at);
                let missed = late.as_ticks() / PUBLISH_INTERVAL.as_ticks();
                publish_at += PUBLISH_INTERVAL * u32::try_from(missed + 1).unwrap_or(u32::MAX);
                publishes += 1;
                if publishes == COUNT_EVENT_TICKS {
                    publishes = 0;
                    self.report_dropped_shares();
                }
                self.publish(N);
            }

            let result_mode = driver.result_mode();

            // Build the work-tick arm fresh each iteration. When work is
            // not enabled, this is a `Pending` future so the select only
            // waits on the other arms.
            let tick_arm = async {
                if let Some(t) = work_ticker.as_mut() {
                    t.next().await;
                } else {
                    core::future::pending::<()>().await;
                }
            };
            // Only readiness waits are cancellable. Once selected, a poll
            // chunk finishes and its results are processed before another
            // work tick, command or park can touch the driver.
            let result_arm = async {
                match result_mode {
                    ResultMode::Push => {
                        let outcome = serial.read(&mut read_buf).await.map_err(|e| e.kind());
                        ResultEvent::Read(outcome)
                    }
                    ResultMode::Poll { .. } => {
                        let Some(cadence) = poll_cadence.as_mut() else {
                            return core::future::pending::<ResultEvent>().await;
                        };
                        Timer::after(driver.poll_delay()).await;
                        ResultEvent::PollDue(cadence.next().await)
                    }
                }
            };
            let cmd_arm = self.cmd.receive();
            let park_arm = park_wake.changed();
            let publish_arm = Timer::at(publish_at);

            match select5(cmd_arm, park_arm, tick_arm, result_arm, publish_arm).await {
                // The deadline only wakes the loop. The check at its
                // top publishes.
                Either5::Fifth(()) => {}
                Either5::Third(()) => {
                    let mut io = SerialIo {
                        serial: &mut serial,
                        stats,
                    };
                    let dispatched = self
                        .dispatch_work(
                            &mut io,
                            &scheduler,
                            &mut driver,
                            &mut registry,
                            &mut work_receivers,
                            &mut mask_watch,
                        )
                        .await;
                    stats.set_active_pool(dispatched);
                }
                Either5::Fourth(ResultEvent::Read(Ok(0))) => {
                    error!("Serial port EOF");
                    crate::events::chain_serial_lost(self.index.0);
                    stats.set_failure(ChainFailure::LineLost);
                    stats.add_desync_bytes(driver.take_desync());
                    stats.add_rx_messages(driver.take_frames());
                    self.publish_last(N);
                    self.stand_down(park, &mut serial);
                    return Err(ErrorKind::BrokenPipe);
                }
                Either5::Fourth(ResultEvent::Read(Ok(n))) => {
                    let batch = driver.ingest(&read_buf[..n]);
                    Self::process_solutions(
                        &batch,
                        &registry,
                        session,
                        &mut scheduler,
                        &driver.difficulty_target(),
                        stats,
                    );
                    stats.add_desync_bytes(driver.take_desync());
                    stats.add_rx_messages(driver.take_frames());
                }
                Either5::Fourth(ResultEvent::Read(Err(kind))) => {
                    warn!("Serial read error: {:?} (recovering)", Debug2Format(&kind));
                    // A frame truncated by the fault must not splice with
                    // the bytes that follow it into a checksum-passing
                    // ghost; drop the driver's buffered partial frame.
                    driver.line_error();
                    stats.add_desync_bytes(driver.take_desync());
                    stats.add_rx_messages(driver.take_frames());
                    stats.add_uart_error();
                }
                Either5::Fourth(ResultEvent::PollDue(status_turn)) => {
                    let mut io = SerialIo {
                        serial: &mut serial,
                        stats,
                    };
                    if status_turn {
                        self.sensor_turn(&mut io, &mut driver, thermal, &mut sensor_laps)
                            .await;
                        driver.status_turn(&mut io).await;
                    }
                    let batch = driver.poll_results(&mut io).await;
                    Self::process_solutions(
                        &batch.solutions,
                        &registry,
                        session,
                        &mut scheduler,
                        &batch.difficulty,
                        stats,
                    );
                    if let Some(cadence) = poll_cadence.as_mut() {
                        cadence.progress = batch.progress;
                    }
                    stats.add_desync_bytes(driver.take_desync());
                    stats.add_rx_messages(driver.take_frames());
                }
                Either5::First((seq, msg)) => {
                    if let ControlFlow::Break(()) = self
                        .handle_command(
                            seq,
                            msg,
                            &mut serial,
                            &mut driver,
                            &mut work_ticker,
                            &mut poll_cadence,
                            &mut sensor_laps,
                            &mut registry,
                            &work_receivers,
                            &scheduler,
                            stats,
                            thermal,
                        )
                        .await
                    {
                        self.publish_last(N);
                        self.stand_down(park, &mut serial);
                        return Ok(());
                    }
                }
                Either5::Second(_requested) => {
                    // A park was requested while the worker was idle-blocked in
                    // the select. Just loop: the top-of-loop check performs the
                    // actual park, keeping the spin logic in one place.
                    // `serial.read` is cancel-safe, so dropping it here loses
                    // no data: the UART driver buffers incoming bytes in its
                    // ring buffer.
                }
            }
        }
    }

    /// Read the die temperature of `chip` and hand it to thermal, and
    /// answer whether the chip gave one.
    async fn sample_temperature(
        &self,
        io: &mut impl Transport,
        driver: &mut impl ChipDriver,
        thermal: ubos_thermal::Handle,
        chip: ChipAddress,
    ) -> bool {
        let Some(value) = driver.read_temperature(io, chip).await else {
            return false;
        };
        thermal.submit(ubos_thermal::Reading {
            source: ubos_thermal::TempSource::chip(self.index, chip),
            value,
        });
        true
    }

    /// Read the core voltage of `chip` and push it as its series.
    async fn sample_voltage(
        &self,
        io: &mut impl Transport,
        driver: &mut impl ChipDriver,
        chip: ChipAddress,
    ) {
        let Some(value) = driver.read_voltage(io, chip).await else {
            return;
        };
        metric!("chip_voltage_volts", value)
            .label(HASHBOARD_LABEL, self.index)
            .label(CHIP_ADDR_LABEL, chip.slot())
            .try_push();
    }

    /// The share of one status turn in the two laps over the die sensors.
    async fn sensor_turn(
        &self,
        io: &mut impl Transport,
        driver: &mut impl ChipDriver,
        thermal: ubos_thermal::Handle,
        laps: &mut SensorLaps,
    ) {
        if !driver.descriptor().reads_die_temp || laps.chips == 0 {
            return;
        }
        for _ in 0..laps.chips.div_ceil(TEMPERATURE_LAP_TURNS) {
            let chip = laps.next_temperature % laps.chips;
            self.sample_temperature(io, driver, thermal, ChipAddress::One(chip))
                .await;
            laps.next_temperature = (chip + 1) % laps.chips;
        }
        for _ in 0..laps.chips.div_ceil(VOLTAGE_LAP_TURNS) {
            let chip = laps.next_voltage % laps.chips;
            self.sample_voltage(io, driver, ChipAddress::One(chip))
                .await;
            laps.next_voltage = (chip + 1) % laps.chips;
        }
    }

    /// Read the die temperature and the core voltage of each of `chips`
    /// once, and answer whether a chip gave a temperature. A family with
    /// no die sensor has nothing to read, so the sweep passes.
    ///
    /// Thermal holds the reading of this sweep through the ramp that
    /// follows, so a chain that gave none must not ramp.
    async fn sensor_sweep(
        &self,
        io: &mut impl Transport,
        driver: &mut impl ChipDriver,
        thermal: ubos_thermal::Handle,
        chips: u8,
    ) -> bool {
        if !driver.descriptor().reads_die_temp {
            return true;
        }
        let mut answered = false;
        for chip in ChipAddress::range(usize::from(chips)) {
            answered |= self.sample_temperature(io, driver, thermal, chip).await;
            self.sample_voltage(io, driver, chip).await;
        }
        answered
    }

    /// Dispatch one work tick, returning the pool slot whose job went
    /// to the chain, or `None` when the tick dispatched nothing.
    ///
    /// `mask_watch` carries the grant the previous dispatch saw, so a
    /// grant this chain cannot split is reported once per grant rather
    /// than once per tick. `run` owns it, since it lives for one
    /// run of the actor rather than for the life of the handle.
    async fn dispatch_work<S, const N: usize, Sch: Scheduler<N>>(
        &self,
        io: &mut SerialIo<'_, S>,
        scheduler: &Sch,
        driver: &mut impl ChipDriver,
        registry: &mut WorkRegistry,
        work_receivers: &mut [DynReceiver<'_, WorkAssignment>; N],
        mask_watch: &mut VersionMaskWatch,
    ) -> Option<usize>
    where
        S: Read + Write + BaudRate,
    {
        // Ask the scheduler which slot to dispatch from this tick:
        // `evaluate` picks among the slots the availability mask marks as
        // holding work. `try_get` returns the slot's latest assignment
        // regardless of whether it changed since the last tick — the
        // chip is re-fed the current job every tick, picking up mid-job
        // target / merkle-root changes.
        let mut available: [bool; N] = core::array::from_fn(|i| work_receivers[i].contains_value());
        let (session_slot, assignment) = loop {
            let Some(slot) = scheduler.evaluate(&available) else {
                // Nothing dispatchable: every populated slot is either
                // excluded by the scheduler or empty. Skip the tick; the
                // select loop keeps servicing UART reads and commands.
                return None;
            };
            if let Some(assignment) = work_receivers[slot].try_get() {
                break (slot, assignment);
            }
            // The session, which may run on another core, cleared its
            // cell between the mask build and the read. Retry without
            // this slot.
            available[slot] = false;
        };

        // Narrow the pool's granted mask to this chain's own share
        // before building the job, so sibling chains on the same
        // machine never hash identical headers.
        let job_version = JobVersion::partitioned(
            assignment.version,
            assignment.version_mask,
            self.index,
            self.chains,
        );
        // A grant with fewer bits than the chain count needs leaves
        // every chain but the first with nothing to roll. Such a chain
        // would hash the headers chain 0 is already hashing, from the
        // same nonce start, and submit every share chain 0 submits, so
        // it is left idle instead: it can win the machine no hashrate
        // chain 0 is not already winning, and a pool counts what it
        // would send as duplicate shares.
        //
        // The version field is the only axis the chains are split on, so
        // there is nothing to fall back to here: the miner may vary only
        // the bits the pool granted, and moving a bit outside the grant
        // would have the pool rebuild a header the chain never hashed
        // and reject the share outright. Splitting `nonce_start` per
        // chain instead is what would put these chains back to work, and
        // is owed bench work; see `docs/ASIC.md`.
        //
        // The stratum clients end any session whose pool grants no
        // version rolling, so this catches only a grant too narrow for
        // the chain count. Reported at error level because the machine
        // loses the hashrate of every chain but the first, and once per
        // grant rather than once per work tick.
        let unsplittable = self.index.0 != 0 && self.chains > 1 && job_version.rolled_mask == 0;
        if mask_watch.is_new(assignment.version_mask) {
            match mask_watch.edge(unsplittable) {
                Some(MaskEdge::Idle) => crate::events::chain_version_mask_unusable(self.index.0),
                Some(MaskEdge::Usable) => crate::events::chain_version_mask_usable(self.index.0),
                None => {}
            }
            if unsplittable {
                error!(
                    "chain {}: the pool granted the version mask 0x{:08X}. It has too few bits for {} chains. This chain rolls no version bits, so it is left idle rather than hashing the same headers as chain 0 and submitting duplicate shares.",
                    self.index, assignment.version_mask, self.chains
                );
            }
        }
        if unsplittable {
            return None;
        }
        let work_id = registry.place(assignment, session_slot, job_version);
        let job = WorkJob {
            work_id,
            nonce_start: 0,
            nbits: assignment.nbits,
            ntime: assignment.ntime,
            version: job_version.version,
            version_mask: job_version.rolled_mask,
            merkle_root: assignment.merkle_root,
            prev_hash: assignment.prev_hash,
        };
        // No current driver returns an error from send_work — a raw write
        // failure surfaces one layer down in SerialIo — but the trait
        // allows a future family to refuse a job, so log and keep mining.
        if let Err(e) = driver.send_work(io, &job).await {
            error!("Failed to send work: {:?}", Debug2Format(&e));
            return None;
        }
        Some(session_slot)
    }

    /// Verify each solution against the chip's own difficulty target and the
    /// pool target, then submit the passing ones. Vendor-neutral: the
    /// header is rebuilt from the registry assignment and the
    /// driver-reported nonce, rolled version, and ntime offset, and the
    /// difficulty comes from the driver, since a chip family may filter
    /// harder than difficulty one to keep a slow link clear.
    fn process_solutions<const N: usize, const CHAINS: usize, Sch: Scheduler<N>>(
        batch: &[ChainSolution],
        registry: &WorkRegistry,
        session: &AsicSession<N, CHAINS>,
        scheduler: &mut Sch,
        difficulty: &[u8; 32],
        stats: &ChainStats,
    ) {
        for solution in batch {
            Self::process_solution(solution, registry, session, scheduler, difficulty, stats);
        }
    }

    fn process_solution<const N: usize, const CHAINS: usize, Sch: Scheduler<N>>(
        solution: &ChainSolution,
        registry: &WorkRegistry,
        session: &AsicSession<N, CHAINS>,
        scheduler: &mut Sch,
        difficulty: &[u8; 32],
        stats: &ChainStats,
    ) {
        let Some(slot) = registry.get(solution.work_id) else {
            warn!("No WorkAssignment for work_id={}", solution.work_id);
            return;
        };
        let assignment = &slot.assignment;

        // Merge the echo under the mask this chain was dispatched with,
        // which the registry kept from the dispatch. A driver may echo
        // only the rolled bits, or echo the whole field together with the
        // fixed bits. Either way the same header version is reconstructed.
        let version = slot.version.rolled(solution.version_bits);
        let ntime = assignment.ntime.wrapping_add(solution.ntime_offset);
        let hash = solution_hash(
            version,
            &assignment.prev_hash,
            &assignment.merkle_root,
            ntime,
            assignment.nbits,
            solution.nonce,
        );

        if !hash_meets_target(&hash, difficulty) {
            warn!(
                "nonce=0x{:08X} work_id={} below the chip's difficulty (hash={})",
                solution.nonce,
                solution.work_id,
                BlockHash(&hash)
            );
            return;
        }

        // Credit the solution against the chip's difficulty target so the
        // chain's hashrate and share counters reflect the actual chip work
        // rather than only pool-passing shares. Both weight by target, so
        // a harder difficulty makes each collected solution count for more.
        stats.record_share(difficulty, slot.session_slot);
        scheduler.accumulate_share(slot.session_slot);

        if !hash_meets_target(&hash, &assignment.target) {
            trace!(
                "nonce=0x{:08X} work_id={} below pool target (hash={})",
                solution.nonce,
                solution.work_id,
                BlockHash(&hash)
            );
            return;
        }

        info!(
            "Submitting share: pool {} nonce=0x{:08X} work_id={} ver_bits=0x{:08X}",
            slot.session_slot, solution.nonce, solution.work_id, solution.version_bits
        );

        // The pool checks the submitted bits against its own grant, not
        // this chain's narrowed slice: that echo style carries only
        // the rolled index and is missing the fixed bits the pool still
        // expects to see, so submit the reconstructed header version
        // masked back down to the full grant instead of the driver's
        // raw echo.
        let submitted = Solution {
            assignment_id: assignment.assignment_id,
            nonce: solution.nonce,
            ntime,
            version_bits: version & assignment.version_mask,
        };
        if !session.submit_solution(slot.session_slot, submitted) {
            warn!("AsicSession solutions full, dropping submission");
            stats.add_dropped_share();
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_command<S, const N: usize, Sch: Scheduler<N>>(
        &self,
        seq: u32,
        msg: SerialMessage,
        serial: &mut S,
        driver: &mut impl ChipDriver,
        work_ticker: &mut Option<Ticker>,
        poll_cadence: &mut Option<PollCadence>,
        sensor_laps: &mut SensorLaps,
        registry: &mut WorkRegistry,
        work_receivers: &[DynReceiver<'_, WorkAssignment>; N],
        scheduler: &Sch,
        stats: &ChainStats,
        thermal: ubos_thermal::Handle,
    ) -> ControlFlow<()>
    where
        S: Read + Write + BaudRate,
    {
        match msg {
            SerialMessage::Reset => {
                *work_ticker = None;
                *poll_cadence = None;
                *sensor_laps = SensorLaps::default();
                registry.reset();
                // Drain the desync tally before the reset below zeroes
                // it with the rest of the driver state, then reset the
                // driver to clear its parser and mask cache and re-arm
                // the line at the chip's boot baud.
                stats.add_desync_bytes(driver.take_desync());
                stats.add_rx_messages(driver.take_frames());
                driver.reset();
                stats.clear();
                let rate = driver.boot_uart_rate();
                let result = serial.set_baudrate(rate);
                match &result {
                    Ok(()) => info!("Serial reset to {} baud", rate),
                    Err(e) => error!("Serial reset baud switch failed: {:?}", Debug2Format(e)),
                }
                self.reply.signal((seq, Reply::Unit(result)));
                // The reset cleared the presence, the frequency and
                // the counters.
                self.publish(N);
            }
            SerialMessage::ResetEnumerate => {
                // This and Configure run the whole vendor bring-up inside
                // the command arm, so the core-1 park is unserviceable
                // until they return; see park_if_requested.
                let count = {
                    let mut io = SerialIo { serial, stats };
                    driver.reset_and_enumerate(&mut io).await
                };
                stats.add_desync_bytes(driver.take_desync());
                stats.add_rx_messages(driver.take_frames());
                // The count goes back to the miner, which stores it
                // with the presence it decides from it. Storing it here
                // as well would let the two disagree while the miner
                // retries a short chain.
                self.reply.signal((seq, Reply::Count(count)));
                *sensor_laps = SensorLaps::over(count);
            }
            SerialMessage::Configure => {
                let result = {
                    let mut io = SerialIo { serial, stats };
                    driver.configure(&mut io).await
                };
                if let Ok(frequency) = &result {
                    stats.set_frequency(*frequency);
                }
                let result = result.map(|_frequency| ());
                stats.add_desync_bytes(driver.take_desync());
                stats.add_rx_messages(driver.take_frames());
                self.reply.signal((seq, Reply::Freq(result)));
                if result.is_ok() {
                    self.publish_frequency();
                }
            }
            SerialMessage::PvtSweep => {
                let answered = {
                    let mut io = SerialIo { serial, stats };
                    self.sensor_sweep(&mut io, driver, thermal, sensor_laps.chips)
                        .await
                };
                stats.add_desync_bytes(driver.take_desync());
                stats.add_rx_messages(driver.take_frames());
                // A sweep that read nothing is reported as a timeout
                // rather than as success. The miner spends a bring-up
                // attempt on it, so a chain only reaches `Present` once
                // a chip has actually answered.
                let result = if answered {
                    Ok(())
                } else {
                    Err(ErrorKind::TimedOut)
                };
                self.reply.signal((seq, Reply::Unit(result)));
            }
            SerialMessage::SetFrequency(freq) => {
                let result = {
                    let mut io = SerialIo { serial, stats };
                    driver.set_frequency(&mut io, freq).await
                };
                stats.add_desync_bytes(driver.take_desync());
                stats.add_rx_messages(driver.take_frames());
                if result.is_ok() {
                    stats.set_frequency(freq);
                }
                self.reply.signal((seq, Reply::Freq(result)));
                if result.is_ok() {
                    self.publish_frequency();
                }
            }
            SerialMessage::StartSendingWork(period) => {
                *work_ticker = Some(Ticker::every(period));
                if let ResultMode::Poll { period } = driver.result_mode() {
                    *poll_cadence = Some(PollCadence::every(period));
                }
                self.reply.signal((seq, Reply::Unit(Ok(()))));
            }
            SerialMessage::StopSendingWork => {
                *work_ticker = None;
                *poll_cadence = None;
                self.reply.signal((seq, Reply::Unit(Ok(()))));
            }
            SerialMessage::Terminate => {
                self.reply.signal((seq, Reply::Unit(Ok(()))));
                return ControlFlow::Break(());
            }
            SerialMessage::WorkAvailable => {
                let held: [bool; N] = core::array::from_fn(|i| work_receivers[i].contains_value());
                self.reply
                    .signal((seq, Reply::Flag(scheduler.evaluate(&held).is_some())));
            }
        }
        ControlFlow::Continue(())
    }
}

/// Readiness on the poll path, or bytes read on the push path.
enum ResultEvent {
    Read(Result<usize, ErrorKind>),
    PollDue(bool),
}

/// Task shell that owns the UART and drives `chain` for the lifetime of
/// the firmware.
///
/// It never returns under normal operation: there is no SIGINT on bare
/// metal, so the actor only leaves its loop on a fatal serial error.
/// Rather than panic and reset the whole firmware, the shell then parks
/// so the rest of the system keeps running and a human can pull logs.
///
/// Each board owns a `static` array of `Handle`, one per hashboard
/// chain, built by [`Handle::table`], and passes it as `chains`. The
/// task pool takes its size from that array's length, so the two
/// cannot disagree, and [`crate::Miner::new`] checks each actor's own
/// index and chain count against the array before the machine mines.
///
/// `chain` is which entry of `chains` this instance of the task
/// drives. The session and
/// driver types are parameters rather than names in this crate, because
/// the board composes both: the session's capacity is a per-board
/// const, and which chip family a board drives is its own business.
/// The board builds the driver where it spawns the task and hands it
/// in, so whatever the driver needs at construction, a chip constant
/// or a reference to a board-owned store, is wired at the spawn site
/// and the shell's signature is the same on every board.
///
/// `scheduler` is the dispatch policy the actor consults: a board
/// states its own expression, [`crate::scheduler::RatioScheduler`] or
/// [`crate::scheduler::FeeScheduler`], which the shell evaluates once
/// per spawned chain.
#[macro_export]
macro_rules! chain_task {
    (
        chains = $chains:expr,
        $uart:ty,
        $session:ty,
        $board:expr,
        $driver:ty,
        scheduler = $scheduler:expr
    ) => {
        #[embassy_executor::task(pool_size = $chains.len())]
        pub async fn chain_task(
            chain: &'static ubos_mining::chain::Handle,
            park: &'static ubos_mining::Park,
            serial: $uart,
            session: &'static $session,
            driver: $driver,
            thermal: ubos_thermal::Handle,
        ) -> ! {
            /// Park interval after the actor's loop returns.
            const PARK_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(60);

            match chain
                .run(park, serial, session, $board, driver, $scheduler, thermal)
                .await
            {
                Ok(()) => defmt::info!("ubos-mining serial actor terminated cleanly"),
                Err(kind) => defmt::error!(
                    "ubos-mining serial actor exited: {:?}",
                    defmt::Debug2Format(&kind)
                ),
            }
            loop {
                embassy_time::Timer::after(PARK_INTERVAL).await;
            }
        }
    };
}
