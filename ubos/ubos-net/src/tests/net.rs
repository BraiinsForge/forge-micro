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

//! Tests for the stratum connect, the network control and the
//! published state.
//!
//! Both run on a network stack whose frames loop back to it, so a
//! connect reaches a listener of the same stack and a DNS query reaches
//! a resolver of the same stack. The wire can also answer DHCP, which
//! gives the network control a lease to publish and to confirm.

use core::cell::{Cell, RefCell};
use core::pin::pin;
use std::boxed::Box;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::string::{String, ToString};
use std::vec::Vec;

use embassy_net::{Ipv4Cidr, StaticConfigV4};
use rusty_fork::rusty_fork_test;

use super::{
    DNS_QUERY_TIMEOUT, DhcpConfig, Duration, Handle, Instant, IpAddress, Ipv4Address, Message,
    NetState, NetworkConfig, NetworkMode, OBSERVE_INTERVAL, PacketMetadata, REPLY_FLUSH_DELAY,
    Stack, StratumConnectError, TcpSocket, UdpSocket, connect_stratum, run_network_control,
};

#[path = "net_wire.rs"]
mod wire;

use wire::{DHCP_SERVER, LEASE, SLACK, Task, leak, run_for, stack};

// ---------------------------------------------------------------------------
// connect_stratum
// ---------------------------------------------------------------------------

/// The address of the stack of the connect tests, which is also the
/// pool and the resolver.
const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 0, 2);

/// An address of the same network that no host holds.
const ABSENT: Ipv4Address = Ipv4Address::new(10, 0, 0, 9);

/// The port the pool listens on.
const POOL_PORT: u16 = 3333;

/// A port of the stack that nothing listens on.
const CLOSED_PORT: u16 = 3334;

/// The port the resolver listens on.
const DNS_PORT: u16 = 53;

/// The timeout the tests give each connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The size of each socket buffer.
const SOCKET_BUFFER_LEN: usize = 1024;

/// The largest DNS message the resolver reads.
const DNS_MESSAGE_LEN: usize = 512;

/// The time one connect may take on the mock clock.
const CONNECT_LIMIT: Duration = Duration::from_secs(60);

