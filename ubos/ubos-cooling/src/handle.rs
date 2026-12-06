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
//! drives the fans. The demand of mining goes the other way, from the
//! handle to the task.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::{Receiver, Watch};
use ubos_config::Source;
use ubos_core::units::{FanPwm, FanRpm};

type CSMutex = CriticalSectionRawMutex;

/// Every reader takes a snapshot through [`Handle::current`]; none
/// subscribe.
const WATCH_CAPACITY: usize = 1;

/// Fan telemetry; [`crate::run_cooling`] is the sole writer.
#[derive(Clone, Copy)]
pub struct FanState {
    pub pwm: FanPwm,
    /// The fastest fan at the last control tick, which is the only wake
    /// that samples the tach, so a thermal wake republishes that sample.
    pub rpm: FanRpm,
    /// The kind of reading the PID follows. `None` under
    /// [`ubos_config::FanMode::Fixed`], without a PID temperature and
    /// under the dangerous temperature flag.
    pub pid_source: Option<Source>,
}

type FanWatch = Watch<CSMutex, FanState, WATCH_CAPACITY>;

static STATE_WATCH: FanWatch = Watch::new();

/// What mining asks of the fan. Mining alone cuts the rail and enables
/// it, so it is the only writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FanDemand {
    /// The rail is on or is about to come on, so the control drives the
    /// fan.
    Normal,
    /// The rail is off, so the board makes no heat and the fan idles.
    Idle,
}

/// What the demand reads before mining sets one, and on a board with no
/// mining task, so a board that nothing vouches for keeps its cooling.
const DEMAND_BEFORE_MINING: FanDemand = FanDemand::Normal;

/// Subscriber capacity for the demand watch, one slot for the cooling
/// task.
const DEMAND_WATCH_CAPACITY: usize = 1;

/// The subscription of the cooling task to the demand.
pub(crate) type DemandSubscription = Receiver<'static, CSMutex, FanDemand, DEMAND_WATCH_CAPACITY>;

static DEMAND_WATCH: Watch<CSMutex, FanDemand, DEMAND_WATCH_CAPACITY> =
    Watch::new_with(DEMAND_BEFORE_MINING);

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

    /// Subscribe to the demand of mining. The first read answers the
    /// present demand.
    ///
    /// # Panics
    ///
    /// Panics on a second call, because the watch has one slot.
    pub(crate) fn subscribe_demand(&self) -> DemandSubscription {
        DEMAND_WATCH
            .receiver()
            .expect("BUG: the cooling task subscribed to the demand twice")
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

    /// What mining last asked of the fan, and [`FanDemand::Normal`]
    /// before it asked for anything.
    #[must_use]
    pub fn demand(&self) -> FanDemand {
        DEMAND_WATCH.try_get().unwrap_or(DEMAND_BEFORE_MINING)
    }

    /// Set what mining asks of the fan. The cooling task takes it within
    /// one control tick, so a caller that enables the rail sets
    /// [`FanDemand::Normal`] before the command and [`FanDemand::Idle`]
    /// only after the supply confirmed a cut.
    pub fn set_demand(&self, demand: FanDemand) {
        DEMAND_WATCH.sender().send(demand);
    }
}
