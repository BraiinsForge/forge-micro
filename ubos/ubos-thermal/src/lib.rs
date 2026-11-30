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

//! Thermal task: takes the temperature readings of every source, writes
//! one metric for each, filters them, and publishes the filtered
//! temperatures and the dangerous temperature flag. Thermal measures and
//! publishes, and the one decision it makes is the flag. A consumer
//! decides what any other value means, and what `None` means.
//! `ubos-mining` halts the machine while the flag is set, see "The
//! overheat halt" in `docs/MINING.md`.
//!
//! A producer hands each reading over through [`Handle::submit`] when it
//! measures it and judges none of them: a source of `ubos-temperature`
//! for a sensor, and the driver of a chain for the die of a chip. All of
//! them go through the one input channel. The task writes the series of
//! each reading in `metrics`, filters the readings by kind, and publishes
//! the filtered temperatures on each tick of a timer of its own. The API
//! reads them through [`Handle::filtered`] and [`Handle::ambient`].
//! Cooling subscribes to the one temperature that its PID follows,
//! through [`Handle::subscribe_pid_temperature`].
//!
//! The die of a chip and the reading of a hashboard sensor go into no
//! filter when they arrive, because a chain reads each chip and the
//! sampling task each sensor once in a pass. The task folds each into the
//! peak of its chain or its hashboard, in `peak`, and on each tick it
//! takes the hottest and the mean of each, in `chain` for the chains that
//! have reported a die and in `temps` for the hashboards. It keeps the
//! hottest die of each chain in [`ChainReadings`], which the API and the
//! tuner read through [`Handle::chains`].
//!
//! A board with nothing powered has no reading, which is no fault:
//! "Chain presence" in `docs/MINING.md`.

#![no_std]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]

#[cfg(test)]
extern crate std;

mod chain;
mod chain_readings;
mod danger;
mod filter;
mod metrics;
mod peak;
mod reading;
mod stats;
mod temps;

pub use chain_readings::ChainReadings;
pub use reading::{Reading, TempSource};
pub use stats::TempStats;
pub use temps::PidTemperature;

#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;

#[cfg(test)]
#[path = "tests/run_thermal.rs"]
mod tests_run_thermal;

use crate::chain::ChainTemperature;
use crate::danger::{Danger, Dropped};
use crate::metrics::publish_reading;
use crate::temps::{Temperatures, Watches};

use embassy_futures::select::{Either3, select3};
use embassy_futures::yield_now;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Receiver;
use embassy_time::{Duration, Ticker};
use portable_atomic::{AtomicU32, Ordering};
use ubos_config::Handle as ConfigHandle;
use ubos_core::units::Temperature;
use ubos_logging::{info, warn};

ubos_events::events! {
    dangerous_temperature(temp: Temperature)  error = "Critical temperature {} °C, mining halted",
}

type CSMutex = CriticalSectionRawMutex;

/// What a reading measures.
pub use ubos_config::Source;

/// Which reduction of one kind's readings the cooling PID follows.
pub use ubos_config::Statistic;

/// One sample from a board temperature sensor: the hottest and the mean
/// of each kind of reading it took, and `None` for a kind it took none of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TempSample {
    /// The dies of the chips.
    pub chip: Option<TempStats>,
    /// The sensors on the hashboard.
    pub hashboard: Option<TempStats>,
}

impl TempSample {
    /// The stats of `source`, when the sample read it.
    #[must_use]
    pub const fn temp_stats(self, source: Source) -> Option<TempStats> {
        match source {
            Source::Chip => self.chip,
            Source::Hashboard => self.hashboard,
        }
    }
}

/// Subscriber capacity of each thermal watch. Four receivers cover
/// cooling, the API, the display and mining without enlarging a watch
/// further for today's consumers.
const WATCH_CAPACITY: usize = 4;

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("thermal");

/// Depth of the input channel. The loop takes a batch of readings and
/// then yields, so the depth holds the readings of the sensors and the
/// dies of the chains that arrive while it yields. A reading that finds
/// it full is dropped, see [`Handle::submit`].
const INPUT_DEPTH: usize = 256;

/// How many readings the loop takes before it yields. A yield costs a
/// round of the executor, so one reading per yield cannot keep up with a
/// burst of dies while the executor is busy. The batch stays well under
/// the depth of the metrics channel, which its ingest task drains only
/// when the loop yields.
const INPUT_BATCH: usize = 16;

/// The readings that found the input channel full since the last tick.
/// [`Handle::submit`] counts them from the task of any producer and the
/// loop logs the count, so a channel that is too shallow shows in the log.
static DROPPED: AtomicU32 = AtomicU32::new(0);

/// The hottest reading of each kind that found the input channel full
/// since the last tick, which the loop judges against the limits so that
/// a dropped die cannot hide an overheat.
static DROPPED_HOTTEST: Dropped = Dropped::new();

