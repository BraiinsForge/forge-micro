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
//! temperatures and two flags: the dangerous temperature flag and the
//! missing control temperature flag. Thermal measures and publishes, and the
//! one decision it makes is the dangerous flag. A consumer decides what
//! any other value means, and what `None` means. `ubos-mining` stops the
//! machine while the dangerous flag is set, see "The overheat stop" in
//! `docs/MINING.md`.
//!
//! [`Thermal`] holds the state of the task and borrows the [`Runner`] of
//! the subsystem. A board makes one in its thermal task and calls
//! [`Thermal::run`], see [`thermal_task!`].
//!
//! The missing flag is set while the kind that the fan control follows
//! has no reading inside the window of its filter, see `missing`.
//!
//! A producer hands each reading over through [`Handle::submit`] when it
//! measures it and judges none of them: a source of `ubos-temperature`
//! for a sensor, and the actor of a chain for the die of a chip. All of
//! them go through the one input channel. The task writes the series of
//! each reading in `metrics`, filters the readings by kind, and publishes
//! the filtered temperatures on each tick of a timer of its own. The API
//! reads them through [`Handle::filtered`] and [`Handle::ambient`].
//! The ambient temperature has a filter of its own, a low-pass that
//! `ambient` describes, so each consumer reads one smoothed value.
//! Cooling subscribes to the one temperature that the fan control follows,
//! through [`Handle::subscribe_control_temperature`], and reads
//! [`Handle::ambient`] for its heat balance. A consumer that reads
//! that temperature at times of its own takes it from
//! [`Handle::control_temperature`].
//!
//! The die of a chip and the reading of a hashboard sensor go into no
//! filter when they arrive, because a chain reads each chip and the
//! sampling task each sensor once in a pass. The task folds each into the
//! peak of its chain or its hashboard, in `peak`, and on each tick it
//! takes the coolest, the mean and the hottest of each, in `chain` for
//! the chains inside the window and in `temps` for the hashboards. It
//! keeps the coolest, the mean and the hottest die of each chain in
//! [`ChainReadings`], which the API and the tuner read through
//! [`Handle::chains`].
//!
//! A board with nothing powered has no reading, which is no fault:
//! "Chain presence" in `ubos_mining::chain::presence`.

#![no_std]
#![allow(clippy::module_name_repetitions)]

#[cfg(test)]
extern crate std;

#[cfg(all(feature = "test-util", target_os = "none"))]
compile_error!("`test-util` makes test helpers public. Do not enable it for a bare-metal target.");

mod ambient;
mod chain;
mod chain_readings;
mod danger;
mod filter;
mod handle;
mod metrics;
mod missing;
mod peak;
mod reading;
mod run;
mod sample;
mod stats;
mod temps;

/// The filter that [`Handle::ambient`] reads through, for a simulator of
/// a consumer that gives it the readings of a sensor.
#[cfg(any(test, feature = "test-util"))]
pub use ambient::AmbientFilter;
pub use chain_readings::ChainReadings;
pub use handle::{ControlTemperatureSubscription, FlagSubscription, Handle, Runner};
pub use reading::{Reading, TempSource};
pub use run::{SAMPLE_INTERVAL, Thermal};
pub use sample::TempSample;
pub use stats::TempStats;
pub use temps::ControlTemperature;
/// What a reading measures.
pub use ubos_config::Source;
/// Which reduction of one kind's readings the fan control follows.
pub use ubos_config::Statistic;

#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;

use ubos_core::units::Temperature;

ubos_events::events! {
    dangerous_temperature(temp: Temperature)  error = "Critical temperature {} °C, mining stopped",
    dangerous_temperature_cleared()           info  = "The operator cleared the dangerous temperature",
}
