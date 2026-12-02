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

//! The commands that a tuner hands back to the loop.

use embassy_time::Duration;
use ubos_core::units::{Frequency, Voltage};

/// Commands the loop writes after one step.
///
/// The loop writes the frequencies that decrease, then the rail, then
/// the frequencies that increase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan<const CHAINS: usize> {
    /// Rail voltage to set, `None` to leave it.
    pub rail: Option<Voltage>,
    /// Frequency to set per chain, `None` to leave it. The loop ignores
    /// the entry of a connector with no chain.
    pub frequencies: [Option<Frequency>; CHAINS],
    /// How long the loop waits before the next step.
    pub delay: Duration,
}
