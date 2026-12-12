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

//! ASIC mining backend over the firmware-injected chip driver.
//!
//! Owns the chip-side serial protocol and the work-dispatch loop.
//! [`Handle`] is the public surface every other crate uses to
//! observe state and issue commands. [`Miner`] is the typed state
//! machine that firmware constructs and drives. [`tuner`] holds the
//! seam the miner selects a tuner through, and the fixed and power
//! policies; the miner applies their plans.
//!
//! The same backend code (this crate and `ubos-psu`) runs on the
//! `host-runner` against a Linux tty and `/dev/i2c-N`, which is how the
//! driver is exercised without a hashboard on the bench.
//!
//! # Long-running tasks
//!
//! The `mining` module of a firmware crate spawns two tasks, and its
//! `psu` module adds one more:
//!
//! | Task | Owner | Role |
//! |------|-------|------|
//! | `chain_task` | `mining.rs` | Runs one `Chain`, which the board builds over one entry of its static `mining::CHAINS` array of `chain::Handle`. One task per hashboard chain: command dispatch, the reset pin, parser, in-flight work registry, and baud-rate switch. Pinned to Core 1 so embassy-net on Core 0 stays responsive. |
//! | `miner_task` | `mining.rs` | Drives `Miner::<T, _, CHAINS>::new(subsystems, MACHINE, chains, platform, mining).run(subsystems.config)` against the tuner `MinerConfig::tuning` selects from the firmware's tuner set `T`. Bring-up / teardown state machine: reset assert, wait until the scheduler would dispatch work, PSU up, reset release, per-chain enumeration, per-chain safe-boot configuration, start work, apply tuner plans, PSU off. |
//! | `psu_task` | `psu.rs` | Drives `ubos_psu::PowerSupply::run` with the PSU runner. Carries out the rail commands the other tasks send through the PSU handle, records the voltage each command sets, and reads the supply and publishes what it reads. The rustdoc of `PowerSupply::run` holds the order and the timing. |
//!
//! `chain_task` and `miner_task` never return under normal operation.
//! `Miner::run` responds to `Handle::shutdown` with a rail cut.
//! STOP and SHUTDOWN interrupt the state machine, as [`miner`] says.
//! After STOP, the machine waits for the end of the stop or for `Handle::shutdown`.
//! The rustdoc of `Stopped` says what ends each stop.
//! The end of the stop restarts bring-up, while SHUTDOWN ends the machine. On
//! bare metal there is no `Handle::shutdown`, so if either task ever returns the
//! task idles for 60 s between log lines, keeping the rest of the firmware
//! (network, metrics, watchdog) alive so logs can be pulled.

#![no_std]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]

// The host test binary links std for `rusty-fork` and the shared park.
#[cfg(test)]
extern crate std;

#[cfg(all(feature = "test-util", target_os = "none"))]
compile_error!("`test-util` makes test helpers public. Do not enable it for a bare-metal target.");

pub mod chain;
pub mod consts;
mod control;
#[cfg(test)]
#[path = "tests/fixture.rs"]
mod fixture;
mod hashrate;
pub mod miner;
mod park;
mod registry;
pub mod reset;
pub mod scheduler;
pub mod stats;
#[cfg(feature = "test-util")]
pub mod test_util;
pub mod tuner;

pub use chain::Chain;
pub use control::{Handle, Message, MiningState, MiningSubscription, Runner};
pub use miner::{Miner, MinerError, PlanFailure, Subsystems};
pub use park::{Park, ParkRequest};

pub use tuner::power_ramp::RetreatCause;
use ubos_core::units::{Frequency, Power, Voltage};
use ubos_psu::PsuFailure;

ubos_events::events! {
    miner_reset()                                 info  = "Miner reset",
    pool_available()                              info  = "A pool holds a job; starting",
    pool_lost()                                   warn  = "No pool holds a job; rail cut",
    temperature_unreadable()                      error = "Temperature unreadable; rail cut",
    psu_enabled()                                 info  = "PSU enabled",
    psu_enable_failed()                           warn  = "PSU enable failed",
    psu_disable_failed(cause: PsuFailure)            error = "PSU disable failed: {}. The rail can be on",
    work_initialized()                            info  = "Work initialized",
    work_initialization_failed()                  error = "Work initialization failed",
    tuner_fault()                                 error = "Tuner fault",
    tuner_plan_failed(cause: PlanFailure)         warn  = "The tuner plan failed: {}",
    tuner_unavailable()                           error = "This machine has no tuner for the configured tuning",
    chain_enumerated_chips(chain: u8, found: u8, expected: u8)
                                                   info  = "Chain {} enumerated {} of {} chips",
    chain_chip_count_mismatch(chain: u8, found: u8, expected: u8)
                                                   error = "Chain {} has {} chips, expected {}",
    chain_absent(chain: u8)                       info  = "Chain {} has no hashboard",
    bring_up_retried(cycle: u8)                   warn  = "No chain answered on cycle {}; the rail is cut and the bring-up retries",
    bring_up_completed(present: u8, wired: u8)    info  = "Bring-up complete; {} of {} chains present",
    tuner_cancel_timed_out()                      warn  = "The tuner did not stop in time",
    chain_serial_lost(chain: u8)                  error = "Chain {} lost its serial port",
    chain_version_mask_unusable(chain: u8)            error = "Chain {} is idle. The version mask of the pool has too few bits",
    chain_version_mask_usable(chain: u8)          info  = "Chain {} works again. The version mask of the pool has enough bits",
    chain_shares_dropped(chain: u8, count: u32)         warn  = "Chain {} dropped {} shares because the pool queue was full",
    chains_parked(cycles: u8)                     error = "No chain answered in {} cycles. The miner is parked until Start",
    chain_failed(chain: u8)                       error = "Chain {} failed. The miner is stopped until Start",
    chain_configure_failed(chain: u8, attempt: u8) error = "Chain {} refused its configuration on attempt {}",
    frequency_ramp_began(frequency: Frequency)    info  = "Frequency ramp started to {} MHz",
    frequency_ramp_finished(frequency: Frequency) info  = "Frequency ramp complete at {} MHz",
    frequency_ramp_target_reached(measured: Power)         info  = "Power target reached at {} W",
    frequency_ramp_target_unreachable(measured: Power, target: Power)
                                                   warn  = "The ramp ended at {} W, below the target of {} W",
    tuner_point_restored(frequency: Frequency, voltage: Voltage)
                                                   warn  = "Power fell after the target. The tuner restored {} MHz, {} V",
    tuner_power_limit_exceeded(measured: Power, limit: Power)
                                                   warn  = "Input power {} W is above the limit of {} W",
    tuner_power_target_scaled(present: u8, total: u8)
                                                   info  = "The power target follows {} of {} chains",
    frequency_ramp_retreated(frequency: Frequency, cause: RetreatCause)
                                                   warn  = "The ramp gave up at {} MHz: {}. It returns to the safe point",
}
