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

//! The wire and the clock that the network tests run on.
//!
//! The wire is a network driver whose frames loop back to its own
//! stack, and it can answer DHCP. The clock is the mock time driver,
//! which [`run_for`] moves while it polls the tasks of a test.

use core::cell::Cell;
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::boxed::Box;
use std::collections::VecDeque;
use std::rc::Rc;
use std::vec::Vec;

use embassy_net::driver::{Capabilities, Driver, HardwareAddress, LinkState, RxToken, TxToken};
use embassy_net::{Ipv4Address, Stack, StackResources};
use embassy_time::{Duration, Instant, MockDriver};

/// The network stack and the tasks under test log through `defmt` when
/// the feature is on, and no board's global logger is reachable from a
/// host build, so this binary carries one that discards every frame.
#[cfg(feature = "defmt")]
mod test_logger {
    #[defmt::global_logger]
    struct TestLogger;

    // `defmt` needs a timestamp source next to the logger; nothing
    // decodes the frames, so every timestamp reads zero.
    defmt::timestamp!("{=u32}", 0);

    // Safety: the logger keeps no state and drops every byte, so it has
    // nothing that two contexts could reach at once.
    unsafe impl defmt::Logger for TestLogger {
        fn acquire() {}

        unsafe fn flush() {}

        unsafe fn release() {}

        unsafe fn write(_bytes: &[u8]) {}
    }

    /// Turns a panic raised through `defmt` into a std panic. The network
    /// stack links that hook when the feature is on, and a panic there
    /// must fail the test that reached it.
    #[defmt::panic_handler]
    fn defmt_panic() -> ! {
        core::panic!("BUG: a panic raised through defmt")
    }
}

/// A network driver that hands every frame it sends back to its own
/// stack, and answers the DHCP client of the stack while `dhcp` is set.
struct Wire {
    frames: VecDeque<Vec<u8>>,
    dhcp: Rc<Cell<bool>>,
}

/// A frame the stack receives from [`Wire`].
struct Received(Vec<u8>);

/// The right to send one frame on [`Wire`].
struct Sending<'a>(&'a mut Wire);

impl RxToken for Received {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(mut self, f: F) -> R {
        f(&mut self.0)
    }
}

impl TxToken for Sending<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut frame = std::vec![0u8; len];
        let result = f(&mut frame);
        let answer = if self.0.dhcp.get() {
            dhcp_answer(&frame)
        } else {
            None
        };
        self.0.frames.push_back(answer.unwrap_or(frame));
        result
    }
}

/// The largest Ethernet frame [`Wire`] carries.
const FRAME_LEN: usize = 1514;

/// The hardware address of the stack.
const STACK_MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0x01];

impl Driver for Wire {
    type RxToken<'a> = Received;
    type TxToken<'a> = Sending<'a>;

    fn receive(&mut self, _cx: &mut Context) -> Option<(Received, Sending<'_>)> {
        let frame = self.frames.pop_front()?;
        Some((Received(frame), Sending(self)))
    }

    fn transmit(&mut self, _cx: &mut Context) -> Option<Sending<'_>> {
        Some(Sending(self))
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
        HardwareAddress::Ethernet(STACK_MAC)
    }
}

/// The DHCP server of [`Wire`], which is also the router and the
/// resolver its lease names.
pub(super) const DHCP_SERVER: [u8; 4] = [192, 168, 7, 1];

/// The address [`Wire`] leases.
pub(super) const LEASE: Ipv4Address =
    Ipv4Address::new(DHCP_SERVER[0], DHCP_SERVER[1], DHCP_SERVER[2], 77);

/// Where the DHCP message starts in an Ethernet frame that carries it
/// over IPv4 with no options and UDP.
const DHCP_START: usize = 14 + 20 + 8;

/// Where the options start in a DHCP message, after the fixed fields
/// and the magic cookie.
const DHCP_OPTIONS_START: usize = 240;

/// The option that carries the type of a DHCP message.
const DHCP_MESSAGE_TYPE: u8 = 53;

