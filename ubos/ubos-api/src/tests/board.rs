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

//! A whole board behind the REST service, for the tests that drive a
//! handler or a route: the tasks a firmware runs beside the service, a
//! stack with no link, and the connection a request travels on.

extern crate std;

/// A network driver with no link, which never receives or sends a frame.
/// The service needs a `Stack`, and only the network routes read it.
struct NoNetwork;

/// The token of a frame `NoNetwork` never hands out.
struct NoFrame;

impl embassy_net::driver::RxToken for NoFrame {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, f: F) -> R {
        f(&mut [])
    }
}

impl embassy_net::driver::TxToken for NoFrame {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, _len: usize, f: F) -> R {
        f(&mut [])
    }
}

impl embassy_net::driver::Driver for NoNetwork {
    type RxToken<'a> = NoFrame;
    type TxToken<'a> = NoFrame;

    fn receive(&mut self, _cx: &mut core::task::Context) -> Option<(NoFrame, NoFrame)> {
        None
    }

    fn transmit(&mut self, _cx: &mut core::task::Context) -> Option<NoFrame> {
        None
    }

    fn link_state(&mut self, _cx: &mut core::task::Context) -> embassy_net::driver::LinkState {
        embassy_net::driver::LinkState::Down
    }

    fn capabilities(&self) -> embassy_net::driver::Capabilities {
        embassy_net::driver::Capabilities::default()
    }

    fn hardware_address(&self) -> embassy_net::driver::HardwareAddress {
        embassy_net::driver::HardwareAddress::Ethernet([0; 6])
    }
}

/// The hashboard whose defaults the config task of a test starts on.
const BOARD_DESCRIPTOR: &ubos_machine::HashboardDescriptor = &ubos_machine::BMM101_HASHBOARD;

/// The bounds of a machine that offers the fixed tuner alone.
static MINING_BOUNDS: ubos_config::MiningBounds =
    BOARD_DESCRIPTOR.bounds(&[ubos_config::TunerInfo::Fixed { name: "Fixed" }], None);

/// The board facts the service reports.
pub(crate) static MINING_INFO: ubos_config::MiningInfo = ubos_config::mining_info(
    "TEST",
    "TEST",
    "TEST",
    1,
    &BOARD_DESCRIPTOR.defaults,
    &MINING_BOUNDS,
    ubos_config::DefaultTuning::Fixed,
);

/// A config store in memory, which the config task of a test loads from
/// and stores to.
struct MemoryStorage(std::collections::BTreeMap<u8, std::vec::Vec<u8>>);

impl ubos_config::Storage for MemoryStorage {
    type Error = core::convert::Infallible;

    async fn load<'b>(
        &mut self,
        key: u8,
        buffer: &'b mut [u8],
    ) -> Result<Option<&'b [u8]>, Self::Error> {
        let Some(data) = self.0.get(&key) else {
            return Ok(None);
        };
        buffer[..data.len()].copy_from_slice(data);
        Ok(Some(&buffer[..data.len()]))
    }

    async fn store(&mut self, key: u8, data: &[u8]) -> Result<(), Self::Error> {
        self.0.insert(key, data.to_vec());
        Ok(())
    }
}

/// A task of the board, which [`settle`] polls.
pub(crate) type Task = core::pin::Pin<std::boxed::Box<dyn core::future::Future<Output = ()>>>;

/// The service of a test and what stands behind it.
pub(crate) struct Board {
    pub(crate) service: &'static crate::rest::RestApiService,
    /// Publishes the address, the MAC and the clock that the service
    /// reports.
    pub(crate) net: ubos_net::net::Publisher,
    /// Publishes the flags of thermal as the thermal task does, and reads
    /// the acknowledge of the operator.
    pub(crate) thermal: ubos_thermal::Runner,
    /// Publishes the lifecycle status of mining as the miner does.
    pub(crate) mining: ubos_mining::Runner,
    /// The manager, the config task and the credential sync, each as the
    /// firmware runs it. A test reads what a request changed after these
    /// tasks handled what the request sent.
    tasks: core::cell::RefCell<[Task; 3]>,
}

