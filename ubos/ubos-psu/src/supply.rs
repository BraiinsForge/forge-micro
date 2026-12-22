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

//! The PSU task and the handle every other task reaches it through.
//!
//! [`PowerSupply`] and [`Handle`] share this module because the task is
//! the only consumer of the handle's commands and the only writer of the
//! state the handle reads, so that state stays private to the pair.

use core::pin::pin;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_sync::watch::{Receiver, Watch};
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
use ubos_core::take_once::TakeOnce;
use ubos_core::units::{Power, Temperature, Voltage};
use ubos_events::Cause;
use ubos_metrics::catalog::{PSU_POWER, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Flag;
use ubos_thermal::{Reading, TempSource};

use crate::{
    BusFault, CommandError, Error, FaultKind, ModelString, PsuDescriptor, PsuDriver, PsuFailure,
    StatusFlags, StatusHold, VoltageSource,
};

#[cfg(test)]
#[path = "tests/supply.rs"]
mod tests;

#[cfg(any(test, feature = "test-util"))]
mod test_util;

type CSMutex = CriticalSectionRawMutex;

/// The `type` label of the wall power gauge.
const WALL_LABEL: &str = "input";
/// The `type` label of the rail power gauge.
const RAIL_LABEL: &str = "output";

/// One PSU sample, published at the end of every round of reads. Its
/// values are those of one round, read [`READ_INTERVAL`] apart. A round
/// with a failed read republishes the last good values with
/// `sensor_fault` set, so consumers see a stable reading beside the fault.
#[derive(Clone, Copy)]
pub struct PsuReading {
    /// Wall power: what the supply draws on its input. `None` for a
    /// supply that does not measure it.
    pub wall_power: Option<Power>,
    /// Rail power: what the supply delivers to the hashboard rail. `None`
    /// for a supply that does not measure it.
    pub rail_power: Option<Power>,
    /// Voltage the rail was last set to. Zero before the first
    /// successful command.
    pub output_voltage_set: Voltage,
    /// Voltage observed on the output rail. Comparing against
    /// `output_voltage_set` exposes droop or sense-line loss.
    pub output_voltage_measured: Voltage,
    /// When the oldest read of these values began, in milliseconds since
    /// boot, so a sample dated after a command was measured after it.
    pub timestamp_ms: u64,
    /// True when one or more reads of this round failed and the values
    /// above are the last successful sample carried forward.
    pub sensor_fault: bool,
}

/// Subscriber capacity for the reading watch. [`Handle::current`] peeks
/// without taking a slot.
const WATCH_CAPACITY: usize = 4;

/// Per-task subscription returned by [`Handle::subscribe`].
pub type PsuSubscription = Receiver<'static, CSMutex, PsuReading, WATCH_CAPACITY>;

/// A command the PSU task carries out on the driver.
enum Command {
    Enable,
    Disable,
    SetVoltage(Voltage),
}

/// The voltage a successful command asked for and the voltage the supply
/// landed on, which differ by up to one step of the supply.
#[derive(Clone, Copy)]
struct Setpoint {
    requested: Voltage,
    landed: Voltage,
}

/// Ends a caller's turn on the handle when the caller returns or is
/// dropped, by moving the awaited sequence number past its own.
///
/// A caller dropped before the PSU task took its command would otherwise
/// leave an enable or a voltage write queued, and the task would start it
/// ahead of the rail cut that follows a stop.
struct Turn<'a> {
    awaited: &'a AtomicU32,
    seq: u32,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.awaited
            .store(self.seq.wrapping_add(1), Ordering::SeqCst);
    }
}

/// The state behind the [`Handle`]: the commands and replies that pass
/// between the callers and the PSU task, and every fact that task records.
struct Link {
    commands: Channel<CSMutex, (u32, Command), 1>,
    /// One reply slot, tagged with the sequence number of the command it
    /// answers, see [`Handle::command`].
    reply: Signal<CSMutex, (u32, Result<(), CommandError>)>,
    /// Sequence number of the command a caller awaits, or of the next
    /// command while no caller waits. The PSU task starts a command only
    /// while its number is the awaited one.
    awaited: AtomicU32,
    /// Serialises callers. Two callers at once would share the one queue
    /// slot and the one reply slot, and the second would move the awaited
    /// number while the first still waits on it.
    caller: Mutex<CSMutex, ()>,
    reading: Watch<CSMutex, PsuReading, WATCH_CAPACITY>,
    setpoint: Watch<CSMutex, Setpoint, 1>,
    /// See [`Handle::is_rail_cut`].
    rail_cut: AtomicBool,
    model: Watch<CSMutex, ModelString, 1>,
}

