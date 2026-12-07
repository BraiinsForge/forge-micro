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
use portable_atomic::{AtomicU32, Ordering};
use ubos_core::take_once::TakeOnce;
use ubos_core::units::{Power, Temperature, Voltage};
use ubos_events::Cause;
use ubos_metrics::catalog::{PSU_POWER, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Flag;
use ubos_thermal::{Reading, TempSource};

use crate::{
    CommandError, Error, FaultKind, ModelString, PsuDescriptor, PsuDriver, PsuFailure, StatusFlags,
    StatusHold, VoltageSource,
};

#[cfg(test)]
#[path = "tests/supply.rs"]
mod tests;

type CSMutex = CriticalSectionRawMutex;

/// One PSU sample, published on every poll. A failed poll republishes the
/// last good values with `sensor_fault` set, so consumers see a stable
/// reading beside the fault.
#[derive(Clone, Copy)]
pub struct PsuReading {
    /// Input-side power (DC-DC primary).
    pub input_power: Power,
    /// Output-side power (hashboard rail).
    pub output_power: Power,
    /// Voltage the rail was last set to. Zero before the first
    /// successful command.
    pub output_voltage_set: Voltage,
    /// Voltage observed on the output rail. Comparing against
    /// `output_voltage_set` exposes droop or sense-line loss.
    pub output_voltage_measured: Voltage,
    /// Milliseconds since boot.
    pub timestamp_ms: u64,
    /// True when one or more reads on this poll failed and the values
    /// above are the last successful sample carried forward.
    pub sensor_fault: bool,
}

/// Subscriber capacity for the reading watch. [`Handle::current`] peeks
/// without taking a slot.
const WATCH_CAPACITY: usize = 4;

/// Per-task subscription returned by [`Handle::subscribe`].
pub type PsuSubscription = Receiver<'static, CSMutex, PsuReading, WATCH_CAPACITY>;

/// Whether the hashboard rail is on, as the PSU task last drove it.
///
/// A rail the task cannot vouch for reads [`RailState::On`], so a consumer
/// that cools the board keeps cooling it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailState {
    Off,
    On,
}

/// What the rail reads before the first command, when the task has
/// driven nothing and so cannot vouch for a rail that is off.
const RAIL_BEFORE_COMMANDS: RailState = RailState::On;

/// Subscriber capacity for the rail watch, one slot for the cooling task.
/// [`Handle::rail`] peeks without taking a slot.
const RAIL_WATCH_CAPACITY: usize = 1;

/// Per-task subscription returned by [`Handle::subscribe_rail`].
pub type RailSubscription = Receiver<'static, CSMutex, RailState, RAIL_WATCH_CAPACITY>;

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
    model: Watch<CSMutex, ModelString, 1>,
    /// Holds a value from the start, so [`Handle::rail`] always has an
    /// answer. A receiver taken before the first edge waits for it, and
    /// one taken later is first answered the state it finds.
    rail: Watch<CSMutex, RailState, RAIL_WATCH_CAPACITY>,
}

static STATE: Link = Link::new();

static TAKEN: TakeOnce = TakeOnce::new("psu");

