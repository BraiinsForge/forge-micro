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

//! One chain of the machine: the [`Chain`] that owns its hardware and
//! the task that drives it.
//!
//! [`Handle`] is the other end, which the miner holds, and [`presence`]
//! is the decision table of the enumeration.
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
//!
//! # Chip driver and scheduler
//!
//! The serial actor is generic over the chip driver and the work scheduler,
//! both injected at spawn:
//!
//! - `ubos_asic::Bm13xxDriver::new(config::CHIP, config::BOARD.topology())`
//!   supplies the `BM13xx` frame layouts and reset timing for the chip
//!   that `config::CHIP` of the board names.
//! - [`crate::scheduler::RatioScheduler`] distributes generated work
//!   across the configured pool slots by a clamped deficit counter;
//!   `run_pool_weights_watcher` keeps its weights in sync with config.
//!   A board with a fee slot names `FeeScheduler` instead, which wraps
//!   it and holds the board's last slot at the fee's share
//!   (`docs/DEVFEE.md`).
//! - `config::BOARD` (`&HashboardDescriptor`) carries the chip-neutral
//!   hashboard facts the actor and tuner need.
//! - The `defaults` field of `config::BOARD` (`HashboardDefaults`) is what
//!   the config task builds a new config from.
//!
//! # UART baud-rate switching
//!
//! The chip boots at one baud rate and the host raises it after init. Each
//! `Chain` owns one full-duplex link that implements
//! `serial_baudrate::BaudRate`, and the platform crate of the board gives
//! the type of that link. A zero baud rate is rejected once in the actor,
//! since the setter divides by the rate and would otherwise panic.
//!
//! # Multiple chains and the core-1 park
//!
//! A board owns a static array of `chain::Handle`, one for each hashboard
//! chain. `chain::Handle::table()` builds the array, and it gives each handle
//! the index of its chain and the chain count of the board. Sibling chains
//! split the version mask by these two values, so they never hash identical
//! headers. Each handle holds the `ChainStats` of its chain.
//!
//! The board builds one `Chain` for each handle with `Chain::new`, and
//! `chain_task` owns it. The `Chain` holds the UART, the reset pin, the chip
//! driver, the scheduler and the work in flight. It tracks and publishes the hashrate,
//! the share count and the desync bytes of its chain.
//!
//! The miner holds the handle of each chain and commands the reset pin
//! through it. The `Reset` state and the rail cut wait
//! `ENTER_RESET_TIMEOUT` for each chain to enter reset and then go on,
//! because a chain whose task is parked, busy or ended answers late or
//! never. The rail cut is the safety path, so it then drops the rail.
//!
//! A consumer outside the miner reads the chains as a snapshot, through
//! [`crate::Handle::chains`]. `GET /api/info` carries a `chains` array with one entry
//! for each chain, so a single-chain board reports one entry and never a
//! phantom chain. The Hashboards card of the dashboard renders this array.
//!
//! A flash write that needs exclusive access to the chip UARTs calls
//! `request` on the board's `Park` and waits for `is_parked`, which is
//! `true` only once every live chain's actor has parked. Each actor's park
//! loop yields to the embassy executor on every iteration instead of
//! busy-spinning, so on a board with more than one chain pinned to the same
//! core, every actor gets a turn to reach its own park point.
//!
//! # The select loop
//!
//! The `select` loop of [`Chain::run`] has five arms: a work tick (periodic
//! work send via [`ChipDriver::send_work`]), a result arm (a UART read fed to
//! [`ChipDriver::ingest`] for push chips, or a poll ticker that
//! returns readiness for poll chips), the command queue of the handle (reset,
//! reset-and-enumerate, configure, sensor sweep, set-frequency, start work,
//! work-available query, enter reset, exit reset, enter work mode, record
//! failure), the
//! park signal, and the deadline of the next publish of its counters. The
//! miner is the only commander of a chain, so each command method of the
//! handle is private to `ubos-mining`. On dual-core boards every actor is pinned to Core 1 so the
//! network stack on Core 0 stays responsive; the shared session uses a
//! `CriticalSectionRawMutex`.
//!
//! A selected poll chunk runs to completion outside the select. Its
//! [`ubos_asic::PollBatch`] carries the snapshot's verification floor and says whether
//! more chips remain. The actor delivers the results before taking another
//! command or chunk. The driver retains its sweep cursor and closes the
//! snapshot only after the last chip. Commands and park requests take
//! priority between chunks; they never cancel a frame or discard a local
//! result batch. A park timeout shorter than a chunk fails closed.
//!
//! The poll ticker skips missed ticks after a slow sweep. [`ChipDriver::poll_delay`]
//! adds any remaining chip-specific wait before the next chunk, so a fast
//! sweep following a slow one cannot read a chip too early.
//!
//! # Die sensors
//!
//! The actor decides which chip it reads and when, and the seam only
//! reads the chip it names: "The operations" in [`ubos_asic::chain`].
//! Three items hold the cadence:
//!
//! | Rule | Item |
//! |------|------|
//! | The time of polling between two status turns | `STATUS_TURN_PERIOD` |
//! | The turns after which each temperature is read again | `TEMPERATURE_LAP_TURNS` |
//! | The turns after which each voltage is read again | `VOLTAGE_LAP_TURNS` |
//!
//! A status turn reads the two laps first and then gives the driver its
//! own turn, [`ChipDriver::status_turn`]. The miner asks for a read of
//! every chip right after `configure`, so the thermal loop has a reading
//! before the ramp.
//!
//! The actor gives each temperature to [`ubos_thermal::Handle::submit`] as
//! a reading of that chip, and pushes each core voltage as
//! `chip_voltage_volts`. A driver touches neither thermal nor the
//! metrics for these two readings.
//!
//! # A version grant with too few bits
//!
//! The split of the version mask is "Work dispatch and version rolling"
//! in [`ubos_asic::bm13xx`]. It needs as many bits of the grant as the
//! chain index takes: two bits for two or three chains. The client asks
//! for `min-bit-count: 2` in `mining.configure`, so a pool that supports
//! version rolling grants enough, and the split always works there.
//!
//! The stratum clients end a session whose pool grants no version
//! rolling, so the actor sees only a grant that is too narrow for the
//! chain count. Chain 0 keeps such a grant and every other chain gets
//! nothing to roll, so every chain would hash the same headers from the
//! same nonce start and submit each share once per chain, which the pool
//! counts as duplicates.
//!
//! A chain with nothing to roll is therefore left idle: `ubos-mining` skips
//! its work dispatch instead of sending it chain 0's job. The machine loses
//! no hashrate by this, because those chains could only repeat work chain 0
//! already does, and the pool sees one copy of each share rather than N.
//! `ubos-mining` logs the idle chain at error level, once per grant.
//!
//! The version field is the only axis the chains are split on, and there is
//! no fallback inside it: a miner may vary only the bits the pool granted,
//! so a chain that moved a bit outside the grant would have the pool
//! rebuild a header the chain never hashed and reject the share. The chains
//! do not split [`WorkJob::nonce_start`] between them instead: the chips of
//! one chain already divide a 16-bit nonce offset among themselves through
//! `ChipNonceOffsetReg`, and no measurement shows that a start for each
//! chain composes with that split and does not alias against it.