/// What the resolver does with a query.
enum Resolver {
    /// Answer with these addresses.
    Answers(&'static [Ipv4Address]),
    /// Answer that the name does not exist.
    UnknownName,
    /// Read the query and send nothing.
    Silent,
}

impl Resolver {
    /// The response to `query`, or `None` when the resolver stays silent.
    fn response(&self, query: &[u8]) -> Option<Vec<u8>> {
        let (answers, code): (&[Ipv4Address], u8) = match self {
            Self::Answers(answers) => (answers, 0),
            Self::UnknownName => (&[], 3),
            Self::Silent => return None,
        };
        let mut response = query.to_vec();
        // A response to a recursive query, with the result code.
        response[2] = 0x81;
        response[3] = 0x80 | code;
        response[6..8].copy_from_slice(&u16::try_from(answers.len()).ok()?.to_be_bytes());
        for address in answers {
            // The name of the question, as an A record of class IN that
            // lives a minute.
            response.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            response.extend_from_slice(&address.octets());
        }
        Some(response)
    }
}

/// The name a DNS query asks for, with dots between its labels.
fn question_name(query: &[u8]) -> String {
    let mut name = String::new();
    let mut rest = query.get(12..).unwrap_or(&[]);
    while let [length, tail @ ..] = rest {
        let length = usize::from(*length);
        if length == 0 || length > tail.len() {
            break;
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(&String::from_utf8_lossy(&tail[..length]));
        rest = &tail[length..];
    }
    name
}

/// A stack with a pool that accepts one connection and a resolver, and
/// what each of them saw.
struct Lan {
    stack: Stack<'static>,
    /// The network task, the pool and the resolver.
    tasks: [Task; 3],
    /// Connections the pool accepted.
    accepted: Rc<Cell<usize>>,
    /// The names the resolver was asked for.
    queries: Rc<RefCell<Vec<String>>>,
}

impl Lan {
    fn new(resolver: Resolver) -> Self {
        let mut dns_servers = heapless::Vec::new();
        dns_servers.push(ADDRESS).expect("the list has room");
        let config = embassy_net::Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(ADDRESS, 24),
            gateway: None,
            dns_servers,
        });
        let (stack, network, _dhcp) = stack(config, false);
        let accepted = Rc::new(Cell::new(0));
        let queries = Rc::new(RefCell::new(Vec::new()));
        let pool = {
            let accepted = accepted.clone();
            Box::pin(async move {
                let mut socket = TcpSocket::new(
                    stack,
                    leak([0u8; SOCKET_BUFFER_LEN]),
                    leak([0u8; SOCKET_BUFFER_LEN]),
                );
                socket
                    .accept(POOL_PORT)
                    .await
                    .expect("the pool accepted a connection");
                accepted.set(accepted.get() + 1);
                core::future::pending::<()>().await;
            })
        };
        let resolve = {
            let queries = queries.clone();
            Box::pin(async move {
                let mut socket = UdpSocket::new(
                    stack,
                    leak([PacketMetadata::EMPTY; 4]),
                    leak([0u8; DNS_MESSAGE_LEN]),
                    leak([PacketMetadata::EMPTY; 4]),
                    leak([0u8; DNS_MESSAGE_LEN]),
                );
                socket.bind(DNS_PORT).expect("the resolver bound its port");
                let mut query = [0u8; DNS_MESSAGE_LEN];
                loop {
                    let Ok((length, peer)) = socket.recv_from(&mut query).await else {
                        continue;
                    };
                    let query = &query[..length];
                    queries.borrow_mut().push(question_name(query));
                    if let Some(response) = resolver.response(query) {
                        socket
                            .send_to(&response, peer)
                            .await
                            .expect("the resolver sent its response");
                    }
                }
            })
        };
        Self {
            stack,
            tasks: [network, pool, resolve],
            accepted,
            queries,
        }
    }

    /// Connects to `host` on `port` as the stratum client does, and
    /// returns the result with the time the connect took.
    fn connect(
        &mut self,
        host: &str,
        port: u16,
    ) -> (Result<TcpSocket<'static>, StratumConnectError>, Duration) {
        let started = Instant::now();
        let connect = pin!(connect_stratum(
            self.stack,
            host,
            port,
            CONNECT_TIMEOUT,
            leak([0u8; SOCKET_BUFFER_LEN]),
            leak([0u8; SOCKET_BUFFER_LEN]),
        ));
        let result = run_for(&mut self.tasks, connect, CONNECT_LIMIT)
            .expect("the connect ended within the limit of the test");
        let took = started.elapsed();
        // One more poll lets the pool count the connection it accepted.
        let idle = pin!(core::future::pending::<()>());
        assert!(run_for(&mut self.tasks, idle, Duration::from_ticks(0)).is_none());
        (result, took)
    }
}

/// The address and the port of the pool, as the remote end of a socket.
fn pool_endpoint() -> embassy_net::IpEndpoint {
    embassy_net::IpEndpoint::new(IpAddress::Ipv4(ADDRESS), POOL_PORT)
}

