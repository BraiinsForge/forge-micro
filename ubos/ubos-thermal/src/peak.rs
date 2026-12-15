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

//! The coolest, the mean and the hottest reading of a group whose
//! members answer in turn, such as the chips of a chain or the sensors of
//! a hashboard, held in a few numbers whatever the size of the group.
//!
//! Between two readings of the hottest member every reading is cooler,
//! so the peak rises to a hotter reading at once and falls only when a
//! pass over the group ends. A pass ends when a member answers a second
//! time, which holds for any fixed order of the members. The peak then
//! falls part of the way to the hottest reading of that pass, so it never
//! stands below it, and a member that stops answering fades from it in a
//! few passes.

use ubos_core::units::Temperature;

use crate::stats::{Accumulator, TempStats};

#[cfg(test)]
#[path = "tests/peak.rs"]
mod tests;

/// The members a group can name: a chip slot or a seven-bit I2C address,
/// each one byte.
const KEYS: usize = 1 << u8::BITS;

/// Each pass closes this part of the height of the peak above the hottest
/// reading of the pass, so the peak falls by nine tenths in eight passes.
/// The hottest die moves by a sensor step or two from one pass to the
/// next, and a part this small rides that out where a whole step would
/// pass it to the fan.
const RELEASE_DIVISOR: u32 = 4;

/// Lower `peak` by a [`RELEASE_DIVISOR`]th of its height above `hottest`,
/// rounded up so that it reaches `hottest`.
fn release(peak: Temperature, hottest: Temperature) -> Temperature {
    let height = peak.millicelsius().abs_diff(hottest.millicelsius());
    let step = height.div_ceil(RELEASE_DIVISOR);
    Temperature::from_millicelsius(peak.millicelsius().saturating_sub_unsigned(step))
}

/// The peak, the mean and the coolest of the readings of one group.
pub(crate) struct Peak {
    /// Absent until a member answers.
    max: Option<Temperature>,
    /// The last complete pass, which gives the mean and the coolest
    /// reading. Absent until a pass ends.
    last_pass: Option<TempStats>,
    /// The readings of the pass in progress.
    pass: Option<Accumulator>,
    /// One bit for each member that answered in the pass in progress.
    seen: [u32; KEYS / u32::BITS as usize],
}

impl Peak {
    pub(crate) const fn new() -> Self {
        Self {
            max: None,
            last_pass: None,
            pass: None,
            seen: [0; KEYS / u32::BITS as usize],
        }
    }

    /// Take `value`, which the member `key` of the group read.
    pub(crate) fn record(&mut self, key: u8, value: Temperature) {
        let word = usize::from(key) / u32::BITS as usize;
        let bit = 1 << (u32::from(key) % u32::BITS);
        if self.seen[word] & bit != 0 {
            self.end_pass();
        }
        self.seen[word] |= bit;
        self.pass = Some(match self.pass.take() {
            Some(pass) => pass.include(value),
            None => value.into(),
        });
        self.max = Some(self.max.map_or(value, |max| max.max(value)));
    }

    /// Lower the peak toward the hottest reading of the pass that ended,
    /// and keep the mean and the coolest reading of that pass.
    fn end_pass(&mut self) {
        self.seen = [0; KEYS / u32::BITS as usize];
        let Some(pass) = self.pass.take().map(Accumulator::stats) else {
            return;
        };
        self.last_pass = Some(pass);
        self.max = self.max.map(|max| release(max, pass.max));
    }

    /// Whether no member answered a second time yet, so no pass ended.
    pub(crate) fn in_first_pass(&self) -> bool {
        self.last_pass.is_none()
    }

    /// The peak, with the mean and the coolest of the last complete pass
    /// or, before the first pass ends, of the readings so far. `None`
    /// until a member answers.
    pub(crate) fn stats(&self) -> Option<TempStats> {
        let max = self.max?;
        let pass = self.last_pass.or(self.pass.map(Accumulator::stats))?;
        Some(TempStats { max, ..pass })
    }
}