/// A board over the handles that a firmware takes in `main` and a stack
/// with no link.
fn board() -> Board {
    let resources =
        std::boxed::Box::leak(std::boxed::Box::new(embassy_net::StackResources::<1>::new()));
    let (stack, runner) = embassy_net::new(NoNetwork, embassy_net::Config::default(), resources, 0);
    std::boxed::Box::leak(std::boxed::Box::new(runner));
    let (manager_runner, manager) = ubos_manager::Handle::take();
    let (config_runner, config) = ubos_config::Handle::take();
    let (net_publisher, net) = ubos_net::net::Handle::take();
    let (mining_runner, mining) = ubos_mining::Handle::take();
    let (thermal_runner, thermal) = ubos_thermal::Handle::take();
    let service = crate::rest::RestApiService::new(
        "test",
        "test",
        &MINING_INFO,
        &MINING_BOUNDS,
        thermal,
        manager,
        ubos_psu::Handle::take().1,
        ubos_cooling::Handle::take().1,
        mining,
        net,
        config,
        stratum_client::PoolCountersHandle::take(),
        stack,
    );
    let manager_runner = std::boxed::Box::leak(std::boxed::Box::new(manager_runner));
    let config_runner = std::boxed::Box::leak(std::boxed::Box::new(config_runner));
    let storage = MemoryStorage(std::collections::BTreeMap::new());
    let board = Board {
        service: std::boxed::Box::leak(std::boxed::Box::new(service)),
        net: net_publisher,
        thermal: thermal_runner,
        mining: mining_runner,
        tasks: core::cell::RefCell::new([
            std::boxed::Box::pin(async move {
                ubos_manager::run_manager(manager_runner, mining).await;
            }),
            std::boxed::Box::pin(async move {
                ubos_config::run(
                    config_runner,
                    storage,
                    &BOARD_DESCRIPTOR.defaults,
                    &MINING_INFO,
                    None,
                    None,
                )
                .await;
            }),
            std::boxed::Box::pin(async move {
                crate::rest::run_sync_credentials(config).await;
            }),
        ]),
    };
    // A handler waits for the first config, so the config task publishes
    // it before the first request.
    board.settle();
    board
}

std::thread_local! {
    /// The one board of a test. Each test runs in a process of its own,
    /// where the handles are taken once, and a test sends more than one
    /// request.
    pub(crate) static BOARD: Board = board();
}

/// The service of the test's board.
pub(crate) fn service() -> &'static crate::rest::RestApiService {
    BOARD.with(|board| board.service)
}

/// Polls that let each task handle every message that waits for it.
const SETTLE_POLLS: usize = 16;

impl Board {
    /// Lets the tasks of the board handle what waits for them.
    fn settle(&self) {
        let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
        for _ in 0..SETTLE_POLLS {
            for task in self.tasks.borrow_mut().iter_mut() {
                let _ = task.as_mut().poll(&mut cx);
            }
        }
    }
}

/// Lets the tasks of the board handle what the requests sent them.
pub(crate) fn settle() {
    BOARD.with(Board::settle);
}

/// A LAN address the default allow-list admits.
pub(crate) const LAN_PEER: core::net::IpAddr =
    core::net::IpAddr::V4(core::net::Ipv4Addr::new(192, 168, 1, 10));

/// The default credentials, `root:root`, as a Basic authorization value.
pub(crate) const BASIC_ROOT: &str = "Authorization: Basic cm9vdDpyb290";

/// The size of the buffer a test connection parses its headers into.
pub(crate) const HEADER_BUFFER_SIZE: usize = 1024;

/// A test connection, over the mock socket that carries its request.
pub(crate) type Connection<'b> =
    edge_http::io::server::Connection<'b, ubos_http::mock::MockSocket<'b>, 16>;