rusty_fork_test! {
    // The pool of an operator who gives an address is reached with no
    // resolver in the path.
    #[test]
    fn an_ipv4_literal_connects_to_that_address_with_no_dns_query() {
        let mut lan = Lan::new(Resolver::Silent);

        let (result, _) = lan.connect(&ADDRESS.to_string(), POOL_PORT);

        let socket = result.expect("the pool is reachable");
        assert_eq!(socket.remote_endpoint(), Some(pool_endpoint()));
        assert_eq!(lan.accepted.get(), 1);
        assert_eq!(*lan.queries.borrow(), [""; 0]);
    }

    #[test]
    fn a_host_name_connects_to_the_address_its_dns_answer_names() {
        let mut lan = Lan::new(Resolver::Answers(&[ADDRESS]));

        let (result, _) = lan.connect("pool.example", POOL_PORT);

        let socket = result.expect("the pool is reachable");
        assert_eq!(socket.remote_endpoint(), Some(pool_endpoint()));
        assert_eq!(lan.accepted.get(), 1);
        assert_eq!(*lan.queries.borrow(), ["pool.example"]);
    }

    // The stratum task tries its next pool only after this one fails,
    // so a refused name has to fail at once and open no connection.
    #[test]
    fn a_name_the_resolver_does_not_know_fails_with_no_connect() {
        let mut lan = Lan::new(Resolver::UnknownName);

        let (result, took) = lan.connect("pool.example", POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::DnsQueryFailed)));
        assert!(took <= SLACK, "took {took:?}");
        assert_eq!(lan.accepted.get(), 0);
    }

    #[test]
    fn a_dns_answer_with_no_address_fails_with_no_connect() {
        let mut lan = Lan::new(Resolver::Answers(&[]));

        let (result, took) = lan.connect("pool.example", POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::DnsQueryFailed)));
        assert!(took <= SLACK, "took {took:?}");
        assert_eq!(lan.accepted.get(), 0);
    }

    // A resolver that never answers holds the stratum task for the
    // query timeout and no longer.
    #[test]
    fn a_resolver_that_never_answers_fails_at_the_query_timeout() {
        let mut lan = Lan::new(Resolver::Silent);

        let (result, took) = lan.connect("pool.example", POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::DnsQueryFailed)));
        assert!(took >= DNS_QUERY_TIMEOUT - SLACK, "took {took:?}");
        assert!(took <= DNS_QUERY_TIMEOUT + SLACK, "took {took:?}");
        assert_eq!(lan.queries.borrow().first().map(String::as_str), Some("pool.example"));
    }

    #[test]
    fn an_address_that_refuses_the_connection_fails_at_once() {
        let mut lan = Lan::new(Resolver::Silent);

        let (result, took) = lan.connect(&ADDRESS.to_string(), CLOSED_PORT);

        assert!(matches!(result, Err(StratumConnectError::ConnectFailed)));
        assert!(took <= SLACK, "took {took:?}");
    }

    // A pool that is gone holds the stratum task for the timeout of the
    // caller and no longer.
    #[test]
    fn an_address_that_never_answers_fails_at_the_connect_timeout() {
        let mut lan = Lan::new(Resolver::Silent);

        let (result, took) = lan.connect(&ABSENT.to_string(), POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::ConnectFailed)));
        assert!(took >= CONNECT_TIMEOUT - SLACK, "took {took:?}");
        assert!(took <= CONNECT_TIMEOUT + SLACK, "took {took:?}");
        assert_eq!(lan.accepted.get(), 0);
    }

    // The address a name resolves to is the only one tried, so a pool
    // that is gone behind a good name fails the connect too.
    #[test]
    fn a_resolved_address_that_never_answers_fails_at_the_connect_timeout() {
        let mut lan = Lan::new(Resolver::Answers(&[ABSENT]));

        let (result, took) = lan.connect("pool.example", POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::ConnectFailed)));
        assert!(took >= CONNECT_TIMEOUT - SLACK, "took {took:?}");
        assert!(took <= CONNECT_TIMEOUT + SLACK, "took {took:?}");
        assert_eq!(lan.accepted.get(), 0);
    }

    // The network stack keeps the first address of an answer, so a pool
    // that is gone at that address fails the connect in one timeout,
    // and the stratum task moves on to its next pool.
    #[test]
    fn a_dns_answer_with_two_addresses_tries_the_first_alone() {
        let mut lan = Lan::new(Resolver::Answers(&[ABSENT, ADDRESS]));

        let (result, took) = lan.connect("pool.example", POOL_PORT);

        assert!(matches!(result, Err(StratumConnectError::ConnectFailed)));
        assert!(took >= CONNECT_TIMEOUT - SLACK, "took {took:?}");
        assert!(took <= CONNECT_TIMEOUT + SLACK, "took {took:?}");
        assert_eq!(lan.accepted.get(), 0);
    }
}

