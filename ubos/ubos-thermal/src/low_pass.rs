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

//! The low-pass of one temperature.
//!
//! A [`LowPass`] is an exponential low-pass of the readings of one
//! temperature, and the count of samples in which it follows them is the
//! one number that tells two of them apart.
//!
//! The ambient sensor can read in steps of one degree, and with the air
//! near a step its reading changes between two values many times in a
//! minute. The part of the readings that shows each value tells where the
//! air stands between the two, and a low-pass keeps it.
//!
//! The first reading sets the value, so the filter adds no time to a
//! start. With [`AMBIENT_FOLLOW_SAMPLES`], air that heats by one degree in
//! a minute leaves the value half a degree behind.
//!
//! The hottest reading of the kind that the fan control follows moves by
//! a sensor step or two from one tick to the next, and a fan that follows
//! each step is heard. The low-pass of [`CONTROL_FOLLOW_SAMPLES`] takes
//! most of that away, and stays one sample less than that count behind a
//! board that heats.

use ubos_core::units::Temperature;

use crate::filter::SAMPLES;

#[cfg(test)]
#[path = "tests/low_pass.rs"]
mod tests;

/// The samples in which the ambient value follows the air, which changes
/// in many minutes.
const AMBIENT_FOLLOW_SAMPLES: u32 = 30;

/// The samples in which the control temperature follows the hottest
/// reading of its kind. The noise of independent readings falls to 0.38
/// of itself, and a step of the board is nine tenths done after 9 samples.
const CONTROL_FOLLOW_SAMPLES: u32 = 4;

/// One smoothed temperature. The thermal loop ends a sample on each of
/// its ticks, so a source that is silent for [`SAMPLES`] ticks yields
/// `None`, and its next reading sets the value again.
pub struct LowPass {
    /// The samples in which the value follows its readings.
    follow_samples: u32,
    /// In degrees Celsius, as of the last sample that had a reading. It
    /// stays a float, because a value rounded to millidegrees stops short
    /// of a near reading.
    smoothed: Option<f64>,
    /// The hottest reading of this sample, in degrees Celsius.
    hottest: Option<f64>,
    /// The samples that ended since the value last moved.
    silent: usize,
}

impl LowPass {
    /// The filter with no reading, which follows its readings in
    /// `follow_samples` samples.
    const fn new(follow_samples: u32) -> Self {
        Self {
            follow_samples,
            smoothed: None,
            hottest: None,
            silent: 0,
        }
    }

    /// The filter of the air around the board, with no reading.
    #[must_use]
    pub const fn ambient() -> Self {
        Self::new(AMBIENT_FOLLOW_SAMPLES)
    }

    /// The filter of the temperature that the fan control follows, with
    /// no reading.
    #[must_use]
    pub const fn control() -> Self {
        Self::new(CONTROL_FOLLOW_SAMPLES)
    }

    /// Take `reading` into this sample. A sample counts once and with its
    /// hottest reading, so the value follows its source in time and not
    /// in the count of the readings.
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
            smoothed += (reading - smoothed) / f64::from(self.follow_samples);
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