/// The readings that every producer hands to thermal, through
/// [`Handle::submit`], in the order they arrive. The loop of [`run`] is
/// the only reader.
static INPUT: Channel<CSMutex, Reading, INPUT_DEPTH> = Channel::new();

/// The filtered temperatures the firmware's one thermal task publishes.
static WATCHES: Watches = Watches::new();

/// The operator's acknowledge of the dangerous temperature flag, from
/// [`Handle::acknowledge`]. The loop takes it on a tick. A reading at its
/// limit that the loop took since the tick before keeps the flag, and one
/// that still waits in the input channel sets it again.
static ACKNOWLEDGE: Signal<CSMutex, ()> = Signal::new();

/// Per-task subscription returned by
/// [`Handle::subscribe_pid_temperature`].
pub type PidTemperatureSubscription = Receiver<'static, CSMutex, PidTemperature, WATCH_CAPACITY>;

/// Per-task subscription returned by [`Handle::subscribe_dangerous`].
pub type FlagSubscription = Receiver<'static, CSMutex, bool, WATCH_CAPACITY>;

/// Consumer-side handle for the thermal subsystem.
///
/// The handle holds no data: its methods are the only way to the private
/// statics of this module. A firmware takes it once and passes a copy to
/// each task that uses it.
#[derive(Clone, Copy)]
pub struct Handle(());

/// The right to run the task that filters the readings.
///
/// It is not `Copy`, so a firmware that gives it to one task cannot give
/// it to a second.
pub struct Runner(());

/// What the thermal task does to its statics, for a test that drives a
/// consumer of them with no thermal task of its own. These are methods of
/// the runner because its holder is the one writer of the watches.
#[cfg(feature = "test-util")]
impl Runner {
    /// Publish the dangerous temperature flag.
    pub fn publish_dangerous(&self, set: bool) {
        WATCHES.danger.sender().send(set);
    }

    /// Publish the chip and hashboard temperatures, or `None` for no
    /// reading inside the window.
    pub fn publish_filtered(&self, filtered: Option<TempSample>) {
        WATCHES.filtered.sender().send(filtered);
    }

    /// Take the operator's acknowledge as a tick does, and answer whether
    /// one waited.
    pub fn take_acknowledge(&self) -> bool {
        ACKNOWLEDGE.try_take().is_some()
    }

    /// The next reading that a producer submitted, as the loop would take
    /// it, or `None` when none waits.
    pub fn try_take_submitted(&self) -> Option<Reading> {
        INPUT.try_receive().ok()
    }
}

impl Handle {
    /// The firmware's one thermal handle, and the runner of the task that
    /// filters the readings. A second call panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> (Runner, Self) {
        TAKEN.take();
        (Runner(()), Self(()))
    }

    /// The chip and hashboard temperatures, or `None` when neither kind has
    /// a reading inside the window.
    #[must_use]
    pub fn filtered(&self) -> Option<TempSample> {
        WATCHES.filtered.try_get().flatten()
    }

    /// Whether thermal published that neither kind has a reading inside the
    /// window. A thermal task that has not published yet reads as `false`.
    #[must_use]
    pub fn has_no_reading(&self) -> bool {
        WATCHES.filtered.try_get() == Some(None)
    }

    /// The hottest die of each chain, as the thermal task last took it.
    #[must_use]
    pub fn chains(&self) -> ChainReadings {
        ChainReadings::board()
    }

    /// The air around the board, or `None` when no ambient reading is
    /// inside the window. A board without an ambient sensor always answers
    /// `None`, and so does every board before the first tick.
    #[must_use]
    pub fn ambient(&self) -> Option<Temperature> {
        WATCHES.ambient.try_get().flatten()
    }

    /// Per-task subscription to the temperature that the cooling PID
    /// follows: the statistic of the cooling target over the readings of
    /// its kind, or `None` when that kind has no reading inside the
    /// window, beside the kind and the statistic that selected it. The
    /// loop sends it on every tick, so a subscriber that
    /// stops waking knows that the loop stopped. Call once per consumer
    /// task before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the watch has no free receiver slots.
    #[must_use]
    pub fn subscribe_pid_temperature(&self) -> PidTemperatureSubscription {
        WATCHES
            .pid
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// Whether the dangerous temperature flag is set. A thermal task that
    /// has not published yet reads as clear.
    #[must_use]
    pub fn is_dangerous(&self) -> bool {
        WATCHES.danger.try_get() == Some(true)
    }

    /// Per-task subscription to the dangerous temperature flag. Call once
    /// per consumer task before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the watch has no free receiver slots.
    #[must_use]
    pub fn subscribe_dangerous(&self) -> FlagSubscription {
        WATCHES
            .danger
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// Clear the flag on the operator's word. A reading that reaches its
    /// limit afterwards sets the flag again.
    pub fn acknowledge(&self) {
        ACKNOWLEDGE.signal(());
    }

    /// Hand `reading` to thermal when it is measured. Every producer
    /// calls this: a sensor source for each sensor it read, and the
    /// driver of a chain for the die of a chip. It returns at once, so a
    /// producer never waits for thermal, and a reading that finds the
    /// input channel full is dropped and counted for the log: its
    /// producer measures again. The hottest dropped reading of each kind
    /// still reaches the limit check on the next tick.
    pub fn submit(&self, reading: Reading) {
        if INPUT.try_send(reading).is_err() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            DROPPED_HOTTEST.record(reading);
        }
    }
}

