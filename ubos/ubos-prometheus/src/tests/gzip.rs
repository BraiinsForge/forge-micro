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

//! Coverage for the gzip encoder: a reference decoder restores every body
//! it encodes, and the header match finds gzip among the codings.

extern crate std;

use std::fmt::Write;
use std::io::Read;
use std::string::String;
use std::vec::Vec;

use super::{CHUNK_BODY_BYTES, CHUNK_BYTES, Encoder, MAX_DISTANCE, MAX_MATCH, accepts_gzip};

fn encode(body: &[u8]) -> Vec<u8> {
    let mut encoder = Encoder::new(body);
    let mut chunk = [0; CHUNK_BYTES];
    let mut stream = Vec::new();
    loop {
        let len = encoder.fill(&mut chunk);
        if len == 0 {
            return stream;
        }
        stream.extend_from_slice(&chunk[..len]);
    }
}

fn decode(stream: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    flate2::read::GzDecoder::new(stream)
        .read_to_end(&mut body)
        .expect("BUG: the stream decodes");
    body
}

/// Bytes with no repeat a match can use.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x2545_f491u32;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state.to_le_bytes()[0]
        })
        .collect()
}

fn exposition(chips: u64) -> String {
    let mut body = String::new();
    for chip in 0..chips {
        writeln!(
            body,
            "chip_nominal_hps{{chip_addr=\"{chip}\",hashboard=\"1\"}} {} 1796644573{:03}",
            148_952_000_000 + 7_919 * chip,
            chip % 1000,
        )
        .expect("BUG: a string takes every write");
    }
    body
}

#[test]
fn an_empty_body_is_a_stream_that_decodes_to_nothing() {
    assert_eq!(decode(&encode(b"")), b"");
}

#[test]
fn a_body_shorter_than_a_match_survives() {
    for body in [&b"a"[..], b"ab", b"abc"] {
        assert_eq!(decode(&encode(body)), body);
    }
}

#[test]
fn an_exposition_survives_and_shrinks() {
    let body = exposition(3000);
    let stream = encode(body.as_bytes());
    assert_eq!(decode(&stream), body.as_bytes());
    assert!(stream.len() * 3 < body.len());
}

#[test]
fn bytes_with_no_repeat_survive() {
    let body = noise(100_000);
    assert_eq!(decode(&encode(&body)), body);
}

#[test]
fn every_byte_value_survives() {
    let body: Vec<u8> = (0..=u8::MAX).collect();
    assert_eq!(decode(&encode(&body)), body);
}

#[test]
fn a_run_of_one_byte_survives_at_every_length_around_the_longest_match() {
    for len in MAX_MATCH - 2..=MAX_MATCH * 2 + 2 {
        let body = std::vec![b'x'; len];
        assert_eq!(decode(&encode(&body)), body);
    }
}

#[test]
fn a_chunk_encodes_a_bounded_part_of_a_long_run() {
    let body = std::vec![b'x'; 1 << 20];
    let mut encoder = Encoder::new(&body);
    let mut chunk = [0; CHUNK_BYTES];
    let mut stream = Vec::new();
    loop {
        let start = encoder.position;
        let len = encoder.fill(&mut chunk);
        // The last match of a chunk starts under the bound and can end
        // one match past it.
        assert!(encoder.position - start < CHUNK_BODY_BYTES + MAX_MATCH);
        if len == 0 {
            break;
        }
        stream.extend_from_slice(&chunk[..len]);
    }
    assert_eq!(decode(&stream), body);
}

#[test]
fn a_repeat_at_every_distance_class_survives() {
    let phrase = b"the same phrase, a second time";
    for gap in [
        0,
        1,
        5,
        200,
        4000,
        5000,
        MAX_DISTANCE - 40,
        MAX_DISTANCE,
        MAX_DISTANCE + 40,
    ] {
        let mut body = phrase.to_vec();
        body.extend(noise(gap));
        body.extend_from_slice(phrase);
        assert_eq!(decode(&encode(&body)), body, "gap {gap}");
    }
}

#[test]
fn a_match_of_every_length_survives() {
    let source = noise(MAX_MATCH + 8);
    for len in 0..=MAX_MATCH + 8 {
        let mut body = source.clone();
        body.extend_from_slice(b"--");
        body.extend_from_slice(&source[..len]);
        assert_eq!(decode(&encode(&body)), body, "length {len}");
    }
}

#[test]
fn gzip_is_found_among_the_codings() {
    assert!(accepts_gzip("gzip"));
    assert!(accepts_gzip("deflate, GZIP;q=0.8, br"));
    assert!(!accepts_gzip(""));
    assert!(!accepts_gzip("deflate, br"));
    assert!(!accepts_gzip("x-gzip2"));
}

#[test]
fn gzip_with_a_quality_of_zero_is_refused() {
    assert!(!accepts_gzip("gzip;q=0"));
    assert!(!accepts_gzip("identity, gzip; Q=0.0"));
    assert!(!accepts_gzip("gzip;q=0.000, br"));
    assert!(accepts_gzip("gzip;q=0.001"));
    assert!(accepts_gzip("br;q=0, gzip"));
}
