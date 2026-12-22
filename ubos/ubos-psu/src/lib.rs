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

//! Async PSU driver for the BMM101 miniminer hashboard.
//!
//! Generic over `embedded_hal_async::i2c::I2c`. Runs unchanged on
//! Linux (via `embedded-i2c-unix`) and on rp2040/rp2350 (via
//! `embassy-rp::i2c`).
//!
//! A [`PsuDescriptor`] says what a supply can do and names the builder
//! of its driver. A board builds the driver through that builder, one
//! [`PowerSupply`] over the driver, and spawns
//! [`PowerSupply::run`] with the [`Runner`] that [`Handle::take`]
//! returns; every other task reaches the PSU through a copy of the
//! [`Handle`].
//!
//! The PSU task is the one caller of a driver, so a driver holds no lock.
//! It keeps its bus in a [`Bounded`], which ends every transfer inside
//! [`TRANSFER_TIMEOUT`], and it brings its device up behind an
//! [`InitGate`] on the first call that needs it.
//!
//! # Series
//!
//! The task pushes each value when a read of its round measures it, so
//! each series gets a value once for each [`POWER_STATS_INTERVAL`].
//!
//! - `psu_set_voltage_volts` is the voltage that the supply landed the
//!   last commanded rail on, which is the request rounded to the step of
//!   the supply. It is the only series of the setpoint.
//! - `psu_voltage_volts` is a measured voltage of that rail. Its `type`
//!   label is the [`VoltageSource`] of the read, and a board that has
//!   both sources has one series for each.
//! - `psu_power_watts` is the power of the supply, and its `type` label
//!   is `input` for the wall power and `output` for the rail power. A sum
//!   over `type` adds the two, so a query selects one type. A supply with
//!   no monitor on its input has no `input` series, and one with no
//!   monitor on its rail has no `output` series. The two reads of a round
//!   are one [`READ_INTERVAL`] apart, so a query that subtracts one from
//!   the other joins the values of two moments.
//! - `psu_status` has one series for each status flag of the supply
//!   under the label `flag`: `current_limit`, `thermal_shutdown`,
//!   `overvoltage` and `undervoltage`. A series reads 1 while the supply
//!   raises its flag.
//!
//! The temperature of a supply that has a sensor goes to thermal as a
//! reading, and thermal pushes its series.

#![cfg_attr(not(test), no_std)]
// Embassy executors do not require `Send`; adding the bound to
// every trait method's future would force every I2C impl and all
// internal state to be `Send`, which is not free on no_std.
#![allow(async_fn_in_trait)]
// Hardware register getters are intentionally side-effect-free
// returns; #[must_use] sprinkled across every accessor is noise.
#![allow(clippy::must_use_candidate)]
// Bounded casts inside hardware drivers (DAC byte, register
// pointer) are safe by construction; the math above each cast
// rejects out-of-range values explicitly.
#![allow(clippy::cast_possible_truncation)]

#[cfg(all(feature = "test-util", target_os = "none"))]
compile_error!("`test-util` makes test helpers public. Do not enable it for a bare-metal target.");

pub mod bfm;
pub mod bmm;
mod bus;
#[cfg(test)]
#[path = "tests/clock.rs"]
mod clock;
mod descriptor;
mod error;
pub mod forge_axe;
mod heartbeat;
mod ina230;
mod init;
#[cfg(test)]
#[path = "tests/pin.rs"]
mod pin;
mod pmbus;
mod psu;
mod sic45x;
mod status;
mod supply;
mod tmp102;
mod tps53647;
mod tps6287x;

pub use bfm::{BFM_PSU, BfmPsu, BfmPsuDriver};
pub use bmm::{BMM_PSU, BmmPsu, BmmPsuDriver};
pub use bus::{Bounded, TRANSFER_TIMEOUT, Timed};
pub use descriptor::{PsuBuilder, PsuDescriptor};
pub use error::{BusFault, CommandError, Error, PsuFailure};
pub use forge_axe::{FAPS0001_PSU, ForgeAxePsu, ForgeAxePsuDriver};
pub use init::InitGate;
pub use psu::{MODEL_LEN, ModelString, PsuDriver, StatusHold, VoltageSource};
pub use status::{FaultKind, StatusFlags};
pub use supply::{
    COMMAND_GRACE, Handle, POWER_STATS_INTERVAL, PowerSupply, PsuReading, PsuSubscription,
    READ_INTERVAL, Runner,
};

ubos_events::events! {
    psu_fault_raised(kind: FaultKind) error = "PSU fault: {}",
    psu_fault_cleared(kind: FaultKind) info = "The PSU no longer reports the fault: {}",
    psu_comms_lost(cause: PsuFailure) error = "The PSU does not answer: {}",
    psu_comms_restored() info = "The PSU answers again",
    psu_heartbeat_lost(cause: PsuFailure) warn = "The PSU heartbeat stopped: {}",
    psu_heartbeat_restored() info = "The PSU heartbeat works again",
    psu_temperature_lost(cause: PsuFailure) warn = "The temperature sensor of the PSU gives no reading: {}",
    psu_temperature_restored() info = "The temperature sensor of the PSU reads again",
    psu_init_failed(cause: PsuFailure) error = "PSU init failed: {}. The PSU is off until a restart",
    psu_power_good_low() warn = "The PSU reports no power-good after the enable",
}
