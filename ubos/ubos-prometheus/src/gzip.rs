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

//! A gzip encoder for the scrape body. It writes one deflate block with
//! the fixed Huffman codes of RFC 1951 inside the framing of RFC 1952.
//!
//! The encoder is this crate's own because the firmware has no allocator
//! and a scrape runs beside the mining tasks.

use embedded_io_async::Write;

#[cfg(test)]
#[path = "tests/gzip.rs"]
mod tests;

/// Bytes of the stream one write to the socket carries.
const CHUNK_BYTES: usize = 2048;

/// Bytes one step of the encoder writes at most. The header is the
/// longest step, and the bits it leaves take one byte more.
const STEP_BYTES: usize = 16;

const _: () = assert!(CHUNK_BYTES >= STEP_BYTES);

/// Bytes of the body one chunk encodes at most, so that a body that
/// compresses well cannot hold the other tasks for many times its chunk.
/// At this size the slowest board that takes the feature encodes one
/// chunk in under a millisecond, and a bound up to sixteen times larger
/// did not make its scrape faster.
const CHUNK_BODY_BYTES: usize = 4096;
const _: () = assert!(STEP_BYTES > HEADER.len());

/// The magic, the deflate method, no flags, no time and an unknown system.
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];

/// The mark of a last block with fixed codes, and its width in bits.
const FINAL_FIXED_BLOCK: (u32, u32) = (0b011, 3);

/// The code that ends a block, and its width in bits.
const END_OF_BLOCK: (u32, u32) = (0, 7);

const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_DISTANCE: usize = 32_768;

/// A match of the minimum length from further back than this takes more
/// bits than its three literals.
const SHORT_MATCH_REACH: usize = 4096;

/// The first literal with the wide code, then the first code and the
/// bits of each width.
const WIDE_LITERAL: u32 = 144;
const NARROW_LITERAL_CODE: u32 = 0x30;
const NARROW_LITERAL_BITS: u32 = 8;
const WIDE_LITERAL_CODE: u32 = 0x190;
const WIDE_LITERAL_BITS: u32 = 9;

/// The first length symbol with the wide code, as an index into
/// [`LENGTH_BASE`], then the first code and the bits of each width.
const WIDE_LENGTH: u32 = 23;
const NARROW_LENGTH_CODE: u32 = 1;
const NARROW_LENGTH_BITS: u32 = 7;
const WIDE_LENGTH_CODE: u32 = 0xc0;
const WIDE_LENGTH_BITS: u32 = 8;

const DISTANCE_CODE_BITS: u32 = 5;

/// The shortest length of each length symbol, and the count of extra bits
/// that select a length above it.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];

/// The same two tables for the distance symbols.
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

const TABLE_BITS: u32 = 10;
const TABLE_ENTRIES: usize = 1 << TABLE_BITS;
const HASH_MULTIPLIER: u32 = 0x9e37_79b1;

const CRC_POLYNOMIAL: u32 = 0xedb8_8320;
const CRC_TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    let mut byte = 0u32;
    while index < table.len() {
        let mut crc = byte;
        let mut bit = 0;
        while bit < u8::BITS {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ CRC_POLYNOMIAL
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
        byte += 1;
    }
    table
}

/// Whether an `Accept-Encoding` value names gzip and does not refuse it.
pub(crate) fn accepts_gzip(accept_encoding: &str) -> bool {
    accept_encoding.split(',').any(|coding| {
        let mut parts = coding.split(';');
        let names_gzip = parts
            .next()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("gzip"));
        names_gzip && !parts.any(is_zero_quality)
    })
}

/// Whether a parameter of a coding is a quality of zero, which is how a
/// client refuses the coding.
fn is_zero_quality(parameter: &str) -> bool {
    let Some((name, value)) = parameter.split_once('=') else {
        return false;
    };
    let value = value.trim();
    name.trim().eq_ignore_ascii_case("q")
        && !value.is_empty()
        && value.bytes().all(|digit| matches!(digit, b'0' | b'.'))
}

