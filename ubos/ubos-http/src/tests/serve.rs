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

//! Tests for `serve_one`, on the mock socket.
//!
//! Each test runs in a process of its own, because `serve_one` reads the
//! mock clock and the tests of the idle bound move it.

use core::cell::RefCell;
use core::future::Future;
use core::net::IpAddr;
use core::pin::pin;
use core::task::{Context, Poll, Waker};
use std::string::String;
use std::vec::Vec;

use edge_http::Method;
use edge_http::io::Error as HttpError;
use edge_http::io::server::Connection;
use edge_nal::TcpSplit;
use embassy_time::{Duration, Instant, MockDriver};
use embedded_io_async::{Read, Write};
use rusty_fork::rusty_fork_test;

use super::{
    BAD_FRAMING_RESPONSE, Ended, HEADER_OVERFLOW_RESPONSE, INTERNAL_ERROR_BODY, MAX_HEADERS,
    Service, serve_one,
};
use crate::consts::Http;
use crate::mock::{MockSocket, PEER_IP};
use crate::request::RequestParts;
use crate::requests::RequestCounter;

/// One request as the handler received it.
type Seen = (IpAddr, Method, String);

/// A handler whose answer the path selects, and which records each
/// request it is given.
#[derive(Default)]
struct Probe {
    seen: RefCell<Vec<Seen>>,
}

impl Service for Probe {
    async fn handle<TcpSocket, const N: usize>(
        &self,
        peer_ip: IpAddr,
        parts: &RequestParts,
        connection: &mut Connection<'_, TcpSocket, N>,
    ) -> Result<(), HttpError<TcpSocket::Error>>
    where
        TcpSocket: Read + Write + TcpSplit,
    {
        let path = parts.path.as_str();
        self.seen
            .borrow_mut()
            .push((peer_ip, parts.method, path.into()));
        let close: &[(&str, &str)] = match path {
            "/fail" => return Err(HttpError::InvalidBody),
            "/nothing" => return Ok(()),
            "/close" => &[("Connection", "close")],
            _ => &[],
        };
        let body = served(path);
        let length = std::format!("{}", body.len());
        let mut headers = std::vec![("Content-Length", length.as_str())];
        headers.extend_from_slice(close);
        connection
            .initiate_response(200, Some("OK"), &headers)
            .await?;
        connection.write_all(body.as_bytes()).await
    }
}

/// The body [`Probe`] answers a request for `path` with.
fn served(path: &str) -> String {
    std::format!("served {path}")
}

/// The step the mock clock moves between two polls, which is shorter
/// than every wait of the tests.
const STEP: Duration = Duration::from_millis(1);

/// The time a test may take on the mock clock.
const TEST_LIMIT: Duration = Duration::from_secs(60);

/// Polls `future` to its end and moves the mock clock one step after
/// each poll that waits. Returns the output and the time it took.
fn run<F: Future>(future: F) -> (F::Output, Duration) {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let start = Instant::now();
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return (output, start.elapsed());
        }
        assert!(
            start.elapsed() < TEST_LIMIT,
            "BUG: the future of a test waits past the limit of the test"
        );
        MockDriver::get().advance(STEP);
    }
}

/// What `serve_one` reports for a response that keeps the connection.
const KEPT: Result<bool, Ended> = Ok(false);

/// What `serve_one` reports for a response that asked to close.
const CLOSE: Result<bool, Ended> = Ok(true);

/// One `serve_one` call as a test reads it back.
struct Exchange {
    result: Result<bool, Ended>,
    /// Everything `serve_one` wrote to the socket.
    response: String,
    /// The requests that reached the handler.
    seen: Vec<Seen>,
    /// The time `serve_one` took on the mock clock.
    waited: Duration,
}

/// The idle bound of the tests.
const IDLE: Duration = Duration::from_secs(3);

/// Serves the one request of `socket`.
fn serve(mut socket: MockSocket<'_>) -> Exchange {
    let probe = Probe::default();
    let mut parse_buffer = [0u8; Http::REQUEST_BUFFER_SIZE];
    let (result, waited) = run(serve_one(
        &mut parse_buffer,
        &mut socket,
        &probe,
        &RequestCounter::new(Http::PORT),
        PEER_IP,
        IDLE,
    ));
    Exchange {
        result,
        response: socket.response_text().into(),
        seen: probe.seen.into_inner(),
        waited,
    }
}

/// Serves `request` from a peer that closes its half after it.
fn serve_request(request: &str) -> Exchange {
    serve(MockSocket::new(request.as_bytes()))
}

/// A `GET` of `path` with `count` headers.
fn request_with_headers(path: &str, count: usize) -> String {
    let headers = "X-Header: value\r\n".repeat(count);
    std::format!("GET {path} HTTP/1.1\r\n{headers}\r\n")
}

