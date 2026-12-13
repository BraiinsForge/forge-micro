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

//! The readings that the loop passes to a tuner.

use embassy_time::Instant;
use ubos_core::units::{Frequency, Hashrate, Temperature, Voltage};
use ubos_psu::PsuReading;

/// Readings of one chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainReadings {
    /// Chips found on the chain at its most recent bring-up.
    pub chips: u16,
    /// The frequency last set on the chain.
    pub frequency: Frequency,
    /// The hottest die temperature reported, `None` before the first
    /// reading and while the chain reports no die.
    pub hottest: Option<Temperature>,
    /// Smoothed hashrate.
    pub hashrate: Hashrate,
}

/// Readings the loop passes to one step.
#[derive(Clone, Copy)]
pub struct Readings<const CHAINS: usize> {
    /// When the readings were taken.
    pub now: Instant,
    /// Rail voltage last applied by a successful command, independent of PSU samples.
    /// A sample can predate the last successful rail write, so its setpoint can be stale.
    pub voltage: Voltage,
    /// The last PSU sample, `None` before the first one.
    pub psu: Option<PsuReading>,
    /// The configured die temperature at which mining stops. `None` when no
    /// die temperature stops it.
    pub dangerous_chip_temp: Option<Temperature>,
    /// One entry per chain connector, `None` where no chain was found.
    pub chains: [Option<ChainReadings>; CHAINS],
}
