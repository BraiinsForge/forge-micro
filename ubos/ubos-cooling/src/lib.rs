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

//! Fan controller task: subscribes to the thermal subsystem, drives
//! the board fan via the `FanOutput` trait, reads the tachometers via
//! `TachReader`, and publishes the resulting `FanState` as the sole
//! writer. Generic over the thermal source, fan output, and tach reader
//! to stay portable across boards. A board may carry several fans; each
//! tachometer publishes its own labeled `fan_rpm` series. A board
//! whose fans sit behind a fan controller chip takes its driver from
//! here: [`emc2302_1`] drives the EMC2302-1.
//!
//! The duty comes from the PID under `FanMode::Auto`, from the heat
//! balance of `balance.rs` under `FanMode::Balance`, and from the
//! configured constant under `FanMode::Fixed`. The dangerous temperature
//! flag is not part of that choice: it forces the fan to full in every
//! mode while the rail is on. A reading with no measurement leaves the
//! fan at the duty it has.
//!
//! The task reads from the PSU handle whether the rail is cut, and the
//! output power for the heat balance. It reads from the thermal handle
//! the temperature that its law follows, and the ambient temperature for
//! the heat balance. After a
//! cut that the PSU confirmed, the fan keeps its duty for `RAIL_OFF_HOLD`
//! and then runs at the floor in either mode, until an enable starts.
//! A rail cut under the dangerous temperature flag keeps full for that
//! hold.
//!
//! Each rule of the loop is on the item that keeps it: the states and
//! their edges on `FanMachine`, the events of a step on `Event`, and the
//! series the loop publishes on `publish_state`, `publish_pid` and
//! `publish_balance`.

#![no_std]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]

// The host test binary links std for the config store, which writes files,
// and for the `rusty-fork` macro. The simulator of `test_util` keeps its
// runs in collections of std.
#[cfg(any(test, feature = "test-util"))]
extern crate std;

#[cfg(all(feature = "test-util", target_os = "none"))]
compile_error!("`test-util` makes test helpers public. Do not enable it for a bare-metal target.");

mod balance;
mod context;
mod control;
pub mod emc2302_1;
mod fan;
mod handle;
mod machine;
mod pid;
mod run;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;

pub use fan::{FanOutput, TachReader, pulses_to_rpm};
pub use handle::{FanState, Handle, Runner};
pub use run::run_cooling;
// `cooling_task!` names the tuning through this crate, so a board that
// spawns the task needs no dependency for the type alone.
pub use ubos_machine::PidTuning;

#[cfg(test)]
#[path = "tests/harness.rs"]
mod tests_harness;

#[cfg(test)]
#[path = "tests/pid.rs"]
mod tests_pid;

#[cfg(test)]
#[path = "tests/failsafe.rs"]
mod tests_failsafe;

#[cfg(test)]
#[path = "tests/fixed.rs"]
mod tests_fixed;

#[cfg(test)]
#[path = "tests/publish.rs"]
mod tests_publish;

#[cfg(test)]
#[path = "tests/rail.rs"]
mod tests_rail;

#[cfg(test)]
#[path = "tests/timeout.rs"]
mod tests_timeout;
