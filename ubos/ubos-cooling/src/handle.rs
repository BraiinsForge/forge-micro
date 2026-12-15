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

//! The two ends of the fan telemetry and the watch between them:
//! [`Handle`] for every reader, and [`Runner`] for the one task that
//! drives the fans.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use ubos_config::Source;
use ubos_core::units::{FanPwm, FanRpm};

type CSMutex = CriticalSectionRawMutex;

/// Every reader takes a snapshot through [`Handle::current`]; none
/// subscribe.
const WATCH_CAPACITY: usize = 1;

/// The most fans that a [`FanState`] holds. A [`FanRpms`] refuses a
/// board with more when `cargo build` generates the code of its
/// [`crate::run_cooling`], which is the first step that reads the bound.
pub const MAX_FANS: usize = 5;

/// The speed of each fan of a board, in the order of
/// [`crate::TachReader::LABELS`]. The capacity is [`MAX_FANS`] for every
/// board, so [`FanState`] is one `Copy` type for all of them.
#[derive(Clone, Copy)]
pub struct FanRpms {
    rpms: [FanRpm; MAX_FANS],
    count: usize,
}

impl FanRpms {
    pub(crate) fn new<const N: usize>(rpms: &[FanRpm; N]) -> Self {
        const { assert!(N <= MAX_FANS, "the board has more fans than MAX_FANS") };
        let mut all = [FanRpm::from_rpm(0); MAX_FANS];
        all[..N].copy_from_slice(rpms);
        Self {
            rpms: all,
            count: N,
        }
    }

    /// One speed for each fan of the board.
    #[must_use]
    pub fn as_slice(&self) -> &[FanRpm] {
        &self.rpms[..self.count]
    }

    /// The speed of the fastest fan, and 0 on a board with no fan.
    #[must_use]
    pub fn fastest(&self) -> FanRpm {
        self.as_slice()
            .iter()
            .copied()
            .max_by_key(|reading| reading.rpm())
            .unwrap_or(FanRpm::from_rpm(0))
    }
}

/// Fan telemetry; [`crate::run_cooling`] is the sole writer.
#[derive(Clone, Copy)]
pub struct FanState {
    /// The duty of the last write to the fan output.
    pub pwm: FanPwm,
    /// The speed of each fan at the last control tick, which is the only
    /// wake that samples the tach, so a thermal wake republishes that sample.
    pub rpms: FanRpms,
    /// The kind of reading the balance follows. `None` under
    /// [`ubos_config::FanMode::Fixed`], without a control temperature and
    /// under the dangerous temperature flag.
    pub control_source: Option<Source>,
}

type FanWatch = Watch<CSMutex, FanState, WATCH_CAPACITY>;

static STATE_WATCH: FanWatch = Watch::new();

static TAKEN: ubos_core::take_once::TakeOnce = ubos_core::take_once::TakeOnce::new("cooling");

/// Consumer-side handle. It holds no data: a firmware takes it once and
/// passes a copy to each task that uses it.
#[derive(Clone, Copy)]
pub struct Handle(());

/// The right to run the task that drives the fans.
///
/// It is not `Copy`, so a firmware that gives it to one task cannot give
/// it to a second.
pub struct Runner(());

#[allow(clippy::unused_self)]
impl Runner {
    pub(crate) fn publish(&self, state: FanState) {
        STATE_WATCH.sender().send(state);
    }
}

#[cfg(feature = "test-util")]
#[allow(clippy::unused_self)]
impl Runner {
    /// Publish a state of `pwm` and `rpms` as the cooling task does, for
    /// a test of a reader of the handle that runs no cooling task.
    pub fn publish_speeds<const N: usize>(&self, pwm: FanPwm, rpms: &[FanRpm; N]) {
        self.publish(FanState {
            pwm,
            rpms: FanRpms::new(rpms),
            control_source: None,
        });
    }
}

impl Handle {
    /// The firmware's one fan telemetry handle, and the runner of the task that
    /// drives the fans. A second call panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> (Runner, Self) {
        TAKEN.take();
        (Runner(()), Self(()))
    }

    /// `None` before the first control tick and on a board with no
    /// cooling task.
    #[must_use]
    pub fn current(&self) -> Option<FanState> {
        STATE_WATCH.try_get()
    }
}