/// Send `body` to `sink` as one gzip stream.
///
/// # Errors
///
/// When the sink fails.
pub(crate) async fn send<W: Write>(sink: &mut W, body: &[u8]) -> Result<(), W::Error> {
    let mut encoder = Encoder::new(body);
    let mut chunk = [0; CHUNK_BYTES];
    loop {
        let len = encoder.fill(&mut chunk);
        if len == 0 {
            return Ok(());
        }
        sink.write_all(chunk.get(..len).unwrap_or(&[])).await?;
        // A write that the send buffer takes whole does not wait, so the
        // other tasks would not run between two chunks.
        embassy_futures::yield_now().await;
    }
}

enum Stage {
    Header,
    Body,
    Trailer,
    Done,
}

/// The bytes of one chunk as the encoder fills it.
struct Chunk<'a> {
    bytes: &'a mut [u8; CHUNK_BYTES],
    len: usize,
}

impl Chunk<'_> {
    fn free(&self) -> usize {
        CHUNK_BYTES - self.len
    }

    fn put(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        }
    }

    fn extend(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.put(byte);
        }
    }
}

/// The state of one stream. The body is the search window, so a match
/// reaches back into bytes an earlier chunk already encoded.
struct Encoder<'a> {
    body: &'a [u8],
    position: usize,
    /// The last position at which each hash of three bytes was seen.
    table: [u32; TABLE_ENTRIES],
    /// Bits the stream holds past its last whole byte, the first in bit 0.
    bits: u64,
    bit_count: u32,
    crc: u32,
    stage: Stage,
}

impl<'a> Encoder<'a> {
    fn new(body: &'a [u8]) -> Self {
        Self {
            body,
            position: 0,
            table: [0; TABLE_ENTRIES],
            bits: 0,
            bit_count: 0,
            crc: u32::MAX,
            stage: Stage::Header,
        }
    }

    /// Write the next bytes of the stream into `chunk` and return their
    /// count, which is zero once the stream has ended.
    fn fill(&mut self, chunk: &mut [u8; CHUNK_BYTES]) -> usize {
        let mut chunk = Chunk {
            bytes: chunk,
            len: 0,
        };
        let start = self.position;
        while chunk.free() >= STEP_BYTES && self.position - start < CHUNK_BODY_BYTES {
            match self.stage {
                Stage::Header => {
                    chunk.extend(&HEADER);
                    self.push(FINAL_FIXED_BLOCK.0, FINAL_FIXED_BLOCK.1);
                    self.stage = Stage::Body;
                }
                Stage::Body if self.position < self.body.len() => self.token(),
                Stage::Body => self.stage = Stage::Trailer,
                Stage::Trailer => {
                    self.push(END_OF_BLOCK.0, END_OF_BLOCK.1);
                    self.bit_count = self.bit_count.next_multiple_of(u8::BITS);
                    self.flush(&mut chunk);
                    self.checksum(start);
                    chunk.extend(&(!self.crc).to_le_bytes());
                    // The trailer holds the length modulo 2^32.
                    let length = u64::try_from(self.body.len()).unwrap_or_default();
                    chunk.extend(length.to_le_bytes().get(..size_of::<u32>()).unwrap_or(&[]));
                    self.stage = Stage::Done;
                    return chunk.len;
                }
                Stage::Done => break,
            }
            self.flush(&mut chunk);
        }
        self.checksum(start);
        chunk.len
    }

    /// Add the body from `start` to the position to the checksum.
    fn checksum(&mut self, start: usize) {
        for &byte in self.body.get(start..self.position).unwrap_or(&[]) {
            let [low, ..] = self.crc.to_le_bytes();
            self.crc = CRC_TABLE[usize::from(low ^ byte)] ^ (self.crc >> u8::BITS);
        }
    }

