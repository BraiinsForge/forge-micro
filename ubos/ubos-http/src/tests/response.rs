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

//! Tests for `format_content_length` — pure ASCII-decimal formatter —
//! and for `message_body`, the escaped body of a message response.
//!
//! Every HTTP response on every board feeds the result of the formatter
//! into the `Content-Length` header, so silent truncation or off-by-one
//! errors produce malformed responses on every endpoint.

extern crate std;

use std::vec::Vec;

use crate::mock::MockSocket;
use crate::response::{format_content_length, message_body, read_body};

#[test]
fn formats_zero() {
    assert_eq!(format_content_length(0).as_str(), "0");
}

#[test]
fn formats_single_digit() {
    assert_eq!(format_content_length(1).as_str(), "1");
    assert_eq!(format_content_length(9).as_str(), "9");
}

#[test]
fn formats_two_digits() {
    assert_eq!(format_content_length(10).as_str(), "10");
}

#[test]
fn formats_three_digits() {
    assert_eq!(format_content_length(100).as_str(), "100");
}

#[test]
fn formats_five_digits() {
    assert_eq!(format_content_length(12345).as_str(), "12345");
}

#[test]
fn formats_usize_max() {
    let expected = std::format!("{}", usize::MAX);
    assert_eq!(format_content_length(usize::MAX).as_str(), expected);
}

/// The body that `write_message` writes for `message`, joined from its
/// pieces.
fn body(message: &str) -> std::vec::Vec<u8> {
    message_body(message).flatten().copied().collect()
}

#[test]
fn message_body_wraps_the_text() {
    assert_eq!(body("busy, retry"), br#"{"message":"busy, retry"}"#);
}

#[test]
fn message_body_escapes_quotes_and_backslashes() {
    assert_eq!(body(r#"a "b" c\d"#), br#"{"message":"a \"b\" c\\d"}"#);
}

#[test]
fn message_body_writes_control_bytes_as_spaces() {
    assert_eq!(body("a\nb\u{1f}"), br#"{"message":"a b "}"#);
}

#[test]
fn message_body_escapes_a_special_byte_at_either_end() {
    assert_eq!(body(r#""x\"#), br#"{"message":"\"x\\"}"#);
}

// ---------------------------------------------------------------------------
// read_body
// ---------------------------------------------------------------------------

/// The size of the body buffer every test reads into.
const BUFFER_LEN: usize = 8;

/// Reads the body of the request of `socket` into a buffer of
/// `BUFFER_LEN` bytes, as the caller passes `content_length`.
fn read(socket: MockSocket<'_>, content_length: Option<u64>) -> Option<Vec<u8>> {
    embassy_futures::block_on(async {
        let mut header_buf = [0u8; 256];
        let mut connection =
            edge_http::io::server::Connection::<_, 8>::new(&mut header_buf, socket)
                .await
                .expect("BUG: Connection::new failed on the test request");
        let mut buffer = [0u8; BUFFER_LEN];
        read_body(&mut connection, &mut buffer, content_length)
            .await
            .map(<[u8]>::to_vec)
    })
}

#[test]
fn read_body_reads_the_declared_length_across_several_reads() {
    let request = b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello";
    let socket = MockSocket::new(request).in_pieces(2);
    assert_eq!(read(socket, Some(5)).as_deref(), Some(&b"hello"[..]));
}

#[test]
fn read_body_refuses_a_declared_length_past_the_buffer() {
    let request = b"POST / HTTP/1.1\r\nContent-Length: 9\r\n\r\n123456789";
    assert_eq!(read(MockSocket::new(request), Some(9)), None);
}

#[test]
fn read_body_reads_a_body_of_unknown_length_that_fits() {
    let request = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n";
    let socket = MockSocket::new(request).in_pieces(3);
    assert_eq!(read(socket, None).as_deref(), Some(&b"abcd"[..]));
}

// A body of unknown length that fills the buffer is probed for one more
// byte, so a body one byte too long is refused rather than cut short.
#[test]
fn read_body_refuses_a_body_of_unknown_length_past_the_buffer() {
    let exact = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n12345678\r\n0\r\n\r\n";
    let over = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n9\r\n123456789\r\n0\r\n\r\n";
    assert_eq!(
        read(MockSocket::new(exact), None).as_deref(),
        Some(&b"12345678"[..])
    );
    assert_eq!(read(MockSocket::new(over), None), None);
}

#[test]
fn read_body_refuses_a_body_whose_read_fails() {
    let request = b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhel";
    assert_eq!(read(MockSocket::failing_reads(request), Some(5)), None);
}
