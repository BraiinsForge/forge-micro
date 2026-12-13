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

//! The tuning of the scrape listener and its mDNS advertisement.

use embassy_time::Duration;
use ubos_core::consts::Net;

/// Tuning for the Prometheus listener on port 8081.
pub struct Prometheus;
impl Prometheus {
    /// The TCP port of the scrape listener.
    pub const PORT: u16 = 8081;
    /// Receive side of the scrape socket; a Prometheus 3.x request is
    /// about 390 bytes.
    pub const RX_BUFFER_SIZE: usize = 512;
    /// Send side, the large direction on this socket. The plain scrape
    /// of a board with many chips gains rate up to this size and none
    /// above it.
    pub const TX_BUFFER_SIZE: usize = 4096;
    /// Buffer for one scraper request, which `edge-http` must hold whole.
    /// A Prometheus 3.x scrape carries a 240-byte Accept header, about
    /// 390 bytes in all, and a request that does not fit is dropped with
    /// no response. 1024 overflows the rp2040.
    pub const REQUEST_BUFFER_SIZE: usize = 512;
    /// Per-socket progress timeout.
    pub const SOCKET_TIMEOUT: Duration = Net::SOCKET_TIMEOUT;
    /// Bound on the wait for the request headers. Declared because the
    /// listener macros read one constants type; a scrape never reaches it.
    pub const IDLE_TIMEOUT: Duration = Net::SOCKET_TIMEOUT;
}

ubos_mdns::declare_service!(
    /// The scrape listener, advertised as `_prometheus` with the path a
    /// scraper reads.
    pub PROMETHEUS_SERVICE = ubos_mdns::ServiceEntry {
        service: "_prometheus",
        port: Prometheus::PORT,
        txt_keys: &["path"],
        txt_values: &["/metrics"],
    }
);
