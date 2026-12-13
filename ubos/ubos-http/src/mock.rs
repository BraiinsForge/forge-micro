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

//! A socket that replays one request out of a byte slice and collects the
//! response, so a real edge-http `Connection` can be built over it.
//!
//! [`MockSocket::stalled`], [`MockSocket::failing_reads`] and
//! [`MockSocket::refusing_writes`] give the faults of a peer that a test
//! of the transport needs, and [`MockSocket::in_pieces`] gives its short
//! reads.
//!
//! The handler crates drive their routes over it in their tests, with
//! [`MockSocket::exchange`] for the request and [`Reply`] for the
//! answer. It is behind the `mock` feature, so only a dev-dependency
//! turns it on and no firmware build links it.

use core::net::{IpAddr, Ipv4Addr};
use core::ops::Range;

use edge_http::io::server::Connection;
use edge_nal::{Readable, TcpSplit};
use embedded_io_async::{ErrorKind, ErrorType, Read, Write};

use crate::request::extract_request_parts;
use crate::serve::Service;

/// Where the status code sits in a response, which starts with
/// `HTTP/1.1 NNN`.
const STATUS_CODE: Range<usize> = 9..12;

/// The blank line that ends the headers of a response.
const HEAD_END: &[u8] = b"\r\n\r\n";

/// The size of the buffer [`MockSocket::exchange`] parses the headers
/// of its request into.
const HEADER_BUFFER_SIZE: usize = 1024;

/// The headers [`MockSocket::exchange`] parses per request.
const MAX_HEADERS: usize = 16;

/// Peer address handed to the service under test.
pub const PEER_IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// The error type the socket traits require of the mock.
#[derive(Debug)]
pub struct MockError;

impl core::fmt::Display for MockError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("mock socket error")
    }
}

impl core::error::Error for MockError {}

impl embedded_io_async::Error for MockError {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

/// One request replayed out of a slice, with the response collected.
pub struct MockSocket<'req> {
    /// The part of the request not yet read.
    incoming: &'req [u8],
    /// Everything the handler has written back.
    outgoing: std::vec::Vec<u8>,
    after_request: AfterRequest,
    /// The most bytes one read returns.
    piece: usize,
    writes: Writes,
}

/// What a read finds once the request is read to its end.
#[derive(Clone, Copy)]
enum AfterRequest {
    /// The peer closed its half, so the read returns no bytes.
    Closed,
    /// The peer sends nothing more, so the read never returns.
    Stalled,
    /// The connection broke, so the read is an error.
    Failed,
}

/// Whether the socket takes the bytes of the response.
#[derive(Clone, Copy)]
enum Writes {
    Taken,
    Refused,
}

impl<'req> MockSocket<'req> {
    /// A peer that sends `request` and closes its half.
    #[must_use]
    pub fn new(request: &'req [u8]) -> Self {
        Self {
            incoming: request,
            outgoing: std::vec::Vec::new(),
            after_request: AfterRequest::Closed,
            piece: usize::MAX,
            writes: Writes::Taken,
        }
    }

    /// A peer that sends `request` and then stays silent with its half
    /// open, so a read past the request waits until the caller's bound.
    #[must_use]
    pub fn stalled(request: &'req [u8]) -> Self {
        Self {
            after_request: AfterRequest::Stalled,
            ..Self::new(request)
        }
    }

    /// A peer that sends `request` over a connection that then breaks,
    /// so a read past the request is an error.
    #[must_use]
    pub fn failing_reads(request: &'req [u8]) -> Self {
        Self {
            after_request: AfterRequest::Failed,
            ..Self::new(request)
        }
    }

    /// The same peer, whose request arrives at most `piece` bytes to a
    /// read, as the segments of a slow link do.
    #[must_use]
    pub fn in_pieces(self, piece: usize) -> Self {
        Self { piece, ..self }
    }

    /// A peer that sends `request` and is gone before the response, so
    /// every write fails.
    #[must_use]
    pub fn refusing_writes(request: &'req [u8]) -> Self {
        Self {
            writes: Writes::Refused,
            ..Self::new(request)
        }
    }

    /// Hands the request to `service` as one from `peer`, and returns the
    /// socket with the response on it.
    ///
    /// # Panics
    ///
    /// Panics when the request does not parse or the handler fails,
    /// each of which is a fault of the test.
    #[must_use]
    pub async fn exchange<S: Service>(mut self, service: &S, peer: IpAddr) -> Self {
        let mut header_buffer = [0u8; HEADER_BUFFER_SIZE];
        let mut connection = Connection::<_, MAX_HEADERS>::new(&mut header_buffer, &mut self)
            .await
            .expect("BUG: Connection::new failed on a mock request");
        let parts = extract_request_parts(&mut connection)
            .expect("BUG: the request parts of a mock request");
        // The future of a handler holds the buffers of its routes, so it
        // lives on the heap and not on the stack of the test thread.
        std::boxed::Box::pin(service.handle(peer, &parts, &mut connection))
            .await
            .expect("BUG: the handler returned Err on a mock socket");
        self
    }