static STATE: Link = Link::new();

static TAKEN: TakeOnce = TakeOnce::new("psu");

/// The one way into a running PSU: commands go to [`PowerSupply::run`],
/// and every fact that task records comes back out.
///
/// A firmware takes it once with [`Handle::take`] and passes a copy to
/// each task that reaches the PSU.
///
/// A board with no supply takes the handle and spawns no task. A read
/// then answers `None` and a command waits.
#[derive(Clone, Copy)]
pub struct Handle(());

/// The right to run the task of the PSU.
///
/// [`PowerSupply::run`] borrows it, so a firmware that gives it to one
/// task cannot give it to a second.
pub struct Runner(());

impl Link {
    const fn new() -> Self {
        Self {
            commands: Channel::new(),
            reply: Signal::new(),
            awaited: AtomicU32::new(0),
            caller: Mutex::new(()),
            reading: Watch::new(),
            setpoint: Watch::new(),
            rail_cut: AtomicBool::new(false),
            model: Watch::new(),
        }
    }
}

impl Handle {
    /// The firmware's one PSU handle and the runner of its task. A second
    /// call panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> (Runner, Self) {
        TAKEN.take();
        (Runner(()), Self(()))
    }

    /// Send `command` stamped with the awaited sequence number and await
    /// the reply tagged with that same number.
    ///
    /// The miner races PSU commands against SHUTDOWN and stop, so a caller can
    /// be dropped between the send and its reply. A command the task has
    /// started by then is still carried out and answered once, unless it
    /// is stuck, and the next caller discards that orphan rather than
    /// taking it as its own.
    /// A command still queued is skipped by the task, so the task starts
    /// only a command somebody awaits.
    async fn command(&self, command: Command) -> Result<(), CommandError> {
        let _serial = STATE.caller.lock().await;
        let seq = STATE.awaited.load(Ordering::SeqCst);
        STATE.reply.reset();
        // Declared after the caller lock, so the awaited number moves on
        // while the lock is still held and the next caller reads its own.
        let _turn = Turn {
            awaited: &STATE.awaited,
            seq,
        };
        STATE.commands.send((seq, command)).await;
        loop {
            let (reply_seq, reply) = STATE.reply.wait().await;
            if reply_seq == seq {
                return reply;
            }
        }
    }

    /// Enable the output rail.
    ///
    /// # Errors
    ///
    /// The driver's error, with its bus error reduced to the kind.
    pub async fn enable(&self) -> Result<(), CommandError> {
        self.command(Command::Enable).await
    }

    /// Disable the output rail.
    ///
    /// # Errors
    ///
    /// The driver's error, with its bus error reduced to the kind.
    pub async fn disable(&self) -> Result<(), CommandError> {
        self.command(Command::Disable).await
    }

    /// Set the rail to `voltage`, or to the nearest value the supply can
    /// produce. [`Handle::commanded_voltage`] answers `voltage` from then
    /// on, and [`PsuReading::output_voltage_set`] carries the value the
    /// supply landed on.
    ///
    /// # Errors
    ///
    /// The driver's error, with its bus error reduced to the kind.
    pub async fn set_voltage(&self, voltage: Voltage) -> Result<(), CommandError> {
        self.command(Command::SetVoltage(voltage)).await
    }

    /// The voltage the last successful [`Handle::set_voltage`] asked for,
    /// or `None` before one. A caller compares its next request with this
    /// value, because the supply can land a request on a nearby step. The
    /// value stays as it is while the rail is disabled, and is `None`
    /// again once a command was dropped as stuck, so the next request is
    /// written whatever it asks for.
    #[must_use]
    pub fn commanded_voltage(&self) -> Option<Voltage> {
        STATE.setpoint.try_get().map(|setpoint| setpoint.requested)
    }

    /// Whether the supply confirmed a rail cut and no enable has started
    /// since. An enable ends the cut when it starts, because one that
    /// fails or is dropped as stuck may still have turned the rail on.
    #[must_use]
    pub fn is_rail_cut(&self) -> bool {
        STATE.rail_cut.load(Ordering::SeqCst)
    }

    /// Most recent published reading, or `None` if the PSU task has not
    /// completed a first successful round yet.
    #[must_use]
    pub fn current(&self) -> Option<PsuReading> {
        STATE.reading.try_get()
    }

    /// Per-task subscription to the readings. Call once per consumer task
    /// before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the underlying `Watch` has no free receiver slots.
    #[must_use]
    pub fn subscribe(&self) -> PsuSubscription {
        STATE
            .reading
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// Detected PSU model, or `None` before the driver identified one.
    #[must_use]
    pub fn model(&self) -> Option<ModelString> {
        STATE.model.try_get()
    }
}