    /// Encode a match or one literal at the position.
    fn token(&mut self) {
        let (length, distance) = self.find_match();
        if length < MIN_MATCH || (length == MIN_MATCH && distance > SHORT_MATCH_REACH) {
            if let Some(&byte) = self.body.get(self.position) {
                self.literal(byte);
            }
            self.position += 1;
            return;
        }
        self.position += length;

        let length = u16::try_from(length).unwrap_or(u16::MAX);
        let (symbol, base, extra) = lookup(&LENGTH_BASE, &LENGTH_EXTRA, length);
        if symbol < WIDE_LENGTH {
            self.code(NARROW_LENGTH_CODE + symbol, NARROW_LENGTH_BITS);
        } else {
            self.code(WIDE_LENGTH_CODE + symbol - WIDE_LENGTH, WIDE_LENGTH_BITS);
        }
        self.push(u32::from(length - base), extra);

        let distance = u16::try_from(distance).unwrap_or(u16::MAX);
        let (symbol, base, extra) = lookup(&DISTANCE_BASE, &DISTANCE_EXTRA, distance);
        self.code(symbol, DISTANCE_CODE_BITS);
        self.push(u32::from(distance - base), extra);
    }

    /// The length and the distance of the match the table holds for the
    /// three bytes at the position, with a length of zero for none.
    fn find_match(&mut self) -> (usize, usize) {
        let rest = self.body.get(self.position..).unwrap_or(&[]);
        let Some(&[first, second, third]) = rest.first_chunk() else {
            return (0, 0);
        };
        let hash = u32::from_le_bytes([first, second, third, 0]).wrapping_mul(HASH_MULTIPLIER)
            >> (u32::BITS - TABLE_BITS);
        let Some(slot) = usize::try_from(hash)
            .ok()
            .and_then(|hash| self.table.get_mut(hash))
        else {
            return (0, 0);
        };
        let candidate = usize::try_from(*slot).unwrap_or(usize::MAX);
        *slot = u32::try_from(self.position).unwrap_or(u32::MAX);

        // An empty slot reads as position zero, which the compare below
        // judges like any other candidate.
        let distance = match self.position.checked_sub(candidate) {
            Some(distance) if (1..=MAX_DISTANCE).contains(&distance) => distance,
            _ => return (0, 0),
        };
        let earlier = self.body.get(candidate..).unwrap_or(&[]);
        let length = earlier
            .iter()
            .zip(rest)
            .take(MAX_MATCH)
            .take_while(|(earlier, now)| earlier == now)
            .count();
        (length, distance)
    }

    fn literal(&mut self, byte: u8) {
        let literal = u32::from(byte);
        if literal < WIDE_LITERAL {
            self.code(NARROW_LITERAL_CODE + literal, NARROW_LITERAL_BITS);
        } else {
            self.code(
                WIDE_LITERAL_CODE + literal - WIDE_LITERAL,
                WIDE_LITERAL_BITS,
            );
        }
    }

    /// Append a Huffman code, which the stream holds from its highest bit.
    fn code(&mut self, code: u32, width: u32) {
        self.push(code.reverse_bits() >> (u32::BITS - width), width);
    }

    /// Append the low `width` bits of `value`, lowest first.
    fn push(&mut self, value: u32, width: u32) {
        self.bits |= u64::from(value) << self.bit_count;
        self.bit_count += width;
    }

    /// Move the whole bytes of the pending bits to `chunk`.
    fn flush(&mut self, chunk: &mut Chunk<'_>) {
        while self.bit_count >= u8::BITS {
            let [low, ..] = self.bits.to_le_bytes();
            chunk.put(low);
            self.bits >>= u8::BITS;
            self.bit_count -= u8::BITS;
        }
    }
}

/// The symbol of `value` in a base table, with its base and its count of
/// extra bits.
fn lookup(bases: &[u16], extras: &[u32], value: u16) -> (u32, u16, u32) {
    let index = bases
        .partition_point(|&base| base <= value)
        .saturating_sub(1);
    (
        u32::try_from(index).unwrap_or_default(),
        bases.get(index).copied().unwrap_or(value),
        extras.get(index).copied().unwrap_or_default(),
    )
}
