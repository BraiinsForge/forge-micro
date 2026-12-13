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

//! Newline-delimited framing buffer for stream reads.

use crate::error::ParseError;

#[cfg(test)]
#[path = "tests/line_buffer.rs"]
mod tests;

/// A buffer of `N` bytes that splits a byte stream into lines at `\n`.
/// `N` is the longest line it accepts, newline included.
pub struct LineBuffer<const N: usize> {
    buf: [u8; N],
    used: usize,
}

impl<const N: usize> LineBuffer<N> {
    /// Makes a buffer that holds no bytes.
    #[must_use]
    pub const fn new() -> Self {
        LineBuffer {
            buf: [0u8; N],
            used: 0,
        }
    }

    /// Returns the unused part of the buffer for the transport to fill.
    pub fn writable(&mut self) -> &mut [u8] {
        &mut self.buf[self.used..]
    }

    /// Marks `n` bytes as written after a fill of [`writable`](Self::writable).
    /// `n` is at most the length of that slice.
    pub fn advance(&mut self, n: usize) {
        debug_assert!(self.used + n <= N);
        self.used += n;
    }

    /// Returns the next complete line without its `\n`, or `None` while no
    /// newline has arrived. The line stays in the buffer until
    /// [`consume`](Self::consume).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::LineTooLong`] when the buffer is full and
    /// holds no newline.
    pub fn next_line(&mut self) -> Result<Option<&[u8]>, ParseError<'static>> {
        if let Some(position) = self.buf[..self.used].iter().position(|&byte| byte == b'\n') {
            return Ok(Some(&self.buf[..position]));
        }
        if self.used == N {
            return Err(ParseError::LineTooLong);
        }
        Ok(None)
    }

    /// Removes the line that [`next_line`](Self::next_line) returned last
    /// and moves the rest to the front. Call it after that line is handled.
    pub fn consume(&mut self) {
        if let Some(position) = self.buf[..self.used].iter().position(|&byte| byte == b'\n') {
            let remaining = self.used - (position + 1);
            self.buf.copy_within(position + 1..self.used, 0);
            self.used = remaining;
        }
    }
}

impl<const N: usize> Default for LineBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}