// ---------------------------------------------------------------------------
// run_network_control
// ---------------------------------------------------------------------------

/// The bounds of a machine that offers the fixed tuner alone.
static MINING_BOUNDS: ubos_config::MiningBounds =
    ubos_machine::MINIMINER_RP2350.bounds(&[ubos_config::TunerInfo::Fixed { name: "Fixed" }]);

/// The board facts the config task starts on.
static MINING_INFO: ubos_config::MiningInfo =
    ubos_machine::BMM101_HASHBOARD.mining_info(&MINING_BOUNDS, ubos_config::DefaultTuning::Fixed);

static THERMAL_INFO: ubos_config::ThermalInfo = ubos_machine::BMM101_HASHBOARD.thermal_info();

/// A config store in memory, which the config task of a test loads from
/// and stores to.
struct MemoryStorage(BTreeMap<u8, Vec<u8>>);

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

/// The time the network control takes to put a published change on the
/// stack and to publish the address that follows.
const APPLIED: Duration = Duration::from_millis(
    REPLY_FLUSH_DELAY.as_millis() + 2 * OBSERVE_INTERVAL.as_millis() + SLACK.as_millis(),
);

/// A static network on the /24 of the DHCP server, whose address ends
/// in `host`.
fn static_network(host: u8) -> NetworkConfig {
    let mut dns = heapless::Vec::new();
    dns.push(DHCP_SERVER).expect("the list has room");
    NetworkConfig {
        mode: NetworkMode::Static {
            address: static_address(host).octets(),
            prefix_len: 24,
            gateway: DHCP_SERVER,
            dns,
        },
        ..NetworkConfig::default()
    }
}

/// The address [`static_network`] gives `host`, on the network of the
/// DHCP server.
fn static_address(host: u8) -> Ipv4Address {
    let [a, b, c, _] = DHCP_SERVER;
    Ipv4Address::new(a, b, c, host)
}

/// A browser session with `name` as its token.
fn session(name: &str) -> heapless::String<32> {
    let mut token = heapless::String::new();
    token.push_str(name).expect("the token fits");
    token
}

/// A board that boots on DHCP, as the default configuration says, with
/// the config task and the network control a firmware runs.
struct Board {
    stack: Stack<'static>,
    net: Handle,
    config: ubos_config::Handle,
    /// Whether the network of the board has a DHCP server.
    dhcp: Rc<Cell<bool>>,
    /// The network task, the config task and the network control.
    tasks: [Task; 3],
}

impl Board {
    /// The tasks are polled once here, as a firmware starts them before
    /// its HTTP servers take the first network change.
    fn new(dhcp: bool) -> Self {
        let boot = embassy_net::Config::dhcpv4(DhcpConfig::default());
        let (stack, network, dhcp) = stack(boot, dhcp);
        let (publisher, net) = Handle::take();
        let (config_runner, config) = ubos_config::Handle::take();
        let config_runner = leak(config_runner);
        let mut board = Self {
            stack,
            net,
            config,
            dhcp,
            tasks: [
                network,
                Box::pin(async move {
                    ubos_config::run(
                        config_runner,
                        MemoryStorage(BTreeMap::new()),
                        &ubos_machine::BMM101_HASHBOARD.defaults,
                        &MINING_INFO,
                        &THERMAL_INFO,
                        None,
                        None,
                    )
                    .await;
                }),
                Box::pin(async move {
                    run_network_control(stack, publisher, config).await;
                }),
            ],
        };
        board.advance(Duration::from_ticks(0));
        board
    }