rusty_fork_test! {
    #[test]
    fn a_request_reaches_the_handler_and_its_answer_keeps_the_connection() {
        let exchange = serve_request("GET /status HTTP/1.1\r\nHost: miner\r\n\r\n");

        assert_eq!(exchange.result, KEPT);
        assert_eq!(exchange.seen, [(PEER_IP, Method::Get, "/status".into())]);
        assert!(exchange.response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(exchange.response.ends_with("\r\n\r\nserved /status"));
    }

    #[test]
    fn an_answer_that_asks_to_close_ends_the_connection() {
        let exchange = serve_request("GET /close HTTP/1.1\r\n\r\n");

        assert_eq!(exchange.result, CLOSE);
        assert!(exchange.response.ends_with("\r\n\r\nserved /close"));
    }

    // The client of a failed handler is owed an answer, so it reads the
    // 500 and the connection closes after it.
    #[test]
    fn a_handler_error_is_answered_with_500_and_closes() {
        let exchange = serve_request("GET /fail HTTP/1.1\r\n\r\n");

        assert_eq!(exchange.result, CLOSE);
        assert!(exchange.response.starts_with("HTTP/1.1 500 "));
        assert!(exchange.response.contains(INTERNAL_ERROR_BODY));
    }

    #[test]
    fn a_handler_that_writes_nothing_is_answered_with_an_empty_200() {
        let exchange = serve_request("GET /nothing HTTP/1.1\r\n\r\n");

        assert_eq!(exchange.result, KEPT);
        assert!(exchange.response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(exchange.response.ends_with("\r\n\r\n"));
    }

    // A browser that logs in sends more than sixteen headers, so the
    // limit has to admit a request that fills it.
    #[test]
    fn a_request_that_fills_the_header_limit_is_served() {
        let exchange = serve_request(&request_with_headers("/full", MAX_HEADERS));

        assert_eq!(exchange.result, KEPT);
        assert!(exchange.response.ends_with("served /full"));
    }

    // The worker writes the 431 itself, so `serve_one` leaves the socket
    // with nothing on it and the handler out.
    #[test]
    fn a_request_past_the_header_limit_is_refused_before_the_handler() {
        let exchange = serve_request(&request_with_headers("/over", MAX_HEADERS + 1));

        assert_eq!(exchange.result, Err(Ended::Refuse(HEADER_OVERFLOW_RESPONSE)));
        assert_eq!(exchange.response, "");
        assert_eq!(exchange.seen, []);
    }

    #[test]
    fn a_content_length_that_is_not_a_number_is_refused_with_a_400() {
        let exchange =
            serve_request("GET /login HTTP/1.1\r\nHost: board\r\nContent-Length: abc\r\n\r\n");

        assert_eq!(exchange.result, Err(Ended::Refuse(BAD_FRAMING_RESPONSE)));
        assert_eq!(exchange.response, "");
        assert_eq!(exchange.seen, []);
    }

    #[test]
    fn a_request_that_does_not_parse_is_refused_with_a_400() {
        let exchange = serve_request("\u{1}\u{2} not http\r\n\r\n");

        assert_eq!(exchange.result, Err(Ended::Refuse(BAD_FRAMING_RESPONSE)));
        assert_eq!(exchange.response, "");
        assert_eq!(exchange.seen, []);
    }

    #[test]
    fn a_peer_that_closes_inside_the_headers_is_reset() {
        let exchange = serve_request("GET /status HTTP/1.1\r\nHost: mi");

        assert_eq!(exchange.result, Err(Ended::Reset));
        assert_eq!(exchange.seen, []);
    }

    #[test]
    fn an_answer_that_cannot_be_written_resets_the_connection() {
        let exchange = serve(MockSocket::refusing_writes(b"GET /nothing HTTP/1.1\r\n\r\n"));

        assert_eq!(exchange.result, Err(Ended::Reset));
    }

    // A handler error on a socket that takes no bytes has no way to
    // send the 500, so the connection is reset.
    #[test]
    fn a_500_that_cannot_be_written_resets_the_connection() {
        let exchange = serve(MockSocket::refusing_writes(b"GET /fail HTTP/1.1\r\n\r\n"));

        assert_eq!(exchange.result, Err(Ended::Reset));
    }

    // A connection that opens and sends nothing holds its worker until
    // the idle bound and no longer.
    #[test]
    fn a_peer_that_sends_nothing_is_reset_at_the_idle_bound() {
        let exchange = serve(MockSocket::stalled(b""));

        assert_eq!(exchange.result, Err(Ended::Reset));
        assert_eq!(exchange.waited, IDLE);
        assert_eq!(exchange.response, "");
    }

    // The idle bound covers the whole wait for the headers, so a peer
    // cannot hold the worker by sending a part of them.
    #[test]
    fn a_peer_that_stalls_inside_the_headers_is_reset_at_the_idle_bound() {
        let exchange = serve(MockSocket::stalled(b"GET /status HTTP/1.1\r\nHost: mi"));

        assert_eq!(exchange.result, Err(Ended::Reset));
        assert_eq!(exchange.waited, IDLE);
        assert_eq!(exchange.seen, []);
    }
}
