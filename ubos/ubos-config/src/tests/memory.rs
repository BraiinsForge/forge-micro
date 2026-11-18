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

//! A config store in memory that the tests of several modules share.
//!
//! It holds its records in a map, so a test reads back what the code
//! under test stored.

extern crate std;

use core::convert::Infallible;
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::storage::Storage;

/// A store in memory, so the tests run on every feature set of the crate
/// and read back what the code under test stored.
#[derive(Default)]
pub(crate) struct Memory {
    /// The record under each key.
    pub(crate) records: BTreeMap<u8, Vec<u8>>,
}

impl Storage for Memory {
    type Error = Infallible;

    async fn load<'b>(
        &mut self,
        key: u8,
        buffer: &'b mut [u8],
    ) -> Result<Option<&'b [u8]>, Self::Error> {
        let Some(record) = self.records.get(&key) else {
            return Ok(None);
        };
        let stored = &mut buffer[..record.len()];
        stored.copy_from_slice(record);
        Ok(Some(stored))
    }

    async fn store(&mut self, key: u8, data: &[u8]) -> Result<(), Self::Error> {
        self.records.insert(key, data.to_vec());
        Ok(())
    }
}
