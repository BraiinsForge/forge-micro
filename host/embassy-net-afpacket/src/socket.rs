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

//! The raw socket: its open, its interface setup and its byte I/O.

use std::io::{self, Read, Write};
use std::mem;
use std::os::unix::io::{AsFd, AsRawFd, BorrowedFd, RawFd};

/// smoltcp counts L2 in its MTU, so this is added to the IP MTU that
/// `SIOCGIFMTU` returns.
const ETHERNET_HEADER_LEN: usize = 14;

/// The C union in `<net/if.h>` is a 24-byte buffer here, which holds any
/// of the `ifr_ifindex`, `ifr_mtu` and `ifr_hwaddr` variants this crate
/// uses.
#[repr(C)]
struct Ifreq {
    name: [libc::c_char; libc::IF_NAMESIZE],
    data: [u8; 24],
}

impl Ifreq {
    fn new(name: &str) -> io::Result<Self> {
        if name.len() >= libc::IF_NAMESIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "interface name too long",
            ));
        }
        let mut request = Self {
            name: [0; libc::IF_NAMESIZE],
            data: [0; 24],
        };
        for (slot, byte) in request.name.iter_mut().zip(name.as_bytes()) {
            *slot = *byte as libc::c_char;
        }
        Ok(request)
    }
}

/// `request` is both the input and the output: the kernel writes its
/// answer back into the same struct. A free function rather than a
/// method, because the receiver would be the file descriptor, a bare
/// `libc::c_int` that `std` declares.
fn ioctl(fd: libc::c_int, command: libc::c_ulong, request: &mut Ifreq) -> io::Result<()> {
    let result = unsafe { libc::ioctl(fd, command as _, std::ptr::from_mut(request)) };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Raw `AF_PACKET` socket bound to a single interface. Reads return the
/// next full Ethernet frame seen on the interface; writes inject a frame
/// out of it.
#[derive(Debug)]
pub struct AfPacket {
    fd: libc::c_int,
    pub(crate) mtu: usize,
    pub(crate) hwaddr: [u8; 6],
}

impl AsRawFd for AfPacket {
    fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl AsFd for AfPacket {
    fn as_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: the socket stays open until `AfPacket` drops, which the
        // borrow outlives by no path.
        unsafe { BorrowedFd::borrow_raw(self.fd) }
    }
}

impl AfPacket {
    /// Open a non-blocking raw socket bound to `name`, reporting that
    /// interface's real MAC. Requires `CAP_NET_RAW`.
    ///
    /// # Errors
    ///
    /// Returns the underlying `io::Error` if the socket cannot be opened,
    /// the interface is unknown, or any of the `SIOC*` ioctls fail.
    pub fn new(name: &str) -> io::Result<Self> {
        Self::open(name, None)
    }

    /// Like [`Self::new`], but reports `hwaddr` to the embassy stack
    /// instead of the kernel's interface MAC, and puts the NIC in
    /// promiscuous mode for the lifetime of the socket.
    ///
    /// # Errors
    ///
    /// Returns the underlying `io::Error` if the socket cannot be opened,
    /// the interface is unknown, or any of the `SIOC*` / setsockopt calls
    /// fail.
    pub fn with_synthetic_mac(name: &str, hwaddr: [u8; 6]) -> io::Result<Self> {
        Self::open(name, Some(hwaddr))
    }

    fn open(name: &str, override_hwaddr: Option<[u8; 6]>) -> io::Result<Self> {
        // ETH_P_ALL is in host byte order in the libc constant; the kernel
        // expects it big-endian on the wire-facing fields.
        let protocol = (libc::ETH_P_ALL as u16).to_be();
        let socket_type = libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
        let fd = unsafe { libc::socket(libc::AF_PACKET, socket_type, libc::c_int::from(protocol)) };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }

        let result = Self::configure(fd, name, override_hwaddr);
        match result {
            Ok((mtu, hwaddr)) => Ok(Self { fd, mtu, hwaddr }),
            Err(error) => {
                unsafe { libc::close(fd) };
                Err(error)
            }
        }
    }

    fn configure(
        fd: libc::c_int,
        name: &str,
        override_hwaddr: Option<[u8; 6]>,
    ) -> io::Result<(usize, [u8; 6])> {
        let mut index_request = Ifreq::new(name)?;
        ioctl(fd, libc::SIOCGIFINDEX, &mut index_request)?;
        // SIOCGIFINDEX writes an `int` into the first 4 bytes of the union.
        let ifindex = i32::from_ne_bytes(
            index_request.data[..4]
                .try_into()
                .expect("BUG: 4-byte slice fits in [u8; 4]"),
        );

        let mut mtu_request = Ifreq::new(name)?;
        ioctl(fd, libc::SIOCGIFMTU, &mut mtu_request)?;
        let ip_mtu = i32::from_ne_bytes(
            mtu_request.data[..4]
                .try_into()
                .expect("BUG: 4-byte slice fits in [u8; 4]"),
        );
        if ip_mtu <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "interface reported non-positive MTU",
            ));
        }
        let mtu = (ip_mtu as usize) + ETHERNET_HEADER_LEN;

        let hwaddr = if let Some(addr) = override_hwaddr {
            addr
        } else {
            let mut hw_request = Ifreq::new(name)?;
            ioctl(fd, libc::SIOCGIFHWADDR, &mut hw_request)?;
            // SIOCGIFHWADDR fills the union with a `struct sockaddr`, so
            // the MAC starts two bytes in, past `sa_family`.
            let mut addr = [0u8; 6];
            addr.copy_from_slice(&hw_request.data[2..8]);
            addr
        };

        let bind_addr = libc::sockaddr_ll {
            sll_family: libc::AF_PACKET as libc::c_ushort,
            sll_protocol: (libc::ETH_P_ALL as u16).to_be(),
            sll_ifindex: ifindex,
            sll_hatype: 0,
            sll_pkttype: 0,
            sll_halen: 0,
            sll_addr: [0; 8],
        };
        let result = unsafe {
            libc::bind(
                fd,
                std::ptr::addr_of!(bind_addr).cast::<libc::sockaddr>(),
                mem::size_of::<libc::sockaddr_ll>() as libc::socklen_t,
            )
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }

        if override_hwaddr.is_some() {
            enable_promisc(fd, ifindex)?;
        }

        Ok((mtu, hwaddr))
    }
}

/// The stack answers for a MAC the host kernel does not have, and the NIC
/// drops every frame addressed to it before the socket sees it unless the
/// interface is promiscuous. The kernel refcounts the membership and drops
/// it with the socket, so this never has to be undone.
fn enable_promisc(fd: libc::c_int, ifindex: libc::c_int) -> io::Result<()> {
    let request = libc::packet_mreq {
        mr_ifindex: ifindex,
        mr_type: libc::PACKET_MR_PROMISC as libc::c_ushort,
        mr_alen: 0,
        mr_address: [0; 8],
    };
    let result = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_PACKET,
            libc::PACKET_ADD_MEMBERSHIP,
            std::ptr::addr_of!(request).cast::<libc::c_void>(),
            mem::size_of::<libc::packet_mreq>() as libc::socklen_t,
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Drop for AfPacket {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

impl Read for AfPacket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = unsafe {
            libc::read(
                self.fd,
                buffer.as_mut_ptr().cast::<libc::c_void>(),
                buffer.len(),
            )
        };
        if length == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(length as usize)
    }
}

impl Write for AfPacket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let length = unsafe {
            libc::write(
                self.fd,
                buffer.as_ptr().cast::<libc::c_void>(),
                buffer.len(),
            )
        };
        if length == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(length as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
