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

use super::*;
use crate::assets::PARTITION_LEN;
use crate::image::{archive, image};

const SVG: &[u8] = b"<svg/>";

fn partition(files: &[(&str, &[u8])]) -> Vec<u8> {
    image(files).expect("the files fit")
}

#[test]
fn an_asset_reads_in_place_whatever_its_length() {
    let logo: Vec<u8> = (0..=u8::MAX).cycle().take(3 * 4096 + 1).collect();
    let partition = partition(&[
        ("display.png", &logo),
        ("logo.svg", SVG),
        ("brand.json", b"{}"),
    ]);
    let assets = Assets::new(&partition).expect("opens");

    let bytes = assets
        .get(Asset::DisplayLogo)
        .expect("reads")
        .expect("is there");
    assert_eq!(bytes, logo.as_slice());
    assert!(partition.as_ptr_range().contains(&bytes.as_ptr()));
    assert_eq!(assets.get(Asset::WebLogo), Ok(Some(SVG)));
    assert_eq!(assets.get(Asset::Favicon), Ok(None));
    assert_eq!(partition.len(), PARTITION_LEN as usize);
}

#[test]
fn an_erased_partition_holds_no_asset() {
    let partition = vec![ERASED; PARTITION_LEN as usize];
    let assets = Assets::new(&partition).expect("opens");
    assert_eq!(assets.get(Asset::WebLogo), Ok(None));
}

#[test]
fn a_byte_that_is_not_erased_after_the_archive_does_not_hide_it() {
    let mut partition = partition(&[("logo.svg", SVG)]);
    let last = partition.len() - 1;
    partition[last] = 0;
    let assets = Assets::new(&partition).expect("opens");
    assert_eq!(assets.get(Asset::WebLogo), Ok(Some(SVG)));
}

#[test]
fn a_partition_of_other_bytes_holds_no_archive() {
    let partition = vec![0; 4096];
    assert_eq!(Assets::new(&partition).err(), Some(Error::Archive));
}

#[test]
fn a_flipped_byte_fails_the_crc() {
    let mut partition = partition(&[("logo.svg", SVG)]);
    let at = partition
        .windows(SVG.len())
        .position(|bytes| bytes == SVG)
        .expect("is stored");
    partition[at] ^= 1;
    let assets = Assets::new(&partition).expect("opens");
    assert_eq!(assets.get(Asset::WebLogo), Err(Error::Crc));
}

#[test]
fn a_compressed_asset_fails() {
    let partition = archive(&[("logo.svg", SVG)], CompressionMethod::DEFLATE).expect("builds");
    let assets = Assets::new(&partition).expect("opens");
    assert_eq!(assets.get(Asset::WebLogo), Err(Error::Compressed));
}
