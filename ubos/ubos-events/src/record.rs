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

const _: () = assert!(core::mem::size_of::<EventRecord>() == 24);

/// Computes a stable FNV-1a 32-bit hash of a string at compile time.
///
/// Used to derive event codes from function-name slugs. The hash is
/// stable across builds and OTA updates, so records written by old
/// firmware decode correctly under new firmware.
#[must_use]
pub const fn const_fnv1a(s: &str) -> u32 {
    let bytes = s.as_bytes();
    let mut hash: u32 = 0x811c_9dc5;
    let mut index = 0;
    while index < bytes.len() {
        hash ^= bytes[index] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        index += 1;
    }
    hash
}

/// Severity of an event, encoded as a `u8` in [`EventRecord`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Severity {
    /// Informational state transition, no action required.
    Info = 0,
    /// Condition that warrants attention but did not stop mining.
    Warn = 1,
    /// Condition that caused mining to stop or a fault to occur.
    Error = 2,
}

impl Severity {
    /// Every severity, in the order of the discriminants.
    pub const ALL: [Self; 3] = [Self::Info, Self::Warn, Self::Error];

    /// `info`, `warn` or `error`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// A single encoded argument value.
///
/// Passed to [`crate::record`] and the generated emit functions to encode
/// integer arguments into the 11-byte payload of an [`EventRecord`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arg {
    /// Takes one byte of the payload.
    U8(u8),
    /// Takes two bytes of the payload.
    U16(u16),
    /// Takes four bytes of the payload.
    U32(u32),
    /// Takes one byte, as its two's-complement bit pattern.
    I8(i8),
    /// Takes two bytes, as its two's-complement bit pattern.
    I16(i16),
    /// Takes four bytes, as its two's-complement bit pattern.
    I32(i32),
}

/// A single encoded event record stored in the RAM ring.
///
/// `#[repr(C)]` and fixed at 24 bytes: three 4-byte-aligned `u32` fields,
/// one `u8` severity, and an 11-byte args payload. The 11-byte payload
/// avoids padding, since `4+4+4+1+11 = 24` is already a multiple of 4.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(C)]
pub struct EventRecord {
    /// Monotonic sequence number assigned by the ring. Total ordering.
    pub seq: u32,
    /// `wall_clock_secs()` at the moment the event was recorded.
    pub ts: u32,
    /// Stable FNV-1a hash of the event's function-name slug.
    pub code: u32,
    /// `Severity` cast to `u8`.
    pub severity: u8,
    /// Encoded argument values, little-endian, no type tags.
    pub args: [u8; 11],
}

impl EventRecord {
    /// Constant zero-initialised record for use in `static` array initialisers.
    pub const EMPTY: EventRecord = EventRecord {
        seq: 0,
        ts: 0,
        code: 0,
        severity: 0,
        args: [0u8; 11],
    };
}

/// Encodes a slice of [`Arg`] values little-endian into an 11-byte payload.
///
/// Values are packed in declaration order. If a value would overflow the
/// remaining bytes it is silently truncated; the heaviest catalogued
/// combination is two `u32` and one `u16`, totalling 10 bytes, so no
/// declared event truncates in practice.
pub(crate) fn encode_args(args: &[Arg]) -> [u8; 11] {
    let mut payload = [0u8; 11];
    let mut offset = 0usize;

    // Signed values keep their two's-complement bit pattern, which the
    // decoder reads back at the declared width, so no information is lost.
    let mut put = |bytes: &[u8]| {
        if let Some(slot) = payload.get_mut(offset..offset + bytes.len()) {
            slot.copy_from_slice(bytes);
            offset += bytes.len();
        }
    };

    for arg in args {
        match arg {
            Arg::U8(value) => put(&[*value]),
            Arg::I8(value) => put(&value.to_le_bytes()),
            Arg::U16(value) => put(&value.to_le_bytes()),
            Arg::I16(value) => put(&value.to_le_bytes()),
            Arg::U32(value) => put(&value.to_le_bytes()),
            Arg::I32(value) => put(&value.to_le_bytes()),
        }
    }

    payload
}

#[cfg(test)]
#[path = "tests/record.rs"]
mod tests;