/// A connection that carries `request`, with its headers parsed into
/// `header_buffer`.
pub(crate) async fn connect<'b>(header_buffer: &'b mut [u8], request: &'b [u8]) -> Connection<'b> {
    edge_http::io::server::Connection::new(header_buffer, ubos_http::mock::MockSocket::new(request))
        .await
        .expect("BUG: Connection::new failed on mock HTTP request")
}

/// The status and the whole response a handler wrote to `connection`.
pub(crate) fn answer(mut connection: Connection<'_>) -> (u16, std::string::String) {
    let socket = connection
        .unbind()
        .expect("BUG: Connection::unbind after response");
    (
        socket.response_status(),
        std::string::String::from(socket.response_text()),
    )
}

/// The bytes of a request for `method path` with `headers` and `body`,
/// under a `Content-Length` of `content_length`. A test of a handler
/// states a length that differs from the body it sends.
pub(crate) fn raw_request(
    method: ubos_http::Method,
    path: &str,
    content_length: usize,
    headers: &[&str],
    body: &[u8],
) -> std::vec::Vec<u8> {
    let mut raw = std::format!("{method} {path} HTTP/1.1\r\nContent-Length: {content_length}\r\n");
    for header in headers {
        raw.push_str(header);
        raw.push_str("\r\n");
    }
    raw.push_str("\r\n");
    let mut raw = raw.into_bytes();
    raw.extend_from_slice(body);
    raw
}

/// Sends `method path` with `headers` and `body` to the service from
/// `peer`, and returns the status and the whole response.
pub(crate) fn request(
    peer: core::net::IpAddr,
    method: ubos_http::Method,
    path: &str,
    headers: &[&str],
    body: &[u8],
) -> (u16, std::string::String) {
    let raw = raw_request(method, path, body.len(), headers, body);
    ubos_auth::auth::init_credentials();
    let service = service();
    embassy_futures::block_on(async {
        let mut header_buffer = [0u8; HEADER_BUFFER_SIZE];
        let mut connection = connect(&mut header_buffer, &raw).await;
        let parts = ubos_http::extract_request_parts(&mut connection)
            .expect("BUG: the request parts of a mock request");
        // The service's future holds every route's buffers, so it lives
        // on the heap rather than on the test thread's stack.
        std::boxed::Box::pin(ubos_http::Service::handle(
            service,
            peer,
            &parts,
            &mut connection,
        ))
        .await
        .expect("BUG: the handler returned Err on a mock socket");
        answer(connection)
    })
}

/// Sends a `GET` for `path` with the default credentials.
pub(crate) fn get(path: &str) -> (u16, std::string::String) {
    request(LAN_PEER, ubos_http::Method::Get, path, &[BASIC_ROOT], &[])
}

/// Sends a `POST` of `body` to `path` with the default credentials.
pub(crate) fn post(path: &str, body: &[u8]) -> (u16, std::string::String) {
    request(LAN_PEER, ubos_http::Method::Post, path, &[BASIC_ROOT], body)
}

/// The body of a response that states its length.
pub(crate) fn body(response: &str) -> &str {
    response
        .split_once("\r\n\r\n")
        .expect("BUG: a response has a blank line after its headers")
        .1
}

/// The message of the panic that `catch_unwind` caught.
pub(crate) fn panic_message(panic: &(dyn core::any::Any + Send)) -> std::string::String {
    panic
        .downcast_ref::<&str>()
        .map(|message| std::string::String::from(*message))
        .or_else(|| panic.downcast_ref::<std::string::String>().cloned())
        .unwrap_or_default()
}

/// The stop mask the manager of the board published.
pub(crate) fn stop_reasons() -> ubos_manager::StopReasons {
    service().manager.stop_reasons()
}

/// Polls `task` once.
pub(crate) fn poll(task: &mut Task) {
    let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
    let _ = task.as_mut().poll(&mut cx);
}
