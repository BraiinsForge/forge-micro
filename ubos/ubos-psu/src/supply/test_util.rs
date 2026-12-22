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

//! What the PSU task does to its statics, for a test that drives a
//! consumer of them with no PSU task of its own.
//!
//! These are methods of the runner because its holder is the one writer
//! of the statics.

use portable_atomic::Ordering;

use ubos_core::units::{Power, Voltage};

use super::{PsuReading, Runner, STATE};

#[allow(clippy::unused_self)]
impl Runner {
    /// Record a rail cut, or the end of one, as a rail command does.
    pub fn publish_rail_cut(&self, cut: bool) {
        STATE.rail_cut.store(cut, Ordering::SeqCst);
    }

    /// Publish a reading with `power` on both sides of the supply, as a
    /// round whose reads all succeeded does.
    pub fn publish_power(&self, power: Power) {
        STATE.reading.sender().send(PsuReading {
            wall_power: Some(power),
            rail_power: Some(power),
            output_voltage_set: Voltage::from_mv(0),
            output_voltage_measured: Voltage::from_mv(0),
            timestamp_ms: 0,
            sensor_fault: false,
        });
    }
}
