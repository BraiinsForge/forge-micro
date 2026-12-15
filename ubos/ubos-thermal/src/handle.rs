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
//! The two ends of the thermal subsystem and the statics between them:
//! [`Handle`] for every producer and consumer, and [`Runner`] for the one
//! task that filters the readings.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_sync::watch::Receiver;
use portable_atomic::{AtomicU32, Ordering};
use ubos_core::units::Temperature;

use crate::danger::Dropped;
use crate::temps::{WATCH_CAPACITY, Watches};
use crate::{ChainReadings, ControlTemperature, Reading, TempSample};

#[cfg(feature = "test-util")]
mod test_util;

type CSMutex = CriticalSectionRawMutex;

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("thermal");

/// Depth of the input channel. The loop takes a batch of readings and
/// then yields, so the depth holds the readings of the sensors and the
/// dies of the chains that arrive while it yields. A reading that finds
/// it full is dropped, see [`Handle::submit`].
pub(crate) const INPUT_DEPTH: usize = 256;

/// The readings that found the input channel full since the last tick.
/// [`Handle::submit`] counts them from the task of any producer and the
/// loop logs the count, so a channel that is too shallow shows in the log.
static DROPPED: AtomicU32 = AtomicU32::new(0);

/// The hottest reading of each kind that found the input channel full
/// since the last tick, which the loop judges against the limits so that
/// a dropped die cannot hide an overheat.
static DROPPED_HOTTEST: Dropped = Dropped::new();

/// The readings that every producer hands to thermal, through
/// [`Handle::submit`], in the order they arrive. The loop of
/// [`Thermal::run`](crate::Thermal::run) is the only reader.
static INPUT: Channel<CSMutex, Reading, INPUT_DEPTH> = Channel::new();

/// How many readings wait in the input channel, for a test of the loop
/// that takes them.
#[cfg(test)]
pub(crate) fn input_len() -> usize {
    INPUT.len()
}

/// The filtered temperatures the firmware's one thermal task publishes.
static WATCHES: Watches = Watches::new();

/// The operator's acknowledge of the dangerous temperature flag, from
/// [`Handle::acknowledge`]. The loop takes it on a tick. A reading at its
/// limit that the loop took since the tick before keeps the dangerous
/// flag, and one that still waits in the input channel counts towards it
/// again.
static ACKNOWLEDGE: Signal<CSMutex, ()> = Signal::new();

/// The word of the miner that the rail is cut, from
/// [`Handle::forget_chains`]. The loop takes it on a tick.
static FORGET_CHAINS: Signal<CSMutex, ()> = Signal::new();

/// Per-task subscription returned by
/// [`Handle::subscribe_control_temperature`].
pub type ControlTemperatureSubscription =
    Receiver<'static, CSMutex, ControlTemperature, WATCH_CAPACITY>;

/// Per-task subscription returned by [`Handle::subscribe_dangerous`] and
/// [`Handle::subscribe_missing_control`].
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

/// What the loop of [`Thermal::run`](crate::Thermal::run) does to the
/// statics. These are methods of the runner because its holder is the
/// one reader of the input and the one writer of the watches.
#[allow(clippy::unused_self)]
impl Runner {
    /// The watches that the loop publishes into.
    pub(crate) fn watches(&self) -> &'static Watches {
        &WATCHES
    }

    /// The next reading that a producer submitted.
    pub(crate) async fn receive(&self) -> Reading {
        INPUT.receive().await
    }

    /// The next reading that a producer submitted, or `None` when none
    /// waits.
    pub(crate) fn try_receive(&self) -> Option<Reading> {
        INPUT.try_receive().ok()
    }

    /// How many readings found the input channel full since the last
    /// call.
    pub(crate) fn take_dropped(&self) -> u32 {
        DROPPED.swap(0, Ordering::Relaxed)
    }

    /// The hottest reading of each kind that found the input channel
    /// full.
    pub(crate) fn dropped_hottest(&self) -> &'static Dropped {
        &DROPPED_HOTTEST
    }

    /// Take the operator's acknowledge, and answer whether one waited.
    pub(crate) fn acknowledged(&self) -> bool {
        ACKNOWLEDGE.try_take().is_some()
    }

    /// Take the word that the rail is cut, and answer whether one waited.
    pub(crate) fn chains_forgotten(&self) -> bool {
        FORGET_CHAINS.try_take().is_some()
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

    /// The coolest, the mean and the hottest die of each chain, as the
    /// thermal task last took them.
    #[must_use]
    pub fn chains(&self) -> ChainReadings {
        ChainReadings::board()
    }

    /// The air around the board, smoothed by the low-pass that the
    /// `ambient` module describes, or `None` when no ambient reading is
    /// inside the window. A board without an
    /// ambient sensor always answers `None`, and so does every board
    /// before the first tick.
    #[must_use]
    pub fn ambient(&self) -> Option<Temperature> {
        WATCHES.ambient.try_get().flatten()
    }

    /// The temperature that the fan control follows, as the loop last
    /// sent it, or `None` when the kind of the cooling target has no
    /// reading inside the window and before the first tick.
    #[must_use]
    pub fn control_temperature(&self) -> Option<Temperature> {
        WATCHES.control.try_get().and_then(|control| control.temp)
    }

    /// Per-task subscription to the temperature that the fan control
    /// follows: the statistic of the cooling target over the readings of
    /// its kind, or `None` when that kind has no reading inside the
    /// window, beside the kind and the statistic that selected it. The
    /// loop sends it on every tick. Call once per consumer task before
    /// entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the watch has no free receiver slots.
    #[must_use]
    pub fn subscribe_control_temperature(&self) -> ControlTemperatureSubscription {
        WATCHES
            .control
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

    /// Whether the missing control temperature flag is set. A thermal task
    /// that has not published yet reads as clear.
    #[must_use]
    pub fn is_missing_control(&self) -> bool {
        WATCHES.missing_control.try_get() == Some(true)
    }

    /// Per-task subscription to the missing control temperature flag. Call
    /// once per consumer task before entering its loop.
    ///
    /// # Panics
    ///
    /// Panics if the watch has no free receiver slots.
    #[must_use]
    pub fn subscribe_missing_control(&self) -> FlagSubscription {
        WATCHES
            .missing_control
            .receiver()
            .expect("BUG: Handle receiver slots exhausted; raise WATCH_CAPACITY")
    }

    /// Clear the dangerous temperature flag on the operator's word. The
    /// readings that reach their limit afterwards count towards it again.
    pub fn acknowledge(&self) {
        ACKNOWLEDGE.signal(());
    }

    /// Drop the dies of every chain on the next tick, so the next die of
    /// a chain starts it again. The miner calls this when it cuts the
    /// rail, because the bring-up that follows decides anew which chains
    /// answer.
    pub fn forget_chains(&self) {
        FORGET_CHAINS.signal(());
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