/// The one way into a running PSU: commands go to [`PowerSupply::run`],
/// and every fact that task records comes back out.
///
/// A firmware takes it once with [`Handle::take`] and passes a copy to
/// each task that reaches the PSU.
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
            model: Watch::new(),
            rail: Watch::new_with(RAIL_BEFORE_COMMANDS),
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

    /// Enable the output rail. [`Handle::rail`] answers
    /// [`RailState::On`] from the moment the PSU task starts the command,
    /// whatever the driver answers.
    ///
    /// # Errors
    ///
    /// The driver's error, with its bus error reduced to the kind.
    pub async fn enable(&self) -> Result<(), CommandError> {
        self.command(Command::Enable).await
    }

    /// Disable the output rail. [`Handle::rail`] answers
    /// [`RailState::Off`] once the driver has confirmed the cut, and keeps
    /// its answer when the command fails.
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

    /// Most recent published reading, or `None` if the PSU task has not
    /// completed a first successful poll yet.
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

    /// Whether the rail is on. It reads [`RailState::On`] before the
    /// first command.
    #[must_use]
    pub fn rail(&self) -> RailState {
        // The watch holds a value from its construction, so the
        // fallback is never read.
        STATE.rail.try_get().unwrap_or(RAIL_BEFORE_COMMANDS)
    }

    /// Per-task subscription to the edges of the rail state. Its first
    /// change answers the present state when an edge came before the
    /// call. Call once per consumer task before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the underlying `Watch` has no free receiver slots.
    #[must_use]
    pub fn subscribe_rail(&self) -> RailSubscription {
        STATE
            .rail
            .receiver()
            .expect("BUG: rail receiver slots exhausted; raise RAIL_WATCH_CAPACITY")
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
pub struct PowerSupply<P: 'static> {
    driver: &'static P,
    /// How often the supply needs its heartbeat, from its descriptor.
    heartbeat_period: Option<embassy_time::Duration>,
}

/// What a poll measured when its two power reads and its voltage read
/// all succeeded.
#[derive(Clone, Copy)]
struct Sample {
    input_power: Power,
    output_power: Power,
    output_voltage: Voltage,
}

/// What one poll or one pulse hands the next.
struct Poll {
    /// Where the temperature of the supply goes when a poll reads it.
    thermal: ubos_thermal::Handle,
    /// The last fully successful sample, republished with a fault flag
    /// when a later poll fails.
    last_known: Option<Sample>,
    /// The flags of the last status read that succeeded, so each fault
    /// event fires on an edge of its flag and not on every poll.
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
    /// Cleared once the driver reports itself terminated, which it never
    /// recovers from.
    live: bool,
    /// Set once the driver has named its model, or has answered that it
    /// has none on a poll whose read succeeded, so a supply that reports
    /// no model is asked once.
    model_settled: bool,
}

impl<P: PsuDriver> PowerSupply<P> {
    /// A supply over `driver`, which `descriptor` describes. The first
    /// call into the driver comes from [`PowerSupply::run`].
    #[must_use]
    pub const fn new<B>(driver: &'static P, descriptor: &PsuDescriptor<B>) -> Self {
        Self {
            driver,
            heartbeat_period: descriptor.heartbeat_period,
        }
    }