/// A board's PSU: the driver that the PSU task calls for the commands of
/// the [`Handle`]. The set voltage and the model are recorded where the
/// driver answers rather than by each caller.
pub struct PowerSupply<P> {
    driver: P,
    /// How often the supply needs its heartbeat, from its descriptor.
    heartbeat_period: Option<embassy_time::Duration>,
    seen: Seen,
}

/// What a round measured when its two power reads and its voltage read
/// all succeeded.
#[derive(Clone, Copy)]
struct Sample {
    /// When the first read of the sample began.
    since: embassy_time::Instant,
    /// `None` for a supply that does not measure its input.
    wall_power: Option<Power>,
    /// `None` for a supply that does not measure its rail.
    rail_power: Option<Power>,
    output_voltage: Voltage,
}

/// What the PSU task has seen of its supply, which each read and each
/// pulse reads and records. It names no driver, so one copy of its code
/// serves every board.
struct Seen {
    /// The read that the next tick makes.
    next: Read,
    /// What the reads of the round so far measured.
    round: Round,
    /// The last fully successful sample, republished with a fault flag
    /// when a later round fails.
    last_known: Option<Sample>,
    /// The flags of the last status read that succeeded, so each fault
    /// event fires on an edge of its flag and not on every round.
    status: StatusFlags,
    /// Whether the fall of a flag of this driver is the end of its fault.
    status_hold: StatusHold,
    /// The status reads that failed in sequence, so the lost PSU is
    /// recorded once and its return is known.
    failed_status_reads: u8,
    /// The temperature reads that failed in sequence, so the lost sensor
    /// is recorded once and its return is known.
    failed_temperature_reads: u8,
    /// Set from a failed pulse to the next good one, so a heartbeat that
    /// stays down is recorded once.
    heartbeat_lost: bool,
    /// Set once the driver has named its model, or has answered that it
    /// has none on a round whose read succeeded, so a supply that reports
    /// no model is asked once.
    model_settled: bool,
}

impl<P: PsuDriver> PowerSupply<P> {
    /// A supply over `driver`, which `descriptor` describes. The first
    /// call into the driver comes from [`PowerSupply::run`].
    #[must_use]
    pub fn new<B>(driver: P, descriptor: &PsuDescriptor<B>) -> Self {
        let seen = Seen::new(driver.status_hold());
        Self {
            driver,
            heartbeat_period: descriptor.heartbeat_period,
            seen,
        }
    }

    /// Run the PSU forever: carry out each command from the [`Handle`],
    /// make one read of the supply every [`READ_INTERVAL`], and send the
    /// heartbeat every [`PsuDescriptor::heartbeat_period`]. The read of
    /// the temperature of a supply that has a sensor goes to `thermal`.
    ///
    /// The select takes the first ready arm in this order, so a command
    /// runs ahead of a heartbeat that is due, and both run ahead of a
    /// read. A command or a read still running [`COMMAND_GRACE`] after a
    /// command queued behind it is dropped, so a rail cut waits that long
    /// at most. A heartbeat runs to its end, because a pulse cut short is
    /// a missed one, and the bus of the driver ends each of its transfers.
    pub async fn run(&mut self, _runner: &mut Runner, thermal: ubos_thermal::Handle) -> ! {
        let mut ticker = embassy_time::Ticker::every(READ_INTERVAL);
        let mut heartbeat = self.heartbeat_period.map(embassy_time::Ticker::every);
        loop {
            let beat = async {
                match heartbeat.as_mut() {
                    Some(heartbeat) => {
                        heartbeat.next().await;
                        // One pulse follows a pulse that a long command
                        // held past its time, and not one for each tick
                        // that it missed.
                        heartbeat.reset();
                    }
                    None => core::future::pending().await,
                }
            };
            match select3(STATE.commands.receive(), beat, ticker.next()).await {
                Either3::First(command) => self.answer(command).await,
                Either3::Second(()) => {
                    let pulse = self.driver.heartbeat().await;
                    self.seen
                        .record_heartbeat(pulse.err().map(|error| PsuFailure::from(&error)));
                }
                // A read that was dropped for a command recorded nothing,
                // so the next tick makes the same read.
                Either3::Third(()) => {
                    let _ = finish(self.read_next(thermal)).await;
                    // One read follows a tick that a long call held past
                    // its time, and the next one is a full tick behind it.
                    ticker.reset();
                }
            }
        }
    }