/// The offer or the acknowledgement a DHCP server sends for `frame`, or
/// `None` when the frame is no discover and no request of a client.
fn dhcp_answer(frame: &[u8]) -> Option<Vec<u8>> {
    let is_ipv4_udp = frame.get(12..14)? == [0x08, 0x00] && *frame.get(23)? == 17;
    if !is_ipv4_udp || frame.get(36..38)? != [0, 67] {
        return None;
    }
    let request = frame.get(DHCP_START..)?;
    let mut options = request.get(DHCP_OPTIONS_START..)?;
    let request_type = loop {
        match options {
            [DHCP_MESSAGE_TYPE, 1, kind, ..] => break *kind,
            [0, rest @ ..] => options = rest,
            [code, length, rest @ ..] if *code != 255 => {
                options = rest.get(usize::from(*length)..)?;
            }
            _ => return None,
        }
    };
    // A discover is answered with an offer and a request with an
    // acknowledgement.
    let answer_type = match request_type {
        1 => 2,
        3 => 5,
        _ => return None,
    };

    let mut message = std::vec![0u8; DHCP_OPTIONS_START];
    // A reply over Ethernet, with the transaction and the hardware
    // address of the client it answers.
    message[..3].copy_from_slice(&[2, 1, 6]);
    message[4..8].copy_from_slice(request.get(4..8)?);
    message[16..20].copy_from_slice(&LEASE.octets());
    message[20..24].copy_from_slice(&DHCP_SERVER);
    message[28..34].copy_from_slice(request.get(28..34)?);
    message[236..240].copy_from_slice(&[99, 130, 83, 99]);
    message.extend_from_slice(&[DHCP_MESSAGE_TYPE, 1, answer_type]);
    for option in [54, 3, 6] {
        message.extend_from_slice(&[option, 4]);
        message.extend_from_slice(&DHCP_SERVER);
    }
    // An hour of lease on a /24, then the end of the options.
    message.extend_from_slice(&[51, 4, 0, 0, 0x0e, 0x10]);
    message.extend_from_slice(&[1, 4, 255, 255, 255, 0]);
    message.push(255);

    let udp_length = u16::try_from(8 + message.len()).ok()?;
    let mut ip = [0u8; 20];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&(20 + udp_length).to_be_bytes());
    ip[8..10].copy_from_slice(&[64, 17]);
    ip[12..16].copy_from_slice(&DHCP_SERVER);
    ip[16..20].copy_from_slice(&[255; 4]);
    let sum: u32 = ip
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u32::from(u16::from_be_bytes(*pair)))
        .sum();
    let folded = (sum & 0xffff) + (sum >> 16);
    let checksum = !u16::try_from((folded & 0xffff) + (folded >> 16)).ok()?;
    ip[10..12].copy_from_slice(&checksum.to_be_bytes());

    // A broadcast from the server, as IPv4.
    let mut answer = std::vec![0xff; 6];
    answer.extend_from_slice(&[0x02, 0, 0, 0, 0, 0x02, 0x08, 0x00]);
    answer.extend_from_slice(&ip);
    // From the server port to the client port, with no checksum.
    answer.extend_from_slice(&[0, 67, 0, 68]);
    answer.extend_from_slice(&udp_length.to_be_bytes());
    answer.extend_from_slice(&[0, 0]);
    answer.extend_from_slice(&message);
    Some(answer)
}

/// The step the mock clock moves between two polls, which is shorter
/// than every wait of the tests.
const STEP: Duration = Duration::from_millis(10);

/// The slack a wait may end after its bound, for the steps of the clock
/// and the segments that carry the end across the wire.
pub(super) const SLACK: Duration = Duration::from_millis(200);

/// A task that runs beside the future of a test.
pub(super) type Task = Pin<Box<dyn Future<Output = ()>>>;

/// Polls `tasks` and `future` in turn for `time` on the mock clock, and
/// returns what `future` resolved to, or `None` when it still waits.
pub(super) fn run_for<F: Future>(
    tasks: &mut [Task],
    mut future: Pin<&mut F>,
    time: Duration,
) -> Option<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    let end = Instant::now() + time;
    loop {
        for task in tasks.iter_mut() {
            let _ = task.as_mut().poll(&mut cx);
        }
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return Some(output);
        }
        if Instant::now() >= end {
            return None;
        }
        MockDriver::get().advance(STEP);
    }
}

/// Leaks `value`, which gives a test the `'static` borrow a board takes
/// from a static cell.
pub(super) fn leak<T>(value: T) -> &'static mut T {
    Box::leak(Box::new(value))
}

/// A stack on a [`Wire`] that starts on `config`, with its network task
/// and the switch of the DHCP server of the wire.
pub(super) fn stack(
    config: embassy_net::Config,
    dhcp: bool,
) -> (Stack<'static>, Task, Rc<Cell<bool>>) {
    MockDriver::get().reset();
    let dhcp = Rc::new(Cell::new(dhcp));
    let wire = Wire {
        frames: VecDeque::new(),
        dhcp: dhcp.clone(),
    };
    let resources = leak(StackResources::<8>::new());
    let (stack, mut runner) = embassy_net::new(wire, config, resources, 0);
    let task = Box::pin(async move {
        runner.run().await;
    });
    (stack, task, dhcp)
}
