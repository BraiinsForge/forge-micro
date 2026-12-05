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

//! The records of each severity that one boot wrote.

use crate::Severity;

/// The records of each severity, by discriminant. They stay out of the
/// retained header, so they restart at each boot.
pub(crate) struct Counts([u32; Severity::ALL.len()]);

impl Counts {
    pub(crate) const fn new() -> Self {
        Self([0; Severity::ALL.len()])
    }

    /// Adds one record of `severity`.
    pub(crate) fn add(&mut self, severity: Severity) {
        let count = &mut self.0[severity as usize];
        *count = count.wrapping_add(1);
    }

    /// The records of `severity`.
    pub(crate) fn get(&self, severity: Severity) -> u32 {
        self.0[severity as usize]
    }
}