    /// Carry out a command its caller still awaits, and answer it.
    ///
    /// A command whose caller was dropped while it was queued is skipped,
    /// so a rail cut never waits behind a write nobody started. A newer
    /// command queues behind a running one only once the caller of the
    /// running one was dropped, so a command dropped as stuck has nobody
    /// to answer.
    async fn answer(&mut self, (seq, command): (u32, Command)) {
        if seq != STATE.awaited.load(Ordering::SeqCst) {
            return;
        }
        let Some(reply) = finish(self.execute(command)).await else {
            // A call dropped as stuck may have reached the supply, so the
            // rail is no longer known to be where the last command set it.
            STATE.setpoint.sender().clear();
            return;
        };
        STATE.reply.signal((seq, reply));
    }

    /// Carry out one command on the driver and record what it changed.
    async fn execute(&mut self, command: Command) -> Result<(), CommandError> {
        match command {
            Command::Enable => {
                STATE.rail_cut.store(false, Ordering::SeqCst);
                self.driver.enable().await.map_err(Error::reduce)
            }
            Command::Disable => {
                self.driver.disable().await.map_err(Error::reduce)?;
                STATE.rail_cut.store(true, Ordering::SeqCst);
                Ok(())
            }
            Command::SetVoltage(requested) => {
                let landed = self
                    .driver
                    .set_voltage(requested)
                    .await
                    .map_err(Error::reduce)?;
                STATE.setpoint.sender().send(Setpoint { requested, landed });
                Ok(())
            }
        }
    }

    /// Make the one read of this tick, record it, and move on to the
    /// read of the next tick. The reads of a round are [`READ_INTERVAL`]
    /// apart, so a command waits behind one read at most and never behind
    /// a round of them.
    ///
    /// The driver call is the one await and every record comes behind it,
    /// so a read that is dropped has recorded nothing. A gauge is dropped
    /// when the metrics channel is full, so a rail command never waits on
    /// the reader of the channel, and the next round pushes the gauge
    /// again. A status flag the supply clears on read is pushed by the one
    /// round that read it, and the fault event carries it when that gauge
    /// is dropped.
    async fn read_next(&mut self, thermal: ubos_thermal::Handle) {
        let seen = &mut self.seen;
        match seen.next {
            Read::Temperature => {
                let temperature = self.driver.read_temperature().await;
                seen.record_temperature(thermal, temperature);
            }
            Read::WallPower => {
                let since = embassy_time::Instant::now();
                let power = self.driver.read_wall_power().await;
                seen.round.since = Some(since);
                seen.round.wall_power = PowerAnswer::of(WALL_LABEL, power);
            }
            Read::RailPower => {
                let power = self.driver.read_rail_power().await;
                seen.round.rail_power = PowerAnswer::of(RAIL_LABEL, power);
            }
            Read::OutputVoltage => {
                let voltage = self.driver.read_output_voltage().await;
                seen.round.output_voltage =
                    publish_voltage(Some(voltage), self.driver.voltage_source());
            }
            Read::SecondaryVoltage => {
                let voltage = self.driver.read_secondary_voltage().await;
                publish_voltage(voltage, VoltageSource::Feedback);
            }
            Read::Status => {
                let status = self.driver.read_status().await;
                // A supply that has named its model, or has none, is not
                // asked again.
                let model = if seen.model_settled {
                    None
                } else {
                    self.driver.model()
                };
                seen.end_round(status, model);
            }
        }
        seen.next = seen.next.following();
    }
}