/// Give `reading` its series, check it against the limit of its kind,
/// and keep it for the next tick: the die of a chip in the peak of its
/// chain, and any other reading in the temperatures. The check is
/// here so that a hot reading sets the flag when it arrives and not on
/// the next tick.
fn take_reading(
    reading: Reading,
    temperatures: &mut Temperatures,
    chains: &mut ChainTemperature,
    danger: &mut Danger,
) {
    publish_reading(reading);
    danger.on_reading(reading);
    match reading.source {
        TempSource::Chip { chain, chip } => chains.record(chain, chip, reading.value),
        _ => temperatures.update(reading),
    }
}

/// The time between two ticks of the loop of [`run`].
fn tick_interval(config: &ubos_config::Config) -> Duration {
    Duration::from_millis(u64::from(config.thermal.sample_interval_ms))
}

/// Log how many readings [`Handle::submit`] dropped since the last tick.
fn report_dropped() {
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        warn!(
            "thermal: the input channel was full, {} readings dropped",
            dropped
        );
    }
}

/// Run the thermal task: take each reading that a producer submits when
/// it arrives, and on each tick take the dies of the chains, publish the
/// filtered temperatures and check the dangerous temperature flag. It
/// never returns. The tick is a timer of this task at the sample
/// interval of the config, so a board whose sources all fall silent
/// still publishes that it has no reading.
/// `_runner` is borrowed mutably, so one task at a time runs.
pub async fn run(_runner: &mut Runner, config_handle: ConfigHandle) -> ! {
    let mut subscription = config_handle.subscribe();
    let current = config_handle.current().await;
    let mut temperatures = Temperatures::new();
    let mut chains = ChainTemperature::new();
    let mut danger = Danger::new(&WATCHES.danger, current.thermal.dangerous);
    danger.publish();
    let mut interval = tick_interval(&current);
    let mut ticker = Ticker::every(interval);

    info!("thermal: started");

    loop {
        // The tick comes first, so a stream of readings cannot hold it
        // back.
        match select3(ticker.next(), INPUT.receive(), subscription.changed()).await {
            Either3::First(()) => {
                // A loop that was held past its tick waits a whole
                // interval from now, so the ticks it missed do not fire in
                // a row and empty the filters before the waiting readings
                // count.
                ticker.reset();
                report_dropped();
                danger.on_dropped(&DROPPED_HOTTEST);
                // The flag judged each die when it arrived. The peak that
                // a chain holds is no reading, so it does not hold the flag
                // against an acknowledge.
                if let Some(dies) = chains.sample() {
                    temperatures.update_dies(dies);
                }
                temperatures.sample_hashboards();
                let config = config_handle.current().await;
                temperatures.publish(&WATCHES);
                temperatures.publish_pid(config.cooling.target, &WATCHES);
                if ACKNOWLEDGE.try_take().is_some() {
                    danger.acknowledge();
                }
                danger.end_tick();
                temperatures.end_sample();
            }
            Either3::Second(reading) => {
                take_reading(reading, &mut temperatures, &mut chains, &mut danger);
                for _ in 1..INPUT_BATCH {
                    let Ok(reading) = INPUT.try_receive() else {
                        break;
                    };
                    take_reading(reading, &mut temperatures, &mut chains, &mut danger);
                }
            }
            // A new limit judges the next reading, so a lowered limit does
            // not wait for a tick.
            Either3::Third(config) => {
                danger.set_limits(config.thermal.dangerous);
                let changed = tick_interval(&config);
                if changed != interval {
                    interval = changed;
                    ticker = Ticker::every(interval);
                }
                continue;
            }
        }
        // The ingest task drains the metrics channel at each yield, and
        // while a backlog of inputs is written.
        yield_now().await;
    }
}

/// Task shell around [`run`].
#[macro_export]
macro_rules! thermal_task {
    () => {
        #[embassy_executor::task]
        async fn thermal_task(
            mut runner: ubos_thermal::Runner,
            config_handle: ubos_config::Handle,
        ) -> ! {
            ubos_thermal::run(&mut runner, config_handle).await
        }
    };
}
