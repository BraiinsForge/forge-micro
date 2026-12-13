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

//! The filter of the ambient temperature.
//!
//! An [`AmbientFilter`] is an exponential low-pass of the readings of the
//! ambient sensor. Such a sensor can read in steps of one degree, and
//! with the air near a step its reading changes between two values many
//! times in a minute. The part of the readings that shows each value
//! tells where the air stands between the two, and a low-pass keeps it.
//!
//! The first reading sets the value, so the filter adds no time to a
//! start. Air that heats by one degree in a minute leaves the value half
//! a degree behind.

use ubos_core::units::Temperature;

use crate::filter::SAMPLES;

#[cfg(test)]
#[path = "tests/ambient.rs"]
mod tests;

/// The samples in which the value follows the air, which changes in
/// many minutes.
const FOLLOW_SAMPLES: f64 = 30.0;

/// The smoothed temperature of the air around the board. The thermal
/// loop ends a sample on each of its ticks, so a sensor that is silent
/// for [`SAMPLES`] ticks yields `None`, and its next reading sets the
/// value again.
pub struct AmbientFilter {
    /// In degrees Celsius, as of the last sample that had a reading. It
    /// stays a float, because a value rounded to millidegrees stops short
    /// of a near reading.
    smoothed: Option<f64>,
    /// The hottest reading of this sample, in degrees Celsius.
    hottest: Option<f64>,
    /// The samples that ended since the value last moved.
    silent: usize,
}

impl AmbientFilter {
    /// The filter with no reading.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            smoothed: None,
            hottest: None,
            silent: 0,
        }
    }

    /// Take `reading` into this sample. A sample counts once and with its
    /// hottest reading, so the value follows the air in time and not in
    /// the count of the readings.
    pub fn update(&mut self, reading: Temperature) {
        let reading = reading.celsius_f64();
        self.hottest = Some(self.hottest.map_or(reading, |hottest| hottest.max(reading)));
    }

    /// The value with this sample in it, in degrees Celsius. A sample
    /// after silent ones moves the value by their steps too.
    fn followed(&self) -> Option<f64> {
        let Some(reading) = self.hottest else {
            return self.smoothed;
        };
        let Some(mut smoothed) = self.smoothed else {
            return Some(reading);
        };
        for _ in 0..self.silent {
            smoothed += (reading - smoothed) / FOLLOW_SAMPLES;
        }
        Some(smoothed)
    }

    /// The smoothed temperature, or `None` when no reading fell inside
    /// the last [`SAMPLES`] samples.
    #[must_use]
    pub fn value(&self) -> Option<Temperature> {
        self.followed().map(Temperature::from_celsius_f64)
    }

    /// End this sample and start the next one.
    pub fn end_sample(&mut self) {
        if self.hottest.is_some() {
            self.smoothed = self.followed();
            self.hottest = None;
            self.silent = 0;
        }
        self.silent += 1;
        if self.silent >= SAMPLES {
            self.smoothed = None;
        }
    }
}

impl Default for AmbientFilter {
    fn default() -> Self {
        Self::new()
    }
}
