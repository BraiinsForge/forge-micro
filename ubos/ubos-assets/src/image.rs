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

//! The partition image that the factory writes: the assets in a ZIP archive,
//! each file stored as it is, then erased bytes to the end of the partition.

use std::io::{self, Write};

use rawzip::{CompressionMethod, ZipArchiveWriter};

use crate::assets::{ERASED, PARTITION_LEN};

/// The partition image of `files`, each a name and its bytes.
///
/// # Errors
///
/// Fails when the archive does not fit in the partition.
pub fn image(files: &[(&str, &[u8])]) -> io::Result<Vec<u8>> {
    let mut image = archive(files, CompressionMethod::STORE)?;
    let len = PARTITION_LEN as usize;
    if image.len() > len {
        return Err(io::Error::other("the assets do not fit in the partition"));
    }
    image.resize(len, ERASED);
    Ok(image)
}

/// The ZIP archive of `files`, each written as it is and marked as `method`.
pub(crate) fn archive(files: &[(&str, &[u8])], method: CompressionMethod) -> io::Result<Vec<u8>> {
    let mut archive = ZipArchiveWriter::new(Vec::new());
    for &(name, bytes) in files {
        let (mut entry, config) = archive
            .new_file(name)
            .compression_method(method)
            .start()
            .map_err(io::Error::other)?;
        let mut writer = config.wrap(&mut entry);
        writer.write_all(bytes)?;
        let (_, descriptor) = writer.finish().map_err(io::Error::other)?;
        entry.finish(descriptor).map_err(io::Error::other)?;
    }
    archive.finish().map_err(io::Error::other)
}
