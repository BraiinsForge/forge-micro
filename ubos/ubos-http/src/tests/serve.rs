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

//! Tests for the worker that accepts connections and serves requests.
//!
//! `serve_one` runs on the mock socket, which shows each way one request
//! ends. `serve_worker` runs on a network stack whose frames loop back to
//! it, so a client socket of the same stack sees what a browser sees:
//! the answer, the close, or the reset.
//!
//! Each test runs in a process of its own, because the worker reads the
//! mock clock and the tests of its two bounds move it.

use core::cell::RefCell;
use core::future::Future;
use core::net::IpAddr;
use core::pin::{Pin, pin};
use core::task::{Context, Poll, Waker};
use std::boxed::Box;
use std::collections::VecDeque;
use std::string::String;
use std::vec::Vec;

use edge_http::Method;
use edge_http::io::Error as HttpError;
use edge_http::io::server::Connection;
use edge_nal::TcpSplit;
use embassy_net::driver::{Capabilities, Driver, HardwareAddress, LinkState, RxToken, TxToken};
use embassy_net::tcp::TcpSocket;
use embassy_net::{Ipv4Address, Ipv4Cidr, Stack, StackResources, StaticConfigV4};
use embassy_time::{Duration, Instant, MockDriver, Timer};
use embedded_io_async::{Read, Write};
use rusty_fork::rusty_fork_test;

use super::{
    BAD_FRAMING_RESPONSE, Ended, HEADER_OVERFLOW_RESPONSE, INTERNAL_ERROR_BODY, MAX_HEADERS,
    Service, bind_tcp, serve_one, serve_worker,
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
        match path {
            "/fail" => return Err(HttpError::InvalidBody),
            "/nothing" => return Ok(()),
            "/upload" => {
                let mut remaining = parts.content_length.unwrap_or(0);
                let mut chunk = [0u8; 16];
                while remaining > 0 {
                    let count = connection.read(&mut chunk).await?;
                    if count == 0 {
                        return Err(HttpError::IncompleteBody);
                    }
                    remaining -= count as u64;
                }
            }
            _ => {}
        }
        let body = served(path);
        let length = std::format!("{}", body.len());
        let mut headers = std::vec![("Content-Length", length.as_str())];
        if path == "/close" {
            headers.push(("Connection", "close"));
        }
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

/// A task that runs beside the future of a test.
type Task = Pin<Box<dyn Future<Output = ()>>>;

/// Polls `tasks` and `future` in turn until `future` ends, and moves the
/// mock clock one step after each turn that waits. Returns the output
/// and the time it took.
fn run<F: Future>(tasks: &mut [Task], future: F) -> (F::Output, Duration) {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let start = Instant::now();
    loop {
        for task in tasks.iter_mut() {
            let _ = task.as_mut().poll(&mut context);
        }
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

// ---------------------------------------------------------------------------
// serve_one
// ---------------------------------------------------------------------------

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
    let (result, waited) = run(
        &mut [],
        serve_one(
            &mut parse_buffer,
            &mut socket,
            &probe,
            &RequestCounter::new(Http::PORT),
            PEER_IP,
            IDLE,
        ),
    );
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

// ---------------------------------------------------------------------------
// The accept loop
// ---------------------------------------------------------------------------

/// A network driver that hands every frame it sends back to its own
/// stack, so a client socket and the worker talk over one stack.
#[derive(Default)]
struct Loopback {
    frames: VecDeque<Vec<u8>>,
}

/// A frame the stack receives from [`Loopback`].
struct Received(Vec<u8>);

/// The right to queue one frame on [`Loopback`].
struct Sending<'a>(&'a mut VecDeque<Vec<u8>>);

impl RxToken for Received {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(mut self, f: F) -> R {
        f(&mut self.0)
    }
}

impl TxToken for Sending<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut frame = std::vec![0u8; len];
        let result = f(&mut frame);
        self.0.push_back(frame);
        result
    }
}

/// The largest Ethernet frame [`Loopback`] carries.
const FRAME_LEN: usize = 1514;

impl Driver for Loopback {
    type RxToken<'a> = Received;
    type TxToken<'a> = Sending<'a>;

    fn receive(&mut self, _cx: &mut Context) -> Option<(Received, Sending<'_>)> {
        let frame = self.frames.pop_front()?;
        Some((Received(frame), Sending(&mut self.frames)))
    }

    fn transmit(&mut self, _cx: &mut Context) -> Option<Sending<'_>> {
        Some(Sending(&mut self.frames))
    }

    fn link_state(&mut self, _cx: &mut Context) -> LinkState {
        LinkState::Up
    }

    fn capabilities(&self) -> Capabilities {
        let mut capabilities = Capabilities::default();
        capabilities.max_transmission_unit = FRAME_LEN;
        capabilities
    }

    fn hardware_address(&self) -> HardwareAddress {
        HardwareAddress::Ethernet([0x02, 0, 0, 0, 0, 0x01])
    }
}

