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

//! Builds the image of the brand asset partition from a brand directory, for
//! the factory to write into the partition on its own.
//!
//! Usage: `assets-image <brand directory> <image file>`.

use std::error::Error;
use std::path::Path;
use std::{env, fs, io};

use ubos_assets::{Asset, image};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();
    let [_, directory, image_file] = args.as_slice() else {
        return Err("usage: assets-image <brand directory> <image file>".into());
    };

    // In the order of `Asset::ALL`, so the same directory always gives the
    // same image.
    let mut files = Vec::new();
    for asset in Asset::ALL {
        let name = asset.file_name();
        let path = Path::new(directory).join(name);
        match fs::read(&path) {
            Ok(bytes) => {
                eprintln!("{asset:?}: {name}, {} B", bytes.len());
                files.push((name, bytes));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("{asset:?}: no file");
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        }
    }
    // A brand can lack an asset, but an image with none is a wrong directory.
    if files.is_empty() {
        return Err(format!("{directory}: the directory holds no asset file").into());
    }

    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice()))
        .collect();
    fs::write(image_file, image(&files)?)?;
    Ok(())
}
