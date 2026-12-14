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

//! The miner's view of what thermal publishes: the dangerous temperature
//! flag and the missing control temperature flag.
//!
//! The missing control temperature flag is a fault only when it stays set
//! through the wait for the first reading of a run, or becomes set after
//! that wait, and this is the rule of the miner for it:
//!
//! - **When the miner watches.** A run reads the flag from
//!   [`AwaitTemperature`] on, because on a board whose chips measure the
//!   temperature the flag is set while the rail is off. After the wait,
//!   [`StartWork`], [`Step`] and [`Settle`] watch the flag, which
//!   [`MinerState::watches_temperature`] names.
//! - **How long the miner waits.** After bring-up, [`AwaitTemperature`]
//!   waits [`FIRST_READING_GRACE`] for the first reading. After that wait
//!   a set flag stops the miner as [`Miner::race`] says.
//! - **A park.** A parked chain reads no die, so a flag that is set while
//!   a chain is parked is no fault. The flag can become set after a short
//!   park too, because thermal sets it some ticks after the last die. The
//!   chains thus have [`PARK_GRACE`] from the end of the park to clear the
//!   flag, and then it stops the miner. The rule reads the time of the
//!   park and keeps no state, so it holds from one state to the next.
//!   The chips of a parked chain keep their rail, so one park holds the
//!   flag for [`LONGEST_PARK_HOLD`] and a longer park is a fault.
//! - **What the miner does.** It cuts the rail, enters [`Stopped`] and
//!   reports [`MiningState::NoTemperature`]. [`Stopped`] says what ends
//!   the stop.
//!
//! [`AwaitTemperature`]: super::states::AwaitTemperature
//! [`StartWork`]: super::states::StartWork
//! [`Step`]: super::states::Step
//! [`Settle`]: super::states::Settle
//! [`Stopped`]: super::states::Stopped
//! [`MinerState::watches_temperature`]: super::machine::MinerState::watches_temperature
//! [`Miner::race`]: super::Miner::race
//! [`MiningState::NoTemperature`]: crate::control::MiningState::NoTemperature

use core::future::{Future, pending};

use embassy_time::{Duration, Instant, with_deadline};
use ubos_thermal::Handle;

/// How long the first temperature of a run may take after bring-up. A
/// sensor answers within a sample of thermal, and the rest covers a late
/// tick of the thermal task.
pub(super) const FIRST_READING_GRACE: Duration = Duration::from_secs(5);

/// How long the chains have after a park to give a die. A chain reads
/// dies in its first status turn after the park, and a tick of thermal
/// follows.
pub(super) const PARK_GRACE: Duration = FIRST_READING_GRACE;

/// How long one park holds a set flag. The chips of a parked chain keep
/// their rail and nothing reads their dies, so a park that outlasts this
/// time stops the miner.
pub(super) const LONGEST_PARK_HOLD: Duration = Duration::from_secs(60);

/// Wait for `event`, and for ever when there is none, so a select takes a
/// wait that does not apply to its state as one that never ends.
pub(super) async fn or_never<T>(event: Option<impl Future<Output = T>>) -> T {
    match event {
        Some(event) => event.await,
        None => pending().await,
    }
}

/// Wait for the dangerous temperature flag to be set.
pub(super) async fn danger_raised(thermal: Handle) {
    let mut flag = thermal.subscribe_dangerous();
    flag.get_and(|set| *set).await;
}

/// Wait for the dangerous temperature flag to be clear. A flag that is
/// clear already resolves at once.
pub(super) async fn danger_cleared(thermal: Handle) {
    let mut flag = thermal.subscribe_dangerous();
    flag.get_and(|set| !*set).await;
}

/// Until when a park holds a set flag at `now`, and `None` when no park
/// does. `last_park` is when a chain last stood in a park.
pub(super) fn held_until(last_park: Option<Instant>, now: Instant) -> Option<Instant> {
    let until = last_park?.checked_add(PARK_GRACE)?;
    (now < until).then_some(until)
}

/// Wait for the missing control temperature flag to be a fault: set while
/// no park holds it, by [`held_until`]. `last_park` gives when a chain
/// last stood in a park, by [`crate::chain::Handle::last_parked`].
pub(super) async fn temperature_lost(thermal: Handle, last_park: impl Fn() -> Option<Instant>) {
    let mut flag = thermal.subscribe_missing_control();
    loop {
        flag.get_and(|missing| *missing).await;
        let Some(until) = held_until(last_park(), Instant::now()) else {
            return;
        };
        // The flag clears or the hold ends, and the rule judges the flag
        // again, so a chain that is still parked holds it again, up to
        // `LONGEST_PARK_HOLD`.
        let _ = with_deadline(until, flag.get_and(|missing| !*missing)).await;
    }
}

/// Wait for the missing control temperature flag to be clear. A deployment
/// with no thermal task publishes no flag, and it does not wait.
pub(super) async fn temperature_present(thermal: Handle) {
    if !thermal.is_missing_control() {
        return;
    }
    let mut flag = thermal.subscribe_missing_control();
    flag.get_and(|missing| !*missing).await;
}