    /// Runs the tasks of the board for `time` on the mock clock.
    fn advance(&mut self, time: Duration) {
        let idle = pin!(core::future::pending::<()>());
        assert!(run_for(&mut self.tasks, idle, time).is_none());
    }

    /// Sends the network change an operator asks for.
    fn apply(&mut self, network: NetworkConfig, confirm: bool) {
        let message = Message::ApplyNetwork { network, confirm };
        assert!(
            self.config.try_send(message),
            "the command channel has room"
        );
    }

    /// The confirm window of the preview just applied, as the config
    /// task reports it. The task owns the length of the window, and it
    /// reverts a preview that nothing confirmed within it.
    fn confirm_window(&mut self) -> Duration {
        self.advance(Duration::from_ticks(0));
        let seconds = self.config.pending_seconds_remaining();
        assert_ne!(seconds, 0, "a preview is pending");
        Duration::from_secs(seconds)
    }

    /// The address the stack runs on, or `None` while it has none.
    fn address(&self) -> Option<Ipv4Address> {
        self.stack
            .config_v4()
            .map(|config| config.address.address())
    }

    /// The address the network handle reports to the display and the API.
    fn published(&self) -> Option<Ipv4Address> {
        self.net.current().and_then(|state| state.ipv4)
    }

    /// The mode of the committed network, which a reboot comes up on.
    fn committed(&self) -> NetworkMode {
        embassy_futures::block_on(self.config.current())
            .network
            .mode
    }
}

