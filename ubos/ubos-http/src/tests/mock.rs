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

//! Tests for the mock socket the handler crates drive their routes on.
//!
//! Every handler test of those crates reads its verdict from this
//! socket, so a fault here shows as a wrong status or body in all of
//! them.

use core::future::Future;
use core::pin::pin;
use core::task::{Context, Waker};

use edge_http::io::Error as HttpError;
use edge_http::io::server::Connection;
use edge_nal::{Readable, TcpSplit};
use embassy_futures::block_on;
use embedded_io_async::{Read, Write};

use super::{MockSocket, PEER_IP};
use crate::request::RequestParts;
use crate::response::write_status_only;
use crate::serve::Service;
use crate::status::Status;

#[test]
fn the_request_is_read_in_the_pieces_the_buffer_takes_and_then_ends() {
    let mut socket = MockSocket::new(b"GET /");
    let mut buffer = [0u8; 3];

    block_on(async {
        assert_eq!(
            socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            3
        );
        assert_eq!(&buffer, b"GET");
        assert_eq!(
            socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            2
        );
        assert_eq!(&buffer[..2], b" /");
        assert_eq!(
            socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            0
        );
    });
}

#[test]
fn the_halves_read_and_write_the_same_streams() {
    let mut socket = MockSocket::new(b"ab");
    let mut buffer = [0u8; 2];

    block_on(async {
        let (mut read, mut write) = socket.split();
        read.readable()
            .await
            .expect("the mock socket takes the call");
        assert_eq!(
            read.read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            2
        );
        write
            .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
            .await
            .expect("the mock socket takes the call");
        write.flush().await.expect("the mock socket takes the call");
    });

    assert_eq!(&buffer, b"ab");
    assert_eq!(socket.response_status(), 204);
}

#[test]
fn each_write_is_added_to_the_response() {
    let mut socket = MockSocket::new(b"");

    block_on(async {
        assert_eq!(
            socket
                .write(b"HTTP/1.1 404 Not Found\r\n\r\n")
                .await
                .expect("the mock socket takes the call"),
            26
        );
        assert_eq!(
            socket
                .write(b"{}")
                .await
                .expect("the mock socket takes the call"),
            2
        );
        socket
            .flush()
            .await
            .expect("the mock socket takes the call");
    });

    assert_eq!(socket.response(), b"HTTP/1.1 404 Not Found\r\n\r\n{}");
    assert_eq!(socket.response_text(), "HTTP/1.1 404 Not Found\r\n\r\n{}");
    assert_eq!(socket.response_status(), 404);
}

#[test]
#[should_panic(expected = "the response is not UTF-8")]
fn the_text_of_a_response_that_is_no_text_is_a_fault_of_the_test() {
    let mut socket = MockSocket::new(b"");
    block_on(socket.write_all(b"\xff")).expect("the mock socket takes the call");

    let _ = socket.response_text();
}

#[test]
#[should_panic(expected = "the status code of the response is not a decimal number")]
fn a_response_with_no_status_line_is_a_fault_of_the_test() {
    let mut socket = MockSocket::new(b"");
    block_on(socket.write_all(b"not a status line")).expect("the mock socket takes the call");

    let _ = socket.response_status();
}

#[test]
fn a_stalled_peer_sends_its_request_and_then_keeps_each_read_waiting() {
    let mut socket = MockSocket::stalled(b"GET");
    let mut buffer = [0u8; 3];
    let mut context = Context::from_waker(Waker::noop());

    assert_eq!(
        block_on(socket.read(&mut buffer)).expect("the mock socket takes the call"),
        3
    );
    assert!(
        pin!(socket.read(&mut buffer))
            .poll(&mut context)
            .is_pending()
    );
    let (mut read, _) = socket.split();
    assert!(pin!(read.read(&mut buffer)).poll(&mut context).is_pending());
    assert!(pin!(read.readable()).poll(&mut context).is_pending());
}

#[test]
fn a_socket_that_refuses_writes_fails_each_write_and_keeps_no_response() {
    let mut socket = MockSocket::refusing_writes(b"GET");
    let mut buffer = [0u8; 3];

    block_on(async {
        assert_eq!(
            socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            3
        );
        assert!(socket.write(b"HTTP/1.1 200 OK\r\n\r\n").await.is_err());
        let (_, mut write) = socket.split();
        assert!(write.write(b"HTTP/1.1 200 OK\r\n\r\n").await.is_err());
    });

    assert_eq!(socket.response(), b"");
}

#[test]
fn a_peer_in_pieces_gives_each_read_one_piece_at_most() {
    let mut socket = MockSocket::new(b"abcde").in_pieces(2);
    let mut buffer = [0u8; 8];

    block_on(async {
        let mut counts = std::vec::Vec::new();
        loop {
            let count = socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call");
            if count == 0 {
                break;
            }
            counts.push(count);
        }
        assert_eq!(counts, [2, 2, 1]);
    });
}

#[test]
fn a_peer_with_failing_reads_sends_its_request_and_then_fails_each_read() {
    let mut socket = MockSocket::failing_reads(b"GET");
    let mut buffer = [0u8; 3];

    block_on(async {
        assert_eq!(
            socket
                .read(&mut buffer)
                .await
                .expect("the mock socket takes the call"),
            3
        );
        assert!(socket.read(&mut buffer).await.is_err());
        let (mut read, _) = socket.split();
        assert!(read.read(&mut buffer).await.is_err());
    });
}

/// A handler that answers each request with its path as the body.
struct Echo;

impl Service for Echo {
    async fn handle<TcpSocket, const N: usize>(
        &self,
        _peer_ip: core::net::IpAddr,
        parts: &RequestParts,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        write_status_only(
            connection,
            Status::OK,
            "text/plain",
            &[],
            parts.path.as_bytes(),
        )
        .await
    }
}

#[test]
fn an_exchange_hands_the_request_to_the_service_and_the_reply_splits_its_answer() {
    let request = b"GET /status HTTP/1.1\r\n\r\n";

    let socket = block_on(MockSocket::new(request).exchange(&Echo, PEER_IP));
    let reply = socket.reply();

    assert_eq!(reply.status, 200);
    assert!(reply.head.starts_with("HTTP/1.1 200 "));
    assert_eq!(reply.header("content-type"), Some("text/plain"));
    assert_eq!(reply.header("X-Absent"), None);
    assert_eq!(reply.body, b"/status");
}

#[test]
#[should_panic(expected = "BUG: the response has no blank line")]
fn a_reply_with_no_blank_line_is_a_fault_of_the_test() {
    let mut socket = MockSocket::new(b"");
    block_on(socket.write(b"HTTP/1.1 200 OK\r\n")).expect("the mock socket takes the call");

    let _ = socket.reply();
}