    /// The response split into its status, its headers and its body.
    ///
    /// # Panics
    ///
    /// Panics when the response has no blank line after its headers or
    /// its head is not UTF-8, each of which is a fault of the test.
    #[must_use]
    pub fn reply(&self) -> Reply {
        let split = self
            .outgoing
            .windows(HEAD_END.len())
            .position(|window| window == HEAD_END)
            .expect("BUG: the response has no blank line");
        let head = core::str::from_utf8(&self.outgoing[..split])
            .expect("BUG: the head of the response is not UTF-8");
        Reply {
            status: self.response_status(),
            head: head.into(),
            body: self.outgoing[split + HEAD_END.len()..].to_vec(),
        }
    }

    /// The bytes the handler wrote: the status line, the headers and the
    /// body. A compressed body is no text, so a test reads it here.
    #[must_use]
    pub fn response(&self) -> &[u8] {
        &self.outgoing
    }

    /// The whole response as text, for a test that reads a JSON body.
    ///
    /// # Panics
    ///
    /// Panics when the response is not UTF-8, which is a fault of the test.
    #[must_use]
    pub fn response_text(&self) -> &str {
        core::str::from_utf8(&self.outgoing).expect("BUG: the response is not UTF-8")
    }

    /// The status code of the response the handler wrote.
    ///
    /// # Panics
    ///
    /// Panics when the response has no well-formed status line, which is
    /// a fault of the test.
    #[must_use]
    pub fn response_status(&self) -> u16 {
        core::str::from_utf8(&self.outgoing[STATUS_CODE])
            .expect("BUG: the status code of the response is not UTF-8")
            .parse()
            .expect("BUG: the status code of the response is not a decimal number")
    }
}

/// One response, split at the blank line after its headers.
#[derive(Debug)]
pub struct Reply {
    /// The three-digit code of the status line, as a number.
    pub status: u16,
    /// The status line and the headers.
    pub head: std::string::String,
    /// The bytes after the blank line as the handler wrote them, so a
    /// compressed body is still compressed.
    pub body: std::vec::Vec<u8>,
}

impl Reply {
    /// The value of the header `name`, or `None` when the response does
    /// not carry it.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// The read half `TcpSplit` hands out.
pub struct MockRead<'sock, 'req> {
    incoming: &'sock mut &'req [u8],
    after_request: AfterRequest,
    piece: usize,
}

/// The write half `TcpSplit` hands out.
pub struct MockWrite<'sock> {
    outgoing: &'sock mut std::vec::Vec<u8>,
    writes: Writes,
}

impl ErrorType for MockSocket<'_> {
    type Error = MockError;
}

impl ErrorType for MockRead<'_, '_> {
    type Error = MockError;
}

impl ErrorType for MockWrite<'_> {
    type Error = MockError;
}

/// Copy the front of `source` into `buffer` and report how much moved.
///
/// A read moves `piece` bytes at most. At the end of the request the
/// read does what `after_request` says.
async fn drain(
    source: &mut &[u8],
    buffer: &mut [u8],
    after_request: AfterRequest,
    piece: usize,
) -> Result<usize, MockError> {
    if source.is_empty() {
        match after_request {
            AfterRequest::Closed => {}
            AfterRequest::Stalled => return core::future::pending().await,
            AfterRequest::Failed => return Err(MockError),
        }
    }
    let count = buffer.len().min(source.len()).min(piece);
    buffer[..count].copy_from_slice(&source[..count]);
    *source = &source[count..];
    Ok(count)
}

/// Add `buffer` to the response `outgoing`, unless `writes` refuses it.
fn collect(
    outgoing: &mut std::vec::Vec<u8>,
    buffer: &[u8],
    writes: Writes,
) -> Result<usize, MockError> {
    match writes {
        Writes::Taken => {
            outgoing.extend_from_slice(buffer);
            Ok(buffer.len())
        }
        Writes::Refused => Err(MockError),
    }
}

impl Read for MockSocket<'_> {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Self::Error> {
        drain(&mut self.incoming, buffer, self.after_request, self.piece).await
    }
}

impl Read for MockRead<'_, '_> {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Self::Error> {
        drain(self.incoming, buffer, self.after_request, self.piece).await
    }
}

impl Readable for MockRead<'_, '_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        if self.incoming.is_empty() && matches!(self.after_request, AfterRequest::Stalled) {
            return core::future::pending().await;
        }
        Ok(())
    }
}

impl Write for MockSocket<'_> {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize, Self::Error> {
        collect(&mut self.outgoing, buffer, self.writes)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Write for MockWrite<'_> {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize, Self::Error> {
        collect(self.outgoing, buffer, self.writes)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl<'req> TcpSplit for MockSocket<'req> {
    type Read<'sock>
        = MockRead<'sock, 'req>
    where
        Self: 'sock;
    type Write<'sock>
        = MockWrite<'sock>
    where
        Self: 'sock;

    fn split(&mut self) -> (Self::Read<'_>, Self::Write<'_>) {
        let Self {
            incoming,
            outgoing,
            after_request,
            piece,
            writes,
        } = self;
        (
            MockRead {
                incoming,
                after_request: *after_request,
                piece: *piece,
            },
            MockWrite {
                outgoing,
                writes: *writes,
            },
        )
    }
}

#[cfg(test)]
#[path = "tests/mock.rs"]
mod tests;