rusty_fork_test! {
    // The switch drops the connection the change arrived on, so the
    // stack keeps its network until the reply had time to leave.
    #[test]
    fn a_network_change_reaches_the_stack_after_the_reply_flush_delay() {
        let mut board = Board::new(false);
        board.advance(OBSERVE_INTERVAL);
        assert_eq!(board.address(), None);

        board.apply(static_network(50), false);
        board.advance(REPLY_FLUSH_DELAY - SLACK);
        assert_eq!(board.address(), None);

        board.advance(SLACK * 2);
        let mut dns_servers = heapless::Vec::new();
        dns_servers.push(Ipv4Address::from(DHCP_SERVER)).expect("the list has room");
        assert_eq!(
            board.stack.config_v4(),
            Some(StaticConfigV4 {
                address: Ipv4Cidr::new(static_address(50), 24),
                gateway: Some(Ipv4Address::from(DHCP_SERVER)),
                dns_servers,
            })
        );
    }

    // A browser that keeps its session across the switch would skip the
    // login that shows the operator the change took effect.
    #[test]
    fn a_network_change_ends_every_browser_session() {
        let mut board = Board::new(false);
        ubos_auth::session::create_session(session("browser"));

        board.apply(static_network(50), false);
        board.advance(REPLY_FLUSH_DELAY - SLACK);
        assert!(ubos_auth::session::validate_session("browser"));

        board.advance(SLACK * 2);
        assert!(!ubos_auth::session::validate_session("browser"));
    }

    // The config task publishes the network on every apply, and one
    // that changes nothing must not drop the connections and sessions.
    #[test]
    fn a_republished_network_keeps_the_stack_and_the_sessions() {
        let mut board = Board::new(false);
        board.apply(static_network(50), false);
        board.advance(APPLIED);
        ubos_auth::session::create_session(session("browser"));

        board.apply(static_network(50), false);
        board.advance(APPLIED);

        assert!(ubos_auth::session::validate_session("browser"));
        assert_eq!(board.address(), Some(static_address(50)));
    }

    #[test]
    fn the_address_of_a_dhcp_lease_is_published() {
        let mut board = Board::new(true);
        assert_eq!(board.published(), None);

        board.advance(OBSERVE_INTERVAL + SLACK);

        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.published(), Some(LEASE));
    }

    #[test]
    fn the_address_of_an_applied_network_replaces_the_published_one() {
        let mut board = Board::new(true);
        board.advance(OBSERVE_INTERVAL + SLACK);
        assert_eq!(board.published(), Some(LEASE));

        board.apply(static_network(50), false);
        board.advance(APPLIED);

        assert_eq!(board.published(), Some(static_address(50)));
    }

    // Only an operator who reaches the new address proves a static
    // network works, so the preview stays pending and its window ends
    // with the board back on the network it had.
    #[test]
    fn a_static_preview_is_left_unconfirmed_and_reverts_when_its_window_ends() {
        let mut board = Board::new(true);
        board.advance(OBSERVE_INTERVAL + SLACK);

        board.apply(static_network(50), true);
        let window = board.confirm_window();
        board.advance(APPLIED * 3);
        assert_eq!(board.address(), Some(static_address(50)));
        assert_eq!(board.config.pending_mode_is_static(), Some(true));

        board.advance(window);
        assert_eq!(board.config.pending_mode_is_static(), None);
        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.published(), Some(LEASE));
        assert_eq!(board.committed(), NetworkMode::Dhcp);
    }

    // A lease is the proof that a DHCP network works, so the network
    // control confirms the preview and the board stays on it.
    #[test]
    fn a_dhcp_preview_is_confirmed_by_its_lease() {
        let mut board = Board::new(true);
        board.apply(static_network(50), false);
        board.advance(APPLIED);
        assert_eq!(board.address(), Some(static_address(50)));

        board.apply(NetworkConfig::default(), true);
        let window = board.confirm_window();
        board.advance(APPLIED);
        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.config.pending_mode_is_static(), None);
        assert_eq!(board.committed(), NetworkMode::Dhcp);

        board.advance(window);
        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.published(), Some(LEASE));
    }

    // A DHCP network that gives no lease must not strand the board, so
    // the preview stays pending and its window ends with the board
    // back on its static network.
    #[test]
    fn a_dhcp_preview_with_no_lease_reverts_when_its_window_ends() {
        let mut board = Board::new(false);
        board.apply(static_network(50), false);
        board.advance(APPLIED);

        board.apply(NetworkConfig::default(), true);
        let window = board.confirm_window();
        board.advance(APPLIED * 3);
        assert_eq!(board.address(), None);
        assert_eq!(board.config.pending_mode_is_static(), Some(false));

        board.advance(window);
        assert_eq!(board.config.pending_mode_is_static(), None);
        assert_eq!(board.address(), Some(static_address(50)));
        assert_eq!(board.committed(), static_network(50).mode);
    }

    // A lease that lands late in the window still confirms the preview,
    // since the network control asks on every poll until one lands.
    #[test]
    fn a_dhcp_preview_is_confirmed_by_a_lease_that_lands_late() {
        let mut board = Board::new(false);
        board.apply(static_network(50), false);
        board.advance(APPLIED);
        board.apply(NetworkConfig::default(), true);
        let window = board.confirm_window();
        board.advance(window / 2);
        assert_eq!(board.config.pending_mode_is_static(), Some(false));

        board.dhcp.set(true);
        board.advance(window / 4);
        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.config.pending_mode_is_static(), None);

        board.advance(window);
        assert_eq!(board.address(), Some(LEASE));
        assert_eq!(board.committed(), NetworkMode::Dhcp);
    }
}

// ---------------------------------------------------------------------------
// the published state
// ---------------------------------------------------------------------------

rusty_fork_test! {
    #[test]
    fn a_lost_address_leaves_the_published_state() {
        let (publisher, net) = Handle::take();
        publisher.set_mac([2, 0, 0, 0, 0, 1]);
        publisher.set_ipv4(Ipv4Address::new(192, 168, 1, 20));

        publisher.clear_ipv4();

        assert_eq!(
            net.current(),
            Some(NetState {
                ipv4: None,
                mac: Some([2, 0, 0, 0, 0, 1]),
                ntp_offset: None,
            })
        );
    }

    #[test]
    fn a_clear_with_no_address_publishes_nothing() {
        let (publisher, net) = Handle::take();

        publisher.clear_ipv4();

        assert_eq!(net.current(), None);
    }
}
