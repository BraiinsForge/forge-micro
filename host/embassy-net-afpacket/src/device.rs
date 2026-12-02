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

//! The `embassy-net` driver over the socket, and its two tokens.

use std::io::{self, Read, Write};
use std::task::Context;

use async_io::Async;
use embassy_net_driver::{Capabilities, Driver, HardwareAddress, LinkState};
use log::info;

use crate::AfPacket;

/// Async wrapper around an [`AfPacket`] socket, which is what
/// `embassy_net::new` takes.
pub struct AfPacketDevice {
    device: Async<AfPacket>,
}

impl AfPacketDevice {
    /// Opens the raw socket for async use, with the embassy stack seeing
    /// the interface's real MAC.
    ///
    /// # Errors
    ///
    /// Returns the underlying `io::Error` if the socket cannot be opened,
    /// the interface is unknown, or any of the `SIOC*` ioctls fail.
    pub fn new(name: &str) -> io::Result<Self> {
        Ok(Self {
            device: Async::new(AfPacket::new(name)?)?,
        })
    }

    /// Like [`Self::new`], but uses the supplied locally-administered MAC
    /// and enables promiscuous mode on the NIC.
    ///
    /// # Errors
    ///
    /// Returns the underlying `io::Error` if the socket cannot be opened,
    /// the interface is unknown, or any of the `SIOC*` / setsockopt calls
    /// fail.
    pub fn with_synthetic_mac(name: &str, hwaddr: [u8; 6]) -> io::Result<Self> {
        Ok(Self {
            device: Async::new(AfPacket::with_synthetic_mac(name, hwaddr)?)?,
        })
    }
}

impl Driver for AfPacketDevice {
    type RxToken<'a>
        = RxToken
    where
        Self: 'a;
    type TxToken<'a>
        = TxToken<'a>
    where
        Self: 'a;

    fn receive(&mut self, context: &mut Context) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let mut buffer = vec![0; self.device.get_ref().mtu];
        loop {
            // SAFETY: the read leaves the socket in place, so the reactor
            // keeps the descriptor it registered.
            match unsafe { self.device.get_mut() }.read(&mut buffer) {
                Ok(length) => {
                    buffer.truncate(length);
                    return Some((
                        RxToken { buffer },
                        TxToken {
                            device: &mut self.device,
                        },
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if !self.device.poll_readable(context).is_ready() {
                        return None;
                    }
                }
                Err(error) => panic!("BUG: AF_PACKET read failed: {error:?}"),
            }
        }
    }

    fn transmit(&mut self, _context: &mut Context) -> Option<Self::TxToken<'_>> {
        Some(TxToken {
            device: &mut self.device,
        })
    }

    fn capabilities(&self) -> Capabilities {
        let mut capabilities = Capabilities::default();
        capabilities.max_transmission_unit = self.device.get_ref().mtu;
        capabilities
    }

    fn link_state(&mut self, _context: &mut Context) -> LinkState {
        LinkState::Up
    }

    fn hardware_address(&self) -> HardwareAddress {
        HardwareAddress::Ethernet(self.device.get_ref().hwaddr)
    }
}

#[doc(hidden)]
pub struct RxToken {
    buffer: Vec<u8>,
}

impl embassy_net_driver::RxToken for RxToken {
    fn consume<R, F>(mut self, callback: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        callback(&mut self.buffer)
    }
}

#[doc(hidden)]
pub struct TxToken<'a> {
    device: &'a mut Async<AfPacket>,
}

impl embassy_net_driver::TxToken for TxToken<'_> {
    fn consume<R, F>(self, length: usize, callback: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buffer = vec![0; length];
        let result = callback(&mut buffer);

        // SAFETY: the write leaves the socket in place, so the reactor
        // keeps the descriptor it registered.
        match unsafe { self.device.get_mut() }.write(&buffer) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                info!("AF_PACKET transmit WouldBlock, frame dropped");
            }
            Err(error) => panic!("BUG: AF_PACKET write failed: {error:?}"),
        }

        result
    }
}
