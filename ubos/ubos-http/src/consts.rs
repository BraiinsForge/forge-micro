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

//! Tuning for the listener that serves the web UI and the REST API on
//! one port. Below both handler crates, because each reads `PORT`.
//!
//! # Buffer sizes
//!
//! | Listener | RX | TX | request-parse | per-connection |
//! |----------|----|----|---------------|----------------|
//! | :80 [`Http`] | 2 KiB | 2 KiB | 2 KiB | **6 KiB** |
//!
//! The sizes are the same on every board, and the buffers sit in main SRAM.
//!
//! # Single-connection transfer is window-limited by the TX buffer
//!
//! The concurrency model in the [crate docs](crate) governs how many
//! connections run at once; a separate limit governs how fast any one
//! connection moves bytes. For the dashboard payload this is the dominant
//! cost, and it is **not** the TCP initial congestion window the
//! `ubos-webui` size-budget comments invoke.
//!
//! A connection can have at most `TX_BUFFER_SIZE` unacknowledged bytes in
//! flight, because the server must retain unacked data for retransmission and
//! that data lives in the socket TX buffer. With `Http::TX_BUFFER_SIZE =
//! 2048`, at most ~2 KiB is ever outstanding, so a single connection delivers
//! about **2 KiB per round trip** regardless of how much the client will
//! accept. The ~24 KiB gzipped dashboard therefore takes roughly **12 round
//! trips**, not the one or two a 14 KiB initcwnd would imply.
//!
//! The client receive window is never the bottleneck: Windows and macOS
//! default to ~64 KiB before window scaling, and Linux autotunes from ~64 KiB
//! into the MiB range (`tcp_rmem` default 128 KiB, max 6 MiB on a current
//! laptop). All are far above the server's 2 KiB.
//!
//! Consequences:
//!
//! - **The compressed-size budget is essentially academic on a LAN.** At a
//!   sub-millisecond LAN RTT, 12 round trips is a few milliseconds. Whether the
//!   page is 14 KiB or 17 KiB changes the round-trip count by one or two, not
//!   the user-visible load time. The "first paint must fit one 14 KiB
//!   initcwnd" rationale in `ubos-webui`'s size test and `build.rs` does not
//!   describe this firmware; the real wall is 2 KiB/RTT.
//! - **Do not split assets to chase the budget.** The listener now keeps the
//!   connection alive, so a second request reuses the warm connection and
//!   costs no handshake. It still costs a round trip, and it saves a byte
//!   count that the TX buffer already makes irrelevant.
//! - **The lever for load time, if it ever matters, is `TX_BUFFER_SIZE`, not
//!   gz size.** Raising it (RAM permitting) widens the per-connection window;
//!   shrinking the payload does not change the 2 KiB/RTT ceiling. Note this
//!   trades against the concurrency footprint, since TX buffer is per worker.

use embassy_time::Duration;

use ubos_core::consts::Net;

/// Namespace of the listener limits that every board shares.
pub struct Http;
impl Http {
    /// One origin for the SPA and the JSON endpoints, so a browser sends
    /// no preflight and the firmware carries no CORS headers.
    pub const PORT: u16 = 80;
    /// Receive side: a full segment plus headers, and no larger than the
    /// Ethernet chip's own RX buffer, which cannot be drained while a
    /// flash write freezes both cores.
    pub const RX_BUFFER_SIZE: usize = 2048;
    /// The bytes one connection has in flight, since unacknowledged data
    /// stays here for a retransmission. A response therefore moves this
    /// much for each round trip, whatever window the client offers.
    pub const TX_BUFFER_SIZE: usize = 2048;
    /// One request, headers plus a small POST body.
    pub const REQUEST_BUFFER_SIZE: usize = 2048;
    /// Progress timeout. Resets on progress, so an OTA upload survives
    /// its flash-write freezes.
    pub const SOCKET_TIMEOUT: Duration = Net::SOCKET_TIMEOUT;
    /// Bound on the wait for headers. Short, so an idle kept-alive
    /// browser connection frees its pool slot.
    pub const IDLE_TIMEOUT: Duration = Duration::from_secs(3);
}