/// The address of the stack, which is the worker's and the client's.
const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 0, 2);

/// The port the worker listens on.
const PORT: u16 = 80;

/// The progress timeout of the worker under test.
const SOCKET_TIMEOUT: Duration = Duration::from_secs(8);

/// The size of each socket buffer of the worker and the client.
const SOCKET_BUFFER_LEN: usize = 1024;

/// The slack a wait may end after its bound, for the steps of the clock
/// and the segments that carry the end to the client.
const SLACK: Duration = Duration::from_millis(100);

/// The wait between two tries to connect.
const CONNECT_RETRY: Duration = Duration::from_millis(10);

/// Leaks `value`, which gives a test the `'static` borrow a board takes
/// from a static cell.
fn leak<T>(value: T) -> &'static mut T {
    Box::leak(Box::new(value))
}

/// One worker on a looped-back stack, with the handler it serves from.
struct Bench {
    stack: Stack<'static>,
    probe: &'static Probe,
    /// The network task and the worker.
    tasks: [Task; 2],
}

impl Bench {
    /// The worker owns the one set of socket buffers, so a second client
    /// connects only after the worker let the first connection go.
    fn new() -> Self {
        let config = embassy_net::Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(ADDRESS, 24),
            gateway: None,
            dns_servers: heapless::Vec::new(),
        });
        let resources = leak(StackResources::<4>::new());
        let (stack, mut runner) = embassy_net::new(Loopback::default(), config, resources, 0);
        let buffers = leak(crate::TcpBuffers::<1, SOCKET_BUFFER_LEN, SOCKET_BUFFER_LEN>::new());
        let tcp: &'static crate::Tcp<'static> = leak(crate::Tcp::new(stack, buffers));
        let probe: &'static Probe = leak(Probe::default());
        let counter: &'static RequestCounter = leak(RequestCounter::new(PORT));
        let parse_buffer = leak([0u8; Http::REQUEST_BUFFER_SIZE]);
        Self {
            stack,
            probe,
            tasks: [
                Box::pin(async move {
                    runner.run().await;
                }),
                Box::pin(async move {
                    let acceptor = bind_tcp(tcp, PORT).await;
                    serve_worker(acceptor, parse_buffer, probe, counter, SOCKET_TIMEOUT, IDLE)
                        .await;
                }),
            ],
        }
    }

    /// Runs the script of a client to its end beside the worker.
    fn run<F: Future>(&mut self, client: F) -> F::Output {
        run(&mut self.tasks, client).0
    }
}