/// Run a driver call to its end. Once a command queues behind it the
/// call has [`COMMAND_GRACE`] left, and `None` answers for a call
/// dropped at the end of it.
async fn finish<T>(call: impl Future<Output = T>) -> Option<T> {
    let mut call = pin!(call);
    match select(call.as_mut(), STATE.commands.ready_to_receive()).await {
        Either::First(output) => Some(output),
        Either::Second(()) => embassy_time::with_timeout(COMMAND_GRACE, call).await.ok(),
    }
}

/// One read of the supply. A round makes each of them once, in this
/// order, one for each tick of [`READ_INTERVAL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Temperature,
    WallPower,
    RailPower,
    OutputVoltage,
    SecondaryVoltage,
    Status,
}

impl Read {
    /// The reads of one round.
    const COUNT: u64 = 6;

    /// The read of the next tick. The status read is the last of a round,
    /// and the round is recorded behind it.
    const fn following(self) -> Self {
        match self {
            Self::Temperature => Self::WallPower,
            Self::WallPower => Self::RailPower,
            Self::RailPower => Self::OutputVoltage,
            Self::OutputVoltage => Self::SecondaryVoltage,
            Self::SecondaryVoltage => Self::Status,
            Self::Status => Self::Temperature,
        }
    }
}

/// What the reads of one round measured so far. A read that failed left
/// its value out.
#[derive(Default)]
struct Round {
    /// When the wall power read began, which is the first read of a
    /// sample.
    since: Option<embassy_time::Instant>,
    wall_power: Option<PowerAnswer>,
    rail_power: Option<PowerAnswer>,
    output_voltage: Option<Voltage>,
}

/// What a power read of a round answered.
#[derive(Clone, Copy)]
enum PowerAnswer {
    /// The supply has no monitor on this power.
    Unmeasured,
    Measured(Power),
}

impl PowerAnswer {
    /// The answer of a driver read that gave `power`, labelled `kind` in
    /// the gauge and the log, or `None` for a read that failed.
    fn of<E: core::fmt::Debug>(
        kind: &'static str,
        power: Result<Option<Power>, Error<E>>,
    ) -> Option<Self> {
        match power.transpose() {
            None => Some(Self::Unmeasured),
            Some(power) => publish_power(kind, power).map(Self::Measured),
        }
    }
}

impl From<PowerAnswer> for Option<Power> {
    fn from(answer: PowerAnswer) -> Self {
        match answer {
            PowerAnswer::Unmeasured => None,
            PowerAnswer::Measured(power) => Some(power),
        }
    }
}

impl Seen {
    /// The record of a supply that no call has reached yet.
    fn new(status_hold: StatusHold) -> Self {
        Self {
            next: Read::Temperature,
            round: Round::default(),
            last_known: None,
            status: StatusFlags::default(),
            status_hold,
            failed_status_reads: 0,
            failed_temperature_reads: 0,
            heartbeat_lost: false,
            model_settled: false,
        }
    }

    /// End a round behind its status read: publish its reading, record
    /// the status, and take the `model` that the driver names.
    ///
    /// A read of the output that succeeded ran the init of the driver,
    /// which is where it identifies its part, so its answer on such a
    /// round is final. The wall power read is no such proof, because a
    /// supply with no part for it answers with no call to its device.
    fn end_round<E: BusFault>(
        &mut self,
        status: Result<StatusFlags, Error<E>>,
        model: Option<ModelString>,
    ) {
        let round = core::mem::take(&mut self.round);
        if !self.model_settled {
            let initialized = matches!(round.rail_power, Some(PowerAnswer::Measured(_)))
                || round.output_voltage.is_some();
            self.model_settled = initialized || model.is_some();
            if let Some(model) = model {
                STATE.model.sender().send(model);
            }
        }
        let sample = match round {
            Round {
                since: Some(since),
                wall_power: Some(wall_power),
                rail_power: Some(rail_power),
                output_voltage: Some(output_voltage),
            } => Some(Sample {
                since,
                wall_power: wall_power.into(),
                rail_power: rail_power.into(),
                output_voltage,
            }),
            _ => None,
        };
        self.publish_reading(sample);
        self.record_status(status);
    }