use core::fmt;
use core::ops::ControlFlow;

use embassy_futures::select::{Either5, select5};
use embassy_sync::watch::DynReceiver;
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use embedded_io::ErrorKind;
use embedded_io_async::{Error as _, Read, Write};
use mining_protocol::hashing::hash_meets_target;
use serial_baudrate::BaudRate;
use stratum_client::{AsicSession, Solution, WorkAssignment};
use ubos_asic::{
    BaudRateError, ChainSolution, ChipDriver, ChipError, JobVersion, PollProgress, ResultMode,
    Transport, WorkJob, solution_hash,
};
use ubos_core::index::ChipAddress;
use ubos_core::units::{Frequency, Hashrate};
use ubos_logging::{Debug2Format, error, info, trace, warn};
use ubos_machine::HashboardDescriptor;
use ubos_metrics::catalog::{CHIP_ADDR_LABEL, HASHBOARD_LABEL, POOL_LABEL, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Count;

use crate::stats::{ChainFailure, ChainStats};

mod handle;
pub mod presence;
#[cfg(test)]
#[path = "tests/chain.rs"]
mod tests;

use crate::park::Park;
use crate::registry::WorkRegistry;
use crate::reset::ResetPin;
use crate::scheduler::Scheduler;
pub use handle::Handle;
pub(crate) use handle::{Reply, SerialMessage};

/// How often a chain publishes its counters.
const PUBLISH_INTERVAL: Duration = Duration::from_secs(2);

/// The publishes of a chain between two reads of its dropped shares,
/// which is 60 seconds for a chain that no park and no long command
/// held. A chain behind a full pool queue can drop a share on each
/// publish, and an event for each one fills the event ring in minutes.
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

/// [`Transport`] over the UART of a chain, which it owns. Frames written by the driver go
/// straight to the line; reads are bounded by the driver-supplied
/// timeout; the baud switch programs the driver-supplied rate verbatim —
/// each driver's host-rate hook already names a rate the host controller
/// can achieve, so no vendor rate mapping lives here.
struct SerialIo<U> {
    serial: U,
    /// Counts each read, write and flush error for the event of the
    /// chain, beside the log line of the error, and each frame that
    /// the driver wrote.
    stats: &'static ChainStats,
}

impl<U> Transport for SerialIo<U>
where
    U: Read + Write + BaudRate,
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

/// The hardware of one chain: its UART, its reset pin, its chip driver,
/// its scheduler and the work in flight. The task of the chain owns it, so the line
/// has one writer and needs no lock.
pub struct Chain<U, R, D, S> {
    handle: &'static Handle,
    /// The hashboard the miner tunes this chain as.
    board: &'static HashboardDescriptor,
    io: SerialIo<U>,
    reset_pin: R,
    driver: D,
    scheduler: S,
    thermal: ubos_thermal::Handle,
    registry: WorkRegistry,
    /// The tick of the work dispatch, and `None` while no work goes out.
    work_ticker: Option<Ticker>,
    poll_cadence: Option<PollCadence>,
    sensor_laps: SensorLaps,
    /// The grant the previous dispatch saw, so a grant this chain cannot
    /// split is reported once per grant rather than once per work tick.
    mask_watch: VersionMaskWatch,
    /// When the counters go out next. A deadline and not a `Ticker`,
    /// because a ticker fires once for every interval that a park held
    /// the loop, and the chain would publish that many times in a row
    /// when the park ends.
    publish_at: Instant,
    /// Publishes since the last event of the dropped shares.
    publishes: u32,
}

impl<U, R, D, S> Chain<U, R, D, S>
where
    U: Read + Write + BaudRate,
    R: ResetPin,
    D: ChipDriver,
{
    /// The chain that `handle` commands, over `uart`, `reset_pin` and
    /// `driver`.
    ///
    /// `board` is the hashboard of the machine, and `scheduler` is the
    /// dispatch policy of the board: [`crate::scheduler::RatioScheduler`]
    /// or [`crate::scheduler::FeeScheduler`].
    pub fn new(
        handle: &'static Handle,
        board: &'static HashboardDescriptor,
        uart: U,
        reset_pin: R,
        driver: D,
        scheduler: S,
        thermal: ubos_thermal::Handle,
    ) -> Self {
        let registry = WorkRegistry::new(driver.work_slots());
        // Each chain has its own phase in the interval, so the chains of
        // a machine never fill the metrics channel in one burst.
        let chains = u32::try_from(handle.chains()).unwrap_or(u32::MAX);
        let phase = PUBLISH_INTERVAL * u32::from(handle.index().0) / chains;
        Self {
            handle,
            board,
            io: SerialIo {
                serial: uart,
                stats: handle.stats(),
            },
            reset_pin,
            driver,
            scheduler,
            thermal,
            registry,
            work_ticker: None,
            poll_cadence: None,
            sensor_laps: SensorLaps::default(),
            mask_watch: VersionMaskWatch::default(),
            publish_at: Instant::now() + PUBLISH_INTERVAL + phase,
            publishes: 0,
        }
    }

    /// Send the frequency of this chain, where the actor confirms one. A
    /// full channel drops the series, because an actor that waits for the
    /// ingest task cannot park, and [`Self::publish`] sends it again.
    fn publish_frequency(&self) {
        self.handle.refresh();
        self.handle.frequency().try_push();
    }

    /// Send a hashrate of zero for this chain alone, from an actor that
    /// parks, and keep its estimate, because a park can end after one
    /// flash write. Every chain parks at the same moment while the
    /// requester keeps the ingest task from running, so the counters of
    /// every chain would overflow the metrics channel.
    fn publish_parked(&self) {
        self.handle.refresh_with(Hashrate::default());
        self.handle.hashrate(Hashrate::default()).try_push();
    }

    /// Send the counters of this chain to the readers of
    /// [`crate::Handle::chains`] and to the metrics store, every
    /// [`PUBLISH_INTERVAL`] because a chain counts a share too often for
    /// a push on each change. The presence and the frequency go with the
    /// counters, so the next publish repairs one that a full channel
    /// dropped.
    fn publish(&self, pool_slots: usize) {
        self.handle.refresh();
        let stats = self.handle.snapshot();
        let index = self.handle.index().slot();
        self.handle.presence().try_push();
        self.handle.frequency().try_push();
        metric!("uart_desync_bytes", Count(u64::from(stats.desync_bytes)))
            .label(HASHBOARD_LABEL, index)
            .try_push();
        metric!("uart_errors", Count(u64::from(stats.uart_errors)))
            .label(HASHBOARD_LABEL, index)
            .try_push();
        metric!("uart_messages", Count(self.handle.stats().tx_messages()))
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "tx")
            .try_push();
        metric!("uart_messages", Count(self.handle.stats().rx_messages()))
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "rx")
            .try_push();
        self.handle.hashrate(stats.hashrate).try_push();
        metric!("hashboard_shares", stats.valid_shares)
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "valid")
            .try_push();
        metric!("hashboard_shares", stats.invalid_shares)
            .label(HASHBOARD_LABEL, index)
            .label(TYPE_LABEL, "invalid")
            .try_push();
        let limit = pool_slots.min(crate::consts::MAX_POOL_SLOTS);
        for (slot, shares) in stats.pool_shares.iter().take(limit).enumerate() {
            metric!("pool_work_shares", *shares)
                .label(HASHBOARD_LABEL, index)
                .label(POOL_LABEL, slot)
                .try_push();
        }
    }

    /// Publish this chain for the last time, from an actor that stops.
    /// The hashrate goes first, because no later publish decays it.
    fn publish_last(&self, pool_slots: usize) {
        self.handle.stats().stop_hashrate();
        self.report_dropped_shares();
        self.publish(pool_slots);
    }

    /// Record the shares this chain dropped since the last call as one
    /// event.
    fn report_dropped_shares(&self) {
        let dropped = self.handle.stats().take_dropped_shares();
        if dropped != 0 {
            crate::events::chain_shares_dropped(self.handle.index().0, dropped);
        }
    }

    /// Publish this chain when its interval ended, and report the
    /// dropped shares on each [`COUNT_EVENT_TICKS`]th publish.
    fn publish_if_due(&mut self, pool_slots: usize) {
        let now = Instant::now();
        if now < self.publish_at {
            return;
        }
        // Whole intervals, so the chain keeps its phase and a park costs
        // one publish.
        let late = now.saturating_duration_since(self.publish_at);
        let missed = late.as_ticks() / PUBLISH_INTERVAL.as_ticks();
        self.publish_at += PUBLISH_INTERVAL * u32::try_from(missed + 1).unwrap_or(u32::MAX);
        self.publishes += 1;
        if self.publishes == COUNT_EVENT_TICKS {
            self.publishes = 0;
            self.report_dropped_shares();
        }
        self.publish(pool_slots);
    }

    /// Move what the driver counted on the line since the last call to
    /// the counters of the chain.
    fn count_line(&mut self) {
        let stats = self.handle.stats();
        stats.add_desync_bytes(self.driver.take_desync());
        stats.add_rx_messages(self.driver.take_frames());
    }

    /// Retires the chain: masks the chip-UART RX interrupt for good, then
    /// leaves the park with [`Park::leave`], which drops its live count.
    ///
    /// Once `run` returns nothing drains the UART, but the RX interrupt
    /// stays armed on the NVIC and a chip byte would still pend it —
    /// enough to wake the core out of the flash-pause `wfe` and fault it
    /// on suspended XIP. Masking removes that hazard for the rest of the
    /// image's life, which is what lets a flash write skip the park once
    /// [`Park::has_workers`] no longer counts this chain. The mask is
    /// published before the count so an observer cannot race an armed
    /// interrupt. A chain stands down from its loop and never from inside
    /// a park, so it leaves no parked count behind.
    fn stand_down(&mut self, park: &Park) {
        self.io.serial.set_rx_irq_enabled(false);
        park.leave(false);
    }

    /// If a park was requested, park this actor until it is released and
    /// return `true`.
    ///
    /// Called at the top of the actor loop, before the select: the select
    /// is biased by arm order, so a continuously-ready UART read would
    /// starve the park arm forever if it were just another arm. Checking
    /// here first bounds the wait to at most one read. The poll path
    /// parks only between chunks, since cancelling mid-chunk could
    /// discard collected finds or interrupt a snapshot write, so a park
    /// whose timeout is shorter than a chunk fails closed.
    ///
    /// A bring-up command (`ResetEnumerate`, `Configure`) runs in
    /// [`Self::on_command`] to completion before a concurrent park is
    /// honoured, which can take seconds; `ubos-ota`'s
    /// `PARK_POLL_MAX_ATTEMPTS` budget is kept short for this reason,
    /// since sizing it to a multi-second bring-up would stall
    /// `embassy-net` on core 0 instead. The loop yields each iteration via
    /// `embassy_futures::yield_now`, so sibling chains on the same core
    /// reach their own park point and a test can drive it by polling the
    /// future manually.
    async fn park_if_requested(&mut self, park: &Park) -> bool {
        if !park.is_requested() {
            return false;
        }
        // A parked actor publishes nothing, so a reader would keep the
        // hashrate of the last publish for the whole park. The zero
        // stands until the next publish, so a park of one flash write
        // reads as no hashrate for up to `PUBLISH_INTERVAL`.
        self.publish_parked();
        // Mask the RX interrupt before acking the park. The requester runs a
        // flash erase/program with XIP suspended; a pending chip-UART RX
        // interrupt would otherwise wake this core out of the flash driver's
        // `wfe` pause and fault it fetching the pause loop from suspended
        // flash. Restored on release.
        self.io.serial.set_rx_irq_enabled(false);
        self.handle.set_parked(true);
        park.enter();
        while park.is_requested() {
            embassy_futures::yield_now().await;
        }
        park.exit();
        self.handle.set_parked(false);
        self.io.serial.set_rx_irq_enabled(true);
        true
    }

    /// Serve the chain until its line is lost; see the module doc for the
    /// dispatch and accounting policy.
    ///
    /// Every read error is absorbed inside the `SerialIo` transport and
    /// the read arm, so a transient FIFO overrun does not kill mining for
    /// the rest of the run. A test ends the run with a command, and it
    /// then returns `Ok(())`.
    ///
    /// CAUTION: the run consumes the chain, so a return drops the reset
    /// pin with it. The lines of the pin are then released while the
    /// rail can still be on, and no task can drive them again.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::BrokenPipe`] on a chip that pushes its results, when
    /// the serial line reports its end, a read of zero bytes.
    ///
    /// # Panics
    ///
    /// Panics when the board and the driver of [`Self::new`] describe two
    /// chips, so a board wired to the wrong driver does not tune the
    /// frequency envelope of another chip. Panics also when a second run
    /// takes the same [`Handle`] while the first is still running, or
    /// when `session` has no free receiver for a pool slot: each is a
    /// wiring bug of the board. Panics also when work starts on a driver
    /// that states a poll period of zero.
    pub async fn run<const N: usize, const CHAINS: usize>(
        mut self,
        park: &'static Park,
        session: &'static AsicSession<N, CHAINS>,
    ) -> Result<(), ErrorKind>
    where
        S: Scheduler<N>,
    {
        // Every real wire-up points `board.chip` and `driver.descriptor()`
        // at the same chip static: the descriptors are `static`, never
        // `const`, so a reference into one resolves to a single fixed
        // address program-wide no matter how many `HashboardDescriptor`s
        // copy it. A caller pairing a board against a driver for a
        // different chip is a wiring bug, not a runtime condition.
        assert!(
            core::ptr::eq(self.board.chip, self.driver.descriptor()),
            "BUG: board descriptor and chip driver disagree on the chip"
        );
        let handle = self.handle;
        // One receiver per pool slot; `dispatch_work` asks the scheduler
        // which cell to read at each work tick, so a pool switch needs no
        // participation from the stratum sessions.
        let mut work_receivers: [DynReceiver<'_, WorkAssignment>; N] =
            core::array::from_fn(|slot| {
                session
                    .work_receiver(slot)
                    .expect("BUG: AsicSession Watch must have a free receiver slot")
            });
        let mut read_buf = [0u8; READ_CHUNK];
        let mut pool_weights = handle
            .pool_weights
            .receiver()
            .expect("BUG: the pool weights watch of a handle serves one chain");
        let mut park_wake = park.join();
        // The first values, so every series exists before the first
        // interval ends.
        self.publish(N);

        loop {
            // Honor a park request before the select; see park_if_requested.
            if self.park_if_requested(park).await {
                continue;
            }

            // Weights the pool watcher published since the last pass.
            // Read here rather than in a command, so the watcher never
            // waits on this chain; see `Handle::set_pool_weights`.
            if let Some(weights) = pool_weights.try_changed() {
                self.scheduler.set_weights(&weights);
            }

            // Checked here and not only as an arm, for the reason of
            // `park_if_requested`: a read that is always ready wins the
            // select on every pass.
            self.publish_if_due(N);

            let event = {
                let result_mode = self.driver.result_mode();
                let work_ticker = &mut self.work_ticker;
                let poll_cadence = &mut self.poll_cadence;
                let serial = &mut self.io.serial;
                let driver = &self.driver;
                // When work is not enabled, this arm is a `Pending`
                // future, so the select only waits on the other arms.
                let tick_arm = async {
                    if let Some(ticker) = work_ticker.as_mut() {
                        ticker.next().await;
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
                let command_arm = handle.cmd.receive();
                let park_arm = park_wake.changed();
                let publish_arm = Timer::at(self.publish_at);
                select5(command_arm, park_arm, tick_arm, result_arm, publish_arm).await
            };

            match event {
                Either5::First((seq, command)) => {
                    if self
                        .on_command(seq, command, &work_receivers)
                        .await
                        .is_break()
                    {
                        self.publish_last(N);
                        self.stand_down(park);
                        return Ok(());
                    }
                }
                // A park was requested while the chain was idle-blocked in
                // the select. Just loop: the top-of-loop check performs the
                // actual park, keeping the spin logic in one place.
                // `serial.read` is cancel-safe, so dropping it here loses
                // no data: the UART driver buffers incoming bytes in its
                // ring buffer.
                Either5::Second(_requested) => {}
                Either5::Third(()) => {
                    let dispatched = self.dispatch_work(&mut work_receivers).await;
                    handle.stats().set_active_pool(dispatched);
                }
                Either5::Fourth(ResultEvent::Read(Ok(0))) => {
                    self.on_line_lost(N);
                    self.stand_down(park);
                    return Err(ErrorKind::BrokenPipe);
                }
                Either5::Fourth(ResultEvent::Read(Ok(n))) => {
                    self.on_bytes(&read_buf[..n], session);
                }
                Either5::Fourth(ResultEvent::Read(Err(kind))) => self.on_read_error(kind),
                Either5::Fourth(ResultEvent::PollDue(status_turn)) => {
                    self.on_poll(status_turn, session).await;
                }
                // The deadline only wakes the loop. The check at its
                // top publishes.
                Either5::Fifth(()) => {}
            }
        }
    }

    /// Record the end of the line and publish this chain for the last
    /// time.
    fn on_line_lost(&mut self, pool_slots: usize) {
        error!("Serial port EOF");
        crate::events::chain_serial_lost(self.handle.index().0);
        self.handle.stats().set_failure(ChainFailure::LineLost);
        self.count_line();
        self.publish_last(pool_slots);
    }

    /// Decode the bytes a push chip sent and credit the solutions in
    /// them.
    fn on_bytes<const N: usize, const CHAINS: usize>(
        &mut self,
        bytes: &[u8],
        session: &AsicSession<N, CHAINS>,
    ) where
        S: Scheduler<N>,
    {
        let batch = self.driver.ingest(bytes);
        let difficulty = self.driver.difficulty_target();
        self.process_solutions(&batch, session, &difficulty);
        self.count_line();
    }

    /// Recover the parser of the driver after a read error on the line.
    fn on_read_error(&mut self, kind: ErrorKind) {
        warn!("Serial read error: {:?} (recovering)", Debug2Format(&kind));
        // A frame truncated by the fault must not splice with the bytes
        // that follow it into a checksum-passing ghost; drop the driver's
        // buffered partial frame.
        self.driver.line_error();
        self.count_line();
        self.handle.stats().add_uart_error();
    }

    /// Collect one chunk of results from a poll chip, after the status
    /// reads when the poll is one that takes a status turn.
    async fn on_poll<const N: usize, const CHAINS: usize>(
        &mut self,
        status_turn: bool,
        session: &AsicSession<N, CHAINS>,
    ) where
        S: Scheduler<N>,
    {
        if status_turn {
            self.sensor_turn().await;
            self.driver.status_turn(&mut self.io).await;
        }
        let batch = self.driver.poll_results(&mut self.io).await;
        self.process_solutions(&batch.solutions, session, &batch.difficulty);
        if let Some(cadence) = self.poll_cadence.as_mut() {
            cadence.progress = batch.progress;
        }
        self.count_line();
    }

    /// Read the die temperature of `chip` and hand it to thermal, and
    /// answer whether the chip gave one.
    async fn sample_temperature(&mut self, chip: ChipAddress) -> bool {
        let Some(value) = self.driver.read_temperature(&mut self.io, chip).await else {
            return false;
        };
        self.thermal.submit(ubos_thermal::Reading {
            source: ubos_thermal::TempSource::chip(self.handle.index(), chip),
            value,
        });
        true
    }

    /// Read the core voltage of `chip` and push it as its series.
    async fn sample_voltage(&mut self, chip: ChipAddress) {
        let Some(value) = self.driver.read_voltage(&mut self.io, chip).await else {
            return;
        };
        metric!("chip_voltage_volts", value)
            .label(HASHBOARD_LABEL, self.handle.index())
            .label(CHIP_ADDR_LABEL, chip.slot())
            .try_push();
    }

    /// The share of one status turn in the two laps over the die sensors.
    async fn sensor_turn(&mut self) {
        let chips = self.sensor_laps.chips;
        if !self.driver.descriptor().reads_die_temp || chips == 0 {
            return;
        }
        for _ in 0..chips.div_ceil(TEMPERATURE_LAP_TURNS) {
            let chip = self.sensor_laps.next_temperature % chips;
            self.sample_temperature(ChipAddress::One(chip)).await;
            self.sensor_laps.next_temperature = (chip + 1) % chips;
        }
        for _ in 0..chips.div_ceil(VOLTAGE_LAP_TURNS) {
            let chip = self.sensor_laps.next_voltage % chips;
            self.sample_voltage(ChipAddress::One(chip)).await;
            self.sensor_laps.next_voltage = (chip + 1) % chips;
        }
    }

    /// Dispatch one work tick, returning the pool slot whose job went
    /// to the chain, or `None` when the tick dispatched nothing.
    async fn dispatch_work<const N: usize>(
        &mut self,
        work_receivers: &mut [DynReceiver<'_, WorkAssignment>; N],
    ) -> Option<usize>
    where
        S: Scheduler<N>,
    {
        let handle = self.handle;
        // Ask the scheduler which slot to dispatch from this tick:
        // `evaluate` picks among the slots the availability mask marks as
        // holding work. `try_get` returns the slot's latest assignment
        // regardless of whether it changed since the last tick — the
        // chip is re-fed the current job every tick, picking up mid-job
        // target / merkle-root changes.
        let mut available: [bool; N] = core::array::from_fn(|i| work_receivers[i].contains_value());
        let (session_slot, assignment) = loop {
            let Some(slot) = self.scheduler.evaluate(&available) else {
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
            handle.index(),
            handle.chains(),
        );
        // A chain with nothing to roll is left idle: see "A version
        // grant with too few bits" in the module doc. Reported at error
        // level because the machine loses the hashrate of every chain
        // but the first, and once per grant rather than once per work
        // tick.
        let unsplittable =
            handle.index().0 != 0 && handle.chains() > 1 && job_version.rolled_mask == 0;
        if self.mask_watch.is_new(assignment.version_mask) {
            let index = handle.index().0;
            match self.mask_watch.edge(unsplittable) {
                Some(MaskEdge::Idle) => crate::events::chain_version_mask_unusable(index),
                Some(MaskEdge::Usable) => crate::events::chain_version_mask_usable(index),
                None => {}
            }
            if unsplittable {
                error!(
                    "chain {}: the pool granted the version mask 0x{:08X}. It has too few bits for {} chains. This chain rolls no version bits, so it is left idle rather than hashing the same headers as chain 0 and submitting duplicate shares.",
                    handle.index(),
                    assignment.version_mask,
                    handle.chains()
                );
            }
        }
        if unsplittable {
            return None;
        }
        let work_id = self.registry.place(assignment, session_slot, job_version);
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
        let sent = self.driver.send_work(&mut self.io, &job).await;
        self.count_line();
        if let Err(e) = sent {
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
    fn process_solutions<const N: usize, const CHAINS: usize>(
        &mut self,
        batch: &[ChainSolution],
        session: &AsicSession<N, CHAINS>,
        difficulty: &[u8; 32],
    ) where
        S: Scheduler<N>,
    {
        for solution in batch {
            self.process_solution(solution, session, difficulty);
        }
    }

    fn process_solution<const N: usize, const CHAINS: usize>(
        &mut self,
        solution: &ChainSolution,
        session: &AsicSession<N, CHAINS>,
        difficulty: &[u8; 32],
    ) where
        S: Scheduler<N>,
    {
        let Some(slot) = self.registry.get(solution.work_id) else {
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
            self.handle.stats().record_invalid_share(difficulty);
            return;
        }

        // Credit the solution against the chip's difficulty target so the
        // chain's hashrate and share counters reflect the actual chip work
        // rather than only pool-passing shares. Both weight by target, so
        // a harder difficulty makes each collected solution count for more.
        self.handle
            .stats()
            .record_share(difficulty, slot.session_slot);
        self.scheduler.accumulate_share(slot.session_slot);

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
            self.handle.stats().add_dropped_share();
        }
    }

    /// Run one command of the miner and answer it. A command changes
    /// what readers see before its answer goes out, so the miner never
    /// reads the state from before its own command.
    async fn on_command<const N: usize>(
        &mut self,
        seq: u32,
        command: SerialMessage,
        work_receivers: &[DynReceiver<'_, WorkAssignment>; N],
    ) -> ControlFlow<()>
    where
        S: Scheduler<N>,
    {
        let reply = match command {
            SerialMessage::Reset => Reply::Unit(self.reset(N)),
            SerialMessage::ResetEnumerate => Reply::Count(self.enumerate().await),
            SerialMessage::Configure => Reply::Freq(self.configure().await),
            SerialMessage::PvtSweep => Reply::Unit(self.sensor_sweep().await),
            SerialMessage::SetFrequency(frequency) => {
                Reply::Freq(self.set_frequency(frequency).await)
            }
            SerialMessage::StartSendingWork(period) => {
                self.start_work(period);
                Reply::Unit(Ok(()))
            }
            SerialMessage::WorkAvailable => Reply::Flag(self.work_available(work_receivers)),
            SerialMessage::EnterReset => {
                self.reset_pin.enter_reset().await;
                // A chip in reset answers nothing, and each read of one
                // waits its timeout while the chain serves no park and
                // no command.
                self.poll_cadence = None;
                self.sensor_laps = SensorLaps::default();
                Reply::Unit(Ok(()))
            }
            SerialMessage::ExitReset => {
                self.reset_pin.exit_reset().await;
                Reply::Unit(Ok(()))
            }
            SerialMessage::Fail(failure) => {
                self.handle.stats().set_failure(failure);
                Reply::Unit(Ok(()))
            }
            SerialMessage::EnterWorkMode => {
                self.reset_pin.enter_work_mode().await;
                Reply::Unit(Ok(()))
            }
            #[cfg(test)]
            SerialMessage::Terminate => {
                self.handle.reply.signal((seq, Reply::Unit(Ok(()))));
                return ControlFlow::Break(());
            }
        };
        self.handle.reply.signal((seq, reply));
        ControlFlow::Continue(())
    }

    /// Stop the work, clear the driver and the counters, and re-arm the
    /// line at the boot baud of the chip.
    fn reset(&mut self, pool_slots: usize) -> Result<(), ErrorKind> {
        self.work_ticker = None;
        self.poll_cadence = None;
        self.sensor_laps = SensorLaps::default();
        self.registry.reset();
        // Before the reset of the driver, which zeroes its counts with
        // the rest of its state.
        self.count_line();
        self.driver.reset();
        self.handle.stats().clear();
        let rate = self.driver.boot_uart_rate();
        let result = self.io.serial.set_baudrate(rate);
        match &result {
            Ok(()) => info!("Serial reset to {} baud", rate),
            Err(e) => error!("Serial reset baud switch failed: {:?}", Debug2Format(e)),
        }
        // The reset cleared the presence, the frequency and the
        // counters.
        self.publish(pool_slots);
        result
    }

    /// Reset and enumerate the chips, and answer how many there are.
    ///
    /// This and [`Self::configure`] run the whole vendor bring-up, so
    /// the park of the core is unserviceable until they return; see
    /// [`Self::park_if_requested`]. The miner stores the count with the
    /// presence it decides from it, so the chain stores neither and the
    /// two cannot disagree while the miner retries a short chain.
    async fn enumerate(&mut self) -> u8 {
        let count = self.driver.reset_and_enumerate(&mut self.io).await;
        self.count_line();
        self.sensor_laps = SensorLaps::over(count);
        count
    }

    /// Configure the enumerated chips to their safe-boot operating
    /// point, and publish the frequency that leaves them at.
    async fn configure(&mut self) -> Result<(), ChipError> {
        let result = self.driver.configure(&mut self.io).await;
        self.count_line();
        let frequency = result?;
        self.handle.stats().set_frequency(frequency);
        self.publish_frequency();
        Ok(())
    }

    /// Read the die temperature and the core voltage of each enumerated
    /// chip once. A family with no die sensor has nothing to read, so
    /// its sweep passes.
    ///
    /// Thermal holds the dies of this sweep for the allowance of a first
    /// pass, so a sweep that no chip answered is a timeout and the
    /// miner spends a bring-up attempt on it.
    async fn sensor_sweep(&mut self) -> Result<(), ErrorKind> {
        if !self.driver.descriptor().reads_die_temp {
            return Ok(());
        }
        let mut answered = false;
        for chip in ChipAddress::range(usize::from(self.sensor_laps.chips)) {
            answered |= self.sample_temperature(chip).await;
            self.sample_voltage(chip).await;
        }
        self.count_line();
        if answered {
            Ok(())
        } else {
            Err(ErrorKind::TimedOut)
        }
    }

    /// Program the hash-clock frequency and publish it.
    async fn set_frequency(&mut self, frequency: Frequency) -> Result<(), ChipError> {
        let result = self.driver.set_frequency(&mut self.io, frequency).await;
        self.count_line();
        result?;
        self.handle.stats().set_frequency(frequency);
        self.publish_frequency();
        Ok(())
    }

    /// Begin dispatching work at `period`, and polling a poll chip for
    /// its results.
    fn start_work(&mut self, period: Duration) {
        self.work_ticker = Some(Ticker::every(period));
        if let ResultMode::Poll { period } = self.driver.result_mode() {
            self.poll_cadence = Some(PollCadence::every(period));
        }
    }

    /// Whether the scheduler would dispatch from the slots that hold a
    /// job.
    fn work_available<const N: usize>(
        &self,
        work_receivers: &[DynReceiver<'_, WorkAssignment>; N],
    ) -> bool
    where
        S: Scheduler<N>,
    {
        let held: [bool; N] = core::array::from_fn(|slot| work_receivers[slot].contains_value());
        self.scheduler.evaluate(&held).is_some()
    }
}

/// Readiness on the poll path, or bytes read on the push path.
enum ResultEvent {
    Read(Result<usize, ErrorKind>),
    PollDue(bool),
}

/// Task shell that drives one chain of the board for the lifetime of
/// the firmware, and the type `Chain` of the chains it takes.
///
/// It never returns under normal operation: there is no SIGINT on bare
/// metal, so the chain only leaves its loop on a fatal serial error.
/// Rather than panic and reset the whole firmware, the shell then parks
/// so the rest of the system keeps running and a human can pull logs.
///
/// Each board owns a `static` array of [`Handle`], one per hashboard
/// chain, built by [`Handle::table`], and passes it as `chains`. The
/// task pool takes its size from that array's length, so the two
/// cannot disagree.
///
/// The UART, the reset pin, the session, the driver and the scheduler are types of the
/// board, because a task cannot be generic: the capacity of the session
/// is a per-board const, and which chip family a board drives is its own
/// business. The board builds each chain with [`Chain::new`] where it
/// spawns the task, so whatever the driver needs at construction is
/// wired at the spawn site.
#[macro_export]
macro_rules! chain_task {
    (
        chains = $chains:expr,
        $uart:ty,
        $reset:ty,
        $session:ty,
        $driver:ty,
        $scheduler:ty
    ) => {
        /// One chain of this board.
        pub type Chain = ubos_mining::Chain<$uart, $reset, $driver, $scheduler>;

        #[embassy_executor::task(pool_size = $chains.len())]
        pub async fn chain_task(
            chain: Chain,
            park: &'static ubos_mining::Park,
            session: &'static $session,
        ) -> ! {
            /// Park interval after the loop of the chain returns.
            const PARK_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(60);

            match chain.run(park, session).await {
                Ok(()) => defmt::info!("ubos-mining chain terminated cleanly"),
                Err(kind) => {
                    defmt::error!("ubos-mining chain exited: {:?}", defmt::Debug2Format(&kind))
                }
            }
            loop {
                embassy_time::Timer::after(PARK_INTERVAL).await;
            }
        }
    };
}
