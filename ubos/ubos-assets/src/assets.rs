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

//! The assets of a partition, read in place from its ZIP archive.

use rawzip::{CompressionMethod, ZipArchive, ZipSliceArchive, crc32};

use crate::asset::Asset;

#[cfg(test)]
#[path = "tests/assets.rs"]
mod tests;

/// The length of the asset partition. The image fills it whole, so a write
/// leaves no byte of an earlier image behind.
pub const PARTITION_LEN: u32 = 2 * 1024 * 1024;

/// The value of an erased flash byte, which pads the image after the archive.
pub const ERASED: u8 = 0xFF;

/// A failed read of an asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error {
    /// The partition holds bytes that are no ZIP archive.
    Archive,
    /// The archive compresses the asset, so the asset is no slice of it.
    Compressed,
    /// The bytes of the asset do not match their CRC-32.
    Crc,
}

/// The assets of a partition.
pub struct Assets<'a> {
    /// The archive, or `None` for an erased partition.
    archive: Option<ZipSliceArchive<&'a [u8]>>,
}

impl<'a> Assets<'a> {
    /// The assets of `partition`, an archive followed by erased bytes.
    ///
    /// The record at the end of the archive is searched for over the whole
    /// partition, so a byte that is not erased after the archive does not
    /// hide it.
    ///
    /// # Errors
    ///
    /// Fails when the partition holds bytes that are no archive.
    pub fn new(partition: &'a [u8]) -> Result<Self, Error> {
        let locator = ZipArchive::with_max_search_space(partition.len() as u64);
        let archive = match locator.locate_in_slice(partition) {
            Ok(archive) => Some(archive),
            Err(_) if partition.iter().all(|&byte| byte == ERASED) => None,
            Err(_) => return Err(Error::Archive),
        };
        Ok(Self { archive })
    }

    /// The bytes of `asset`, in place in the partition, or `None` when the
    /// partition holds no such asset.
    ///
    /// # Errors
    ///
    /// Fails when the archive is damaged, or when the asset is compressed or
    /// does not match its CRC-32.
    pub fn get(&self, asset: Asset) -> Result<Option<&[u8]>, Error> {
        let Some(archive) = &self.archive else {
            return Ok(None);
        };
        for entry in archive.entries() {
            let entry = entry.map_err(|_| Error::Archive)?;
            if entry.file_path().as_ref() != asset.file_name().as_bytes() {
                continue;
            }
            if entry.compression_method() != CompressionMethod::STORE {
                return Err(Error::Compressed);
            }
            let stored = archive
                .get_entry(entry.wayfinder())
                .map_err(|_| Error::Archive)?;
            if crc32(stored.data()) != stored.claim_verifier().crc {
                return Err(Error::Crc);
            }
            return Ok(Some(stored.data()));
        }
        Ok(None)
    }
}