    /// Publish the reading of a round from its `sample`. A round with a
    /// failed read has no sample and republishes the last good one with
    /// the fault flag, so a consumer keeps a stable reading beside the
    /// flag.
    fn publish_reading(&mut self, sample: Option<Sample>) {
        let set_voltage = STATE
            .setpoint
            .try_get()
            .map_or(Voltage::from_mv(0), |setpoint| setpoint.landed);
        let sensor_fault = sample.is_none();
        self.last_known = sample.or(self.last_known);
        let Some(sample) = self.last_known else {
            return;
        };
        STATE.reading.sender().send(PsuReading {
            wall_power: sample.wall_power,
            rail_power: sample.rail_power,
            output_voltage_set: set_voltage,
            output_voltage_measured: sample.output_voltage,
            timestamp_ms: sample.since.as_millis(),
            sensor_fault,
        });
    }

    /// Record the temperature that a read measured: submit a good one to thermal
    /// when it is measured, as every producer of a reading does, and record
    /// a sensor that stops and starts to answer. A supply with no sensor
    /// answers `None`, which records nothing.
    fn record_temperature<E: BusFault>(
        &mut self,
        thermal: ubos_thermal::Handle,
        temperature: Option<Result<Temperature, Error<E>>>,
    ) {
        let Some(temperature) = temperature else {
            return;
        };
        match temperature {
            Ok(value) => {
                if self.failed_temperature_reads >= COMMS_LOST_ROUNDS {
                    crate::events::psu_temperature_restored();
                }
                self.failed_temperature_reads = 0;
                thermal.submit(Reading {
                    source: TempSource::Psu,
                    value,
                });
            }
            Err(error) => {
                ubos_logging::debug!(
                    "psu temperature read failed: {:?}",
                    ubos_logging::Debug2Format(&error),
                );
                self.failed_temperature_reads = self.failed_temperature_reads.saturating_add(1);
                if self.failed_temperature_reads == COMMS_LOST_ROUNDS {
                    crate::events::psu_temperature_lost(PsuFailure::from(&error));
                }
            }
        }
    }

    /// Record the result of a pulse, on the edges alone.
    fn record_heartbeat(&mut self, failure: Option<PsuFailure>) {
        match (failure, self.heartbeat_lost) {
            (Some(cause), false) => crate::events::psu_heartbeat_lost(cause),
            (None, true) => crate::events::psu_heartbeat_restored(),
            _ => {}
        }
        self.heartbeat_lost = failure.is_some();
    }

    /// Record the status that ends a round: push its gauges, record a fault
    /// event on each edge of a flag that tells of its fault, and record a
    /// supply that stops and starts to answer.
    fn record_status<E: BusFault>(&mut self, status: Result<StatusFlags, Error<E>>) {
        match status {
            Ok(flags) => {
                if self.failed_status_reads >= COMMS_LOST_ROUNDS {
                    crate::events::psu_comms_restored();
                }
                self.failed_status_reads = 0;
                for kind in FaultKind::ALL {
                    let raised = flags.has(kind);
                    // One series for each status flag of the supply, 1 while
                    // the flag is raised.
                    metric!("psu_status", Flag(raised))
                        .label("flag", kind.word())
                        .try_push();
                    // On the edges alone: a supply can latch its rail off
                    // in hardware, so a trip must not be silent, but every
                    // round would spam.
                    match (self.status.has(kind), raised) {
                        (false, true) => crate::events::psu_fault_raised(kind),
                        (true, false) if self.status_hold == StatusHold::WhileReported => {
                            crate::events::psu_fault_cleared(kind);
                        }
                        _ => {}
                    }
                }
                self.status = flags;
            }
            Err(error) => {
                ubos_logging::warn!(
                    "psu status read failed: {:?}",
                    ubos_logging::Debug2Format(&error),
                );
                // A failed init never ends and has its own event, so it
                // is no lost answer.
                if matches!(error, Error::InitFailed(_)) {
                    return;
                }
                self.failed_status_reads = self.failed_status_reads.saturating_add(1);
                if self.failed_status_reads == COMMS_LOST_ROUNDS {
                    crate::events::psu_comms_lost(PsuFailure::from(&error));
                }
            }
        }
    }
}

/// Push the gauge of a power that a read measured, under its `kind`, or
/// log the read that failed. Answers the power of a read that succeeded.
fn publish_power<E: core::fmt::Debug>(
    kind: &'static str,
    power: Result<Power, Error<E>>,
) -> Option<Power> {
    match power {
        Ok(power) => {
            ubos_logging::info!("psu sensors: {}={} mW", kind, power.mw());
            metric!(PSU_POWER, power).label(TYPE_LABEL, kind).try_push();
            Some(power)
        }
        Err(error) => {
            ubos_logging::error!(
                "psu {} power read failed: {:?}",
                kind,
                ubos_logging::Debug2Format(&error),
            );
            None
        }
    }
}

