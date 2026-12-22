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

//! What a PSU can do, and the builder of the driver that drives it.
//!
//! A [`PsuDescriptor`] is plain data. A machine holds one, and the tuner,
//! the bounds and the PSU task read the limits of the supply from it. Its
//! `builder` field names the supply, and a firmware gets the driver from
//! that field alone, so a machine and its driver cannot be paired wrong.

use core::range::RangeInclusive;

use embassy_time::Duration;
use ubos_core::units::{Power, Voltage};

use crate::PsuDriver;

/// What a PSU can do.
///
/// The ranges are of `core::range`, because a range of `core::ops` is
/// not `Copy` and a machine descriptor is.
#[derive(Clone, Copy)]
pub struct PsuDescriptor<B> {
    /// The lowest and the highest output that the supply accepts.
    pub voltage: RangeInclusive<Voltage>,
    /// The step of the output command, to the nearest millivolt.
    pub voltage_step: Voltage,
    /// The lowest and the highest wall power that the supply draws.
    /// `None` until someone measures it, so that a machine cannot offer
    /// a power target on an estimate.
    pub wall_power_range: Option<RangeInclusive<Power>>,
    /// How often the supply needs its heartbeat, or `None` for a supply
    /// with no heartbeat.
    pub heartbeat_period: Option<Duration>,
    /// The builder of the driver of this supply.
    pub builder: B,
}

/// The builder of a PSU driver: a value with no data that names one
/// supply. `Io` is what the firmware hands over, which is the bus and
/// any pin that the supply is wired to.
pub trait PsuBuilder<Io>: Copy {
    /// The driver that [`Self::build`] returns and the PSU task owns.
    type Driver: PsuDriver;

    /// Build the driver of the supply that `descriptor` describes, over
    /// `io`.
    fn build(self, descriptor: &PsuDescriptor<Self>, io: Io) -> Self::Driver;
}