/// Connects a client to the worker, and tries again while the worker
/// still holds an earlier connection and so refuses this one.
async fn connect(stack: Stack<'static>) -> TcpSocket<'static> {
    let mut socket = TcpSocket::new(
        stack,
        leak([0u8; SOCKET_BUFFER_LEN]),
        leak([0u8; SOCKET_BUFFER_LEN]),
    );
    while socket.connect((ADDRESS, PORT)).await.is_err() {
        Timer::after(CONNECT_RETRY).await;
    }
    socket
}

/// Sends `request` on `socket`.
async fn send(socket: &mut TcpSocket<'static>, request: &str) {
    socket
        .write_all(request.as_bytes())
        .await
        .expect("the client wrote its request");
}

/// How the bytes a client read came to an end.
#[derive(Debug, PartialEq)]
enum End {
    /// The text the client waited for arrived.
    Found,
    /// The worker closed its half.
    Closed,
    /// The worker reset the connection.
    Reset,
}

/// Reads from `socket` until the bytes end with `tail`, the worker closes
/// or the worker resets, and returns what arrived before that.
async fn read_until(socket: &mut TcpSocket<'static>, tail: &str) -> (String, End) {
    let mut received = Vec::new();
    let mut chunk = [0u8; 256];
    let end = loop {
        if !tail.is_empty() && received.ends_with(tail.as_bytes()) {
            break End::Found;
        }
        match socket.read(&mut chunk).await {
            Ok(0) => break End::Closed,
            Ok(count) => received.extend_from_slice(&chunk[..count]),
            Err(_) => break End::Reset,
        }
    };
    let text = String::from_utf8(received).expect("BUG: the response is not UTF-8");
    (text, end)
}

/// Reads from `socket` until the worker closes or resets.
async fn read_to_end(socket: &mut TcpSocket<'static>) -> (String, End) {
    read_until(socket, "").await
}

/// Sends a `GET` of `path` and reads the answer of [`Probe`] to it.
async fn get(socket: &mut TcpSocket<'static>, path: &str) -> (String, End) {
    send(socket, &std::format!("GET {path} HTTP/1.1\r\n\r\n")).await;
    read_until(socket, &served(path)).await
}

/// Connects a new client and asserts that the worker serves it, which
/// shows the worker let the earlier connection go.
async fn assert_serves_a_new_client(stack: Stack<'static>) {
    let mut socket = connect(stack).await;
    let (response, end) = get(&mut socket, "/next").await;
    assert_eq!(end, End::Found);
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
}

rusty_fork_test! {
    // A browser reuses one connection for the page and its polls, so
    // the worker serves each request that follows on it.
    #[test]
    fn a_kept_connection_serves_each_request_of_its_peer() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            let (first, first_end) = get(&mut socket, "/one").await;
            let (second, second_end) = get(&mut socket, "/two").await;

            assert_eq!((first_end, second_end), (End::Found, End::Found));
            assert!(first.starts_with("HTTP/1.1 200 OK\r\n"));
            assert!(second.starts_with("HTTP/1.1 200 OK\r\n"));
        });

        let peer = IpAddr::V4(ADDRESS);
        assert_eq!(
            *bench.probe.seen.borrow(),
            [
                (peer, Method::Get, "/one".into()),
                (peer, Method::Get, "/two".into()),
            ]
        );
    }

    // The client of a closing answer reads the whole answer and then
    // the end of the stream, with no reset in between.
    #[test]
    fn a_closing_answer_is_followed_by_a_graceful_close() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            send(&mut socket, "GET /close HTTP/1.1\r\n\r\n").await;
            let (response, end) = read_to_end(&mut socket).await;

            assert_eq!(end, End::Closed);
            assert!(response.ends_with("served /close"));

            socket.close();
            assert_serves_a_new_client(stack).await;
        });
    }

    // A peer that reads the closing answer and never closes its own
    // half holds the worker until the socket timeout and no longer.
    #[test]
    fn a_peer_that_never_closes_frees_the_worker_at_the_socket_timeout() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            send(&mut socket, "GET /close HTTP/1.1\r\n\r\n").await;
            let (_, end) = read_to_end(&mut socket).await;
            assert_eq!(end, End::Closed);
            let closed = Instant::now();

            assert_serves_a_new_client(stack).await;

            let held = closed.elapsed();
            assert!(held >= SOCKET_TIMEOUT - SLACK, "held for {held:?}");
            assert!(held <= SOCKET_TIMEOUT + SLACK, "held for {held:?}");
            drop(socket);
        });
    }

    // A live browser that sends too many headers reads the 431 and a
    // clean close, and the handler never sees the request.
    #[test]
    fn a_request_past_the_header_limit_is_answered_with_431_and_closed() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            send(&mut socket, &request_with_headers("/over", MAX_HEADERS + 1)).await;
            let (response, end) = read_to_end(&mut socket).await;

            assert_eq!(end, End::Closed);
            assert_eq!(response.as_bytes(), HEADER_OVERFLOW_RESPONSE);

            socket.close();
            assert_serves_a_new_client(stack).await;
        });

        let seen = bench.probe.seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].2, "/next");
    }

    // An abandoned connection is reset at the idle bound, well before
    // the socket timeout, and its worker serves the next client.
    #[test]
    fn a_connection_left_idle_is_reset_at_the_idle_bound() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            let opened = Instant::now();
            let (response, end) = read_to_end(&mut socket).await;
            let idle = opened.elapsed();

            assert_eq!((response.as_str(), end), ("", End::Reset));
            assert!(idle >= IDLE - SLACK, "idle for {idle:?}");
            assert!(idle <= IDLE + SLACK, "idle for {idle:?}");

            assert_serves_a_new_client(stack).await;
        });
    }

    // A kept connection waits for its next request under the idle bound
    // too, so a browser that leaves does not hold the worker.
    #[test]
    fn a_kept_connection_left_idle_is_reset_at_the_idle_bound() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            let (_, end) = get(&mut socket, "/one").await;
            assert_eq!(end, End::Found);
            let answered = Instant::now();

            let (_, end) = read_to_end(&mut socket).await;
            let idle = answered.elapsed();

            assert_eq!(end, End::Reset);
            assert!(idle >= IDLE - SLACK, "idle for {idle:?}");
            assert!(idle <= IDLE + SLACK, "idle for {idle:?}");
        });
    }

    // A request body that stops arriving is outside the idle bound, so
    // the socket timeout is what drops the connection.
    #[test]
    fn a_peer_that_stalls_inside_the_body_is_dropped_at_the_socket_timeout() {
        let mut bench = Bench::new();
        let stack = bench.stack;

        bench.run(async {
            let mut socket = connect(stack).await;
            send(&mut socket, "POST /upload HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc").await;
            let sent = Instant::now();
            let (_, end) = read_to_end(&mut socket).await;
            let stalled = sent.elapsed();

            assert_ne!(end, End::Found);
            assert!(stalled >= SOCKET_TIMEOUT - SLACK, "stalled for {stalled:?}");
            assert!(stalled <= SOCKET_TIMEOUT + SLACK, "stalled for {stalled:?}");

            assert_serves_a_new_client(stack).await;
        });
    }
}