/// Push the gauge of a rail voltage that a read measured, tagged with its
/// `source`, or log the read that failed. A board with no such read
/// answers `None`, which pushes nothing. The gauge of the set voltage
/// follows once a command has set the rail. Answers the voltage of a read
/// that succeeded.
fn publish_voltage<E: core::fmt::Debug>(
    voltage: Option<Result<Voltage, Error<E>>>,
    source: VoltageSource,
) -> Option<Voltage> {
    let voltage = match voltage? {
        Ok(voltage) => {
            publish_measured_voltage(voltage, source);
            Some(voltage)
        }
        Err(error) => {
            ubos_logging::error!(
                "psu {} voltage read failed: {:?}",
                source.label(),
                ubos_logging::Debug2Format(&error),
            );
            None
        }
    };
    if let Some(setpoint) = STATE.setpoint.try_get() {
        metric!("psu_set_voltage_volts", setpoint.landed).try_push();
    }
    voltage
}

/// How long a round of reads takes, which is how often each series of the
/// supply gets a value. Matches the host runner, so the Prometheus series
/// rates are comparable across targets.
pub const POWER_STATS_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(2);

/// The time between two reads of a round. A supply that has no part for
/// a read still has its tick, so a round takes [`POWER_STATS_INTERVAL`] on
/// every board.
pub const READ_INTERVAL: embassy_time::Duration =
    embassy_time::Duration::from_millis(POWER_STATS_INTERVAL.as_millis() / Read::COUNT);

/// The failed status reads in sequence that record a lost PSU, one for
/// each round. One failed read is a disturbed bus, and a supply that is
/// gone fails each of them.
const COMMS_LOST_ROUNDS: u8 = 3;

/// How long a driver call may still run once a command has queued behind
/// it. One bus transfer ends well inside it, so only a stuck call or a
/// long step such as a device init is dropped.
pub const COMMAND_GRACE: embassy_time::Duration = embassy_time::Duration::from_millis(100);

/// Push a measured voltage of the output rail under the `type` of its
/// source, so a board that reads the rail from the supply and from a
/// separate monitor keeps them as distinct series under one name.
fn publish_measured_voltage(voltage: Voltage, source: VoltageSource) {
    metric!("psu_voltage_volts", voltage)
        .label(TYPE_LABEL, source.label())
        .try_push();
}

/// The whole of a firmware's `psu` module: the `'static` storage of the
/// [`PowerSupply`], which owns its driver, `init`, and the PSU task.
///
/// Takes the type of the builder that the PSU descriptor of the machine
/// holds, and the type of what the firmware hands that builder. A
/// `static` needs both spelled, and a builder that is not the one of the
/// machine does not compile at the call of `init`.
#[macro_export]
macro_rules! psu {
    ($builder:ty, $io:ty) => {
        /// The driver that the builder of this machine's PSU builds.
        pub type BoardPsu = <$builder as $crate::PsuBuilder<$io>>::Driver;

        static PSU: static_cell::StaticCell<$crate::PowerSupply<BoardPsu>> =
            static_cell::StaticCell::new();

        /// Build the driver that `descriptor` names over `io`, and the
        /// `PowerSupply` over it, whose handle every other task takes.
        #[must_use]
        pub fn init(
            descriptor: &$crate::PsuDescriptor<$builder>,
            io: $io,
        ) -> &'static mut $crate::PowerSupply<BoardPsu> {
            let driver = $crate::PsuBuilder::build(descriptor.builder, descriptor, io);
            PSU.init($crate::PowerSupply::new(driver, descriptor))
        }

        $crate::psu_task!(BoardPsu);
    };
}

/// Task shell around [`PowerSupply::run`]. Takes the board's driver
/// type, because a task cannot be generic.
#[macro_export]
macro_rules! psu_task {
    ($psu:ty) => {
        #[embassy_executor::task]
        pub async fn psu_task(
            psu: &'static mut ubos_psu::PowerSupply<$psu>,
            mut runner: ubos_psu::Runner,
            thermal: ubos_thermal::Handle,
        ) -> ! {
            psu.run(&mut runner, thermal).await
        }
    };
}
