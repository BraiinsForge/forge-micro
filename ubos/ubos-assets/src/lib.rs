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

//! The brand assets of a board, read in place from a ZIP archive in a flash
//! partition that no update writes.
//!
//! The archive stores each file as it is, so on a board that maps its flash
//! into memory an asset is a slice of the partition and needs no copy.
//!
//! # Format
//!
//! The partition holds one ZIP archive, and erased bytes fill the rest.
//! [`Asset::file_name`] is the name that tells what a file is, and every
//! other name in the archive is ignored. A read checks the bytes of an
//! asset against the CRC-32 of the archive before it returns them.

#![cfg_attr(not(any(test, feature = "std")), no_std)]

mod asset;
mod assets;
#[cfg(any(test, feature = "std"))]
mod image;

pub use asset::{Asset, Format};
pub use assets::{Assets, ERASED, Error, PARTITION_LEN};
#[cfg(any(test, feature = "std"))]
pub use image::image;