    /// Run the PSU forever: carry out each command from the [`Handle`],
    /// poll every [`POWER_STATS_INTERVAL`], and send the heartbeat every
    /// [`PsuDescriptor::heartbeat_period`]. A poll submits the temperature
    /// of a supply that has a sensor to `thermal`.
    ///
    /// A poll stops between its calls for a queued command and runs again
    /// once that command is answered. A call still running
    /// [`COMMAND_GRACE`] after a command queued behind it is dropped, so a
    /// rail cut waits that long at most. A heartbeat has
    /// [`HEARTBEAT_TIMEOUT`] instead, because a pulse cut short is a missed
    /// one.
    pub async fn run(&self, _runner: &mut Runner, thermal: ubos_thermal::Handle) -> ! {
        let mut ticker = embassy_time::Ticker::every(POWER_STATS_INTERVAL);
        let mut heartbeat = self.heartbeat_period.map(embassy_time::Ticker::every);
        let mut poll = Poll {
            thermal,
            last_known: None,
            status: StatusFlags::default(),
            status_hold: self.driver.status_hold(),
            failed_status_reads: 0,
            failed_temperature_reads: 0,
            heartbeat_lost: false,
            live: true,
            model_settled: false,
        };
        // Set while a poll that stopped for a command has still to run.
        let mut poll_due = false;
        loop {
            let beat = async {
                match heartbeat.as_mut() {
                    Some(heartbeat) => {
                        heartbeat.next().await;
                        // As for the poll, one pulse follows a held one.
                        heartbeat.reset();
                    }
                    None => core::future::pending().await,
                }
            };
            let poll_tick = async {
                if !poll_due {
                    ticker.next().await;
                }
            };
            // The select takes the first ready arm in this order, so a
            // poll that is due again runs behind the queued command and
            // behind a due heartbeat, and a run of commands that keeps
            // stopping the poll leaves the heartbeat on time.
            match select3(STATE.commands.receive(), beat, poll_tick).await {
                Either3::First(command) => self.answer(command).await,
                Either3::Third(()) => {
                    // The next poll is due one interval from this one, so
                    // a poll held past several intervals is followed by
                    // one and not by one for each interval it missed.
                    ticker.reset();
                    poll_due = poll.live && self.poll(&mut poll).await.is_none();
                }
                Either3::Second(()) => {
                    let pulse = self.driver.heartbeat();
                    match embassy_time::with_timeout(HEARTBEAT_TIMEOUT, pulse).await {
                        Ok(Ok(())) => poll.record_heartbeat(None),
                        // A terminated supply takes no more heartbeats.
                        Ok(Err(Error::Terminated)) => heartbeat = None,
                        Ok(Err(error)) => poll.record_heartbeat(Some(PsuFailure::from(&error))),
                        Err(embassy_time::TimeoutError) => {
                            poll.record_heartbeat(Some(PsuFailure::Timeout));
                        }
                    }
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
    async fn answer(&self, (seq, command): (u32, Command)) {
        if seq != STATE.awaited.load(Ordering::SeqCst) {
            return;
        }
        let Some(reply) = self.finish(self.execute(command)).await else {
            // A call dropped as stuck may have reached the supply, so the
            // rail is no longer known to be where the last command set it.
            STATE.setpoint.sender().clear();
            return;
        };
        STATE.reply.signal((seq, reply));
    }

    /// Carry out one command on the driver and record what it changed.
    async fn execute(&self, command: Command) -> Result<(), CommandError> {
        match command {
            Command::Enable => {
                // Recorded before the call, so a rail that a failed or
                // stuck enable may have raised never reads off.
                record_rail(RailState::On);
                self.driver.enable().await.map_err(Error::reduce)
            }
            Command::Disable => {
                self.driver.disable().await.map_err(Error::reduce)?;
                record_rail(RailState::Off);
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

    /// Run one driver call of a poll, or answer `None` and leave the call
    /// unstarted when a command is queued.
    async fn step<T>(&self, call: impl Future<Output = T>) -> Option<T> {
        if !STATE.commands.is_empty() {
            return None;
        }
        self.finish(call).await
    }

    /// Run a driver call to its end. Once a command queues behind it the
    /// call has [`COMMAND_GRACE`] left, and `None` answers for a call
    /// dropped at the end of it.
    async fn finish<T>(&self, call: impl Future<Output = T>) -> Option<T> {
        let mut call = pin!(call);
        match select(call.as_mut(), STATE.commands.ready_to_receive()).await {
            Either::First(output) => Some(output),
            Either::Second(()) => embassy_time::with_timeout(COMMAND_GRACE, call).await.ok(),
        }
    }

    /// One poll: read the temperature, the power, the voltage and the
    /// status, push their gauges, and publish a [`PsuReading`]. Answers
    /// `None` when it stopped for a queued command. A gauge is dropped
    /// when the metrics channel is full, so a rail command never waits on
    /// the channel's reader, and the next poll pushes the gauge again. A
    /// status flag the supply clears on read is pushed by the one poll
    /// that read it, and the fault event carries it when that gauge is
    /// dropped.
    ///
    /// Every driver call comes before the first gauge, so a poll that
    /// stops for a command has published nothing and the poll that runs
    /// again publishes once. The status read is the last call, because a
    /// supply can clear its status on read, and a poll that stopped behind
    /// it would lose the flags it read.
    async fn poll(&self, poll: &mut Poll) -> Option<()> {
        let temperature = self.step(self.driver.read_temperature()).await?;
        let input = self.step(self.driver.read_input_power()).await?;
        let output = self.step(self.driver.read_output_power()).await?;
        let voltage = self.step(self.driver.read_output_voltage()).await?;
        let secondary = self.step(self.driver.read_secondary_voltage()).await?;
        // A read that succeeded ran the driver's init, which is where it
        // identifies its part, so its answer on such a poll is final.
        if !poll.model_settled {
            let initialized = input.is_ok() || output.is_ok() || voltage.is_ok();
            let model = self.step(self.driver.model()).await?;
            poll.model_settled = initialized || model.is_some();
            if let Some(model) = model {
                STATE.model.sender().send(model);
            }
        }
        let status = self.step(self.driver.read_status()).await?;

        publish_power(&input, &output);
        publish_voltage(&voltage, self.driver.voltage_source(), secondary);
        let sample = match (input, output, voltage) {
            (Ok(input_power), Ok(output_power), Ok(output_voltage)) => Some(Sample {
                input_power,
                output_power,
                output_voltage,
            }),
            _ => None,
        };
        poll.record_temperature(temperature);
        poll.publish_reading(sample);
        poll.record_status(status);
        Some(())
    }
}

impl Poll {
    /// Publish the reading of a poll from its `sample`. A poll with a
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
            input_power: sample.input_power,
            output_power: sample.output_power,
            output_voltage_set: set_voltage,
            output_voltage_measured: sample.output_voltage,
            timestamp_ms: embassy_time::Instant::now().as_millis(),
            sensor_fault,
        });
    }

    /// Record the temperature a poll read: submit a good one to thermal
    /// when it is measured, as every producer of a reading does, and record
    /// a sensor that stops and starts to answer. A supply with no sensor
    /// answers `None`, which records nothing.
    fn record_temperature<E: embedded_hal_async::i2c::Error>(
        &mut self,
        temperature: Option<Result<Temperature, Error<E>>>,
    ) {
        let Some(temperature) = temperature else {
            return;
        };
        match temperature {
            Ok(value) => {
                if self.failed_temperature_reads >= COMMS_LOST_POLLS {
                    crate::events::psu_temperature_restored();
                }
                self.failed_temperature_reads = 0;
                self.thermal.submit(Reading {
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
                if self.failed_temperature_reads == COMMS_LOST_POLLS {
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

    /// Record the status a poll read: push its gauges, record a fault
    /// event on each edge of a flag that tells of its fault, record a
    /// supply that stops and starts to answer, and end the polls once the
    /// supply reports itself terminated.
    fn record_status<E: embedded_hal_async::i2c::Error>(
        &mut self,
        status: Result<StatusFlags, Error<E>>,
    ) {
        match status {
            Ok(flags) => {
                if self.failed_status_reads >= COMMS_LOST_POLLS {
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
                    // poll would spam.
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
            // A terminated PSU stays terminated, so the polling stops and
            // the log stays quiet. The task goes on answering commands,
            // which the driver refuses.
            Err(Error::Terminated) => {
                ubos_logging::warn!("psu status: device terminated; polling stops");
                self.live = false;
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
                if self.failed_status_reads == COMMS_LOST_POLLS {
                    crate::events::psu_comms_lost(PsuFailure::from(&error));
                }
            }
        }
    }
}

/// Record the rail as `rail`, and wake its subscribers when that is a
/// change.
fn record_rail(rail: RailState) {
    STATE
        .rail
        .sender()
        .send_if_modified(|recorded| recorded.replace(rail) != Some(rail));
}

/// Push the gauges of the input and the output power a poll read, or log
/// the read that failed. The pair is pushed whole, so the two series
/// always describe the same poll.
fn publish_power<E: core::fmt::Debug>(
    input: &Result<Power, Error<E>>,
    output: &Result<Power, Error<E>>,
) {
    match (input, output) {
        (Ok(input), Ok(output)) => {
            ubos_logging::info!(
                "psu sensors: input={} mW output={} mW",
                input.mw(),
                output.mw()
            );
            metric!(PSU_POWER, *input)
                .label(TYPE_LABEL, "input")
                .try_push();
            metric!(PSU_POWER, *output)
                .label(TYPE_LABEL, "output")
                .try_push();
        }
        (Err(error), Ok(_)) | (Ok(_), Err(error)) => {
            ubos_logging::error!(
                "psu sensor read failed: {:?}",
                ubos_logging::Debug2Format(error),
            );
        }
        (Err(input_error), Err(output_error)) => {
            ubos_logging::error!(
                "psu sensor read failed: input={:?} output={:?}",
                ubos_logging::Debug2Format(input_error),
                ubos_logging::Debug2Format(output_error),
            );
        }
    }
}

/// Push the gauge of the rail voltage a poll read, tagged with its
/// `source`, and the gauge of the `secondary` voltage of a board that
/// reads one, or log the read that failed. The gauge of the set voltage
/// follows on every poll once a command has set the rail.
fn publish_voltage<E: core::fmt::Debug>(
    voltage: &Result<Voltage, Error<E>>,
    source: VoltageSource,
    secondary: Option<Result<Voltage, Error<E>>>,
) {
    match voltage {
        Ok(voltage) => publish_measured_voltage(*voltage, source),
        Err(error) => {
            ubos_logging::error!(
                "psu voltage read failed: {:?}",
                ubos_logging::Debug2Format(error),
            );
        }
    }
    match secondary {
        Some(Ok(voltage)) => publish_measured_voltage(voltage, VoltageSource::Feedback),
        Some(Err(error)) => {
            ubos_logging::error!(
                "psu secondary voltage read failed: {:?}",
                ubos_logging::Debug2Format(&error),
            );
        }
        None => {}
    }
    if let Some(setpoint) = STATE.setpoint.try_get() {
        metric!("psu_set_voltage_volts", setpoint.landed).try_push();
    }
}

/// Poll cadence. Matches the host runner, so the Prometheus series rates
/// are comparable across targets.
pub const POWER_STATS_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_secs(2);

/// The failed status reads in sequence that record a lost PSU. One failed
/// read is a disturbed bus, and a supply that is gone fails each of them.
const COMMS_LOST_POLLS: u8 = 3;

/// How long a driver call may still run once a command has queued behind
/// it. One bus transfer ends well inside it, so only a stuck call or a
/// long step such as a device init is dropped.
pub const COMMAND_GRACE: embassy_time::Duration = embassy_time::Duration::from_millis(100);

/// How long one heartbeat may run. A healthy pulse ends well inside it,
/// so only a pulse stuck on the bus is dropped.
pub const HEARTBEAT_TIMEOUT: embassy_time::Duration = embassy_time::Duration::from_secs(1);

/// Push a measured voltage of the output rail under the `type` of its
/// source, so a board that reads the rail from the supply and from a
/// separate monitor keeps them as distinct series under one name.
fn publish_measured_voltage(voltage: Voltage, source: VoltageSource) {
    metric!("psu_voltage_volts", voltage)
        .label(TYPE_LABEL, source.label())
        .try_push();
}

/// The whole of a firmware's `psu` module: the `'static` storage of the
/// driver and of the [`PowerSupply`] over it, `init`, and the PSU task.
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

        static DRIVER: static_cell::StaticCell<BoardPsu> = static_cell::StaticCell::new();
        static PSU: static_cell::StaticCell<$crate::PowerSupply<BoardPsu>> =
            static_cell::StaticCell::new();

        /// Build the driver that `descriptor` names over `io`, and the
        /// `PowerSupply` over it, whose handle every other task takes.
        #[must_use]
        pub fn init(
            descriptor: &$crate::PsuDescriptor<$builder>,
            io: $io,
        ) -> &'static $crate::PowerSupply<BoardPsu> {
            let driver: &'static BoardPsu = DRIVER.init($crate::PsuBuilder::build(
                descriptor.builder,
                descriptor,
                io,
            ));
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
            psu: &'static ubos_psu::PowerSupply<$psu>,
            mut runner: ubos_psu::Runner,
            thermal: ubos_thermal::Handle,
        ) -> ! {
            psu.run(&mut runner, thermal).await
        }
    };
}
