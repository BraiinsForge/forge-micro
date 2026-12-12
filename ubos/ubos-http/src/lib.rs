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

//! The HTTP transport: the edge-http accept loop, the two-handler
//! router, response helpers and the `BufferWriter` adapter. See `serve`.
//!
//! This crate holds the accept loop that its consumers serve on.
//! `ubos-webui` and `ubos-api` share one listener on port 80 behind
//! [`PrefixRouter`].
//!
//! The firmware HTTP servers serve several connections at once through a
//! fixed pool of accept-loop workers, sized per board. This crate doc
//! records the shipped design and how to reason about the viable client
//! count. Why the pool cannot simply be cranked up is in [`serve`], and
//! the rate of one connection is in [`consts`]. The numbers measured on
//! hardware and the method that measures them are in "HTTP listener load
//! test" in `docs/TESTING.md`.
//!
//! # Current design
//!
//! The rustdoc of each crate holds the design. This table names the item
//! that owns each fact.
//!
//! | Fact | Item |
//! |------|------|
//! | The accept loop of one worker, and how a connection ends | [`serve`] |
//! | One task for each worker, and the buffers of a pool | [`http_worker_task!`] and [`serve_http_pool!`] |
//! | The two timeouts and the buffer sizes of port 80 | [`consts::Http`] |
//! | The request count of a pool, exported as `http_requests{port}` | [`RequestCounter`] |
//! | The router that joins the two handlers of port 80 | [`PrefixRouter`] |
//! | The allow-list, the authentication and the CSRF step | `ubos_auth::gate` |
//! | The pool depths of a board | `HttpPoolSizes`, in `ubos/ubos-machine/src/control_board.rs` |
//!
//! Two properties of that design decide the capacity:
//!
//! - **The port 80 listener keeps a connection alive.** A worker stays with
//!   one client for as long as the page is open.
//! - **Each of the two waits has its own bound.** A worker waits
//!   [`consts::Http::IDLE_TIMEOUT`] (3 s) for a request on an open
//!   connection, so an abandoned browser frees its worker after 3 s.
//!   [`consts::Http::SOCKET_TIMEOUT`] (10 s) bounds the progress inside one
//!   exchange, so an upload continues for as long as bytes arrive.
//!
//! # Capacity model
//!
//! A connection that stays open holds its worker. The SPA polls every 2 s,
//! so a browser holds one worker for as long as the page is open. The pool
//! depth is therefore the ceiling on **simultaneous connections**, not on
//! clients.
//!
//! A client is not one connection. A browser opens a second one for the
//! burst at page load. It is only a second one, because the `build.rs` of
//! `ubos-webui` puts the CSS and the JS inside the gzipped HTML, so a page
//! load is `/` and one logo and nothing more. Count two connections for
//! each browser and one for each machine client. Safari on the Forge brand
//! is the exception. It can also ask for `/favicon.ico`, because it does not
//! show the SVG tab icon that the page carries.
//!
//! `StackResources<N>` must cover the continuously held sockets plus the
//! `TIME_WAIT` backlog. The client is now the active closer, so the client
//! holds the `TIME_WAIT` and the board holds fewer of them than it did before
//! the merge.

#![no_std]

// The host test binary links std for the `rusty-fork` macro, and the
// mock socket keeps its request and response in vectors.
#[cfg(any(test, feature = "mock"))]
extern crate std;

pub mod buffer;
pub mod consts;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
pub mod request;
pub mod requests;
pub mod response;
pub mod router;
pub mod serve;
pub mod status;

pub use buffer::BufferWriter;
pub use core::net::IpAddr;
pub use edge_http::Method;
// Named through `$crate::` by the pool macros, so a board that expands
// them declares none of these dependencies itself.
pub use edge_nal_embassy::{Tcp, TcpAccept, TcpBuffers};
#[doc(no_inline)]
pub use embassy_time::Duration;
pub use request::{RequestParts, extract_request_parts};
pub use requests::RequestCounter;
pub use response::{
    CONTENT_LENGTH_DECIMAL_DIGITS, MAX_EXTRA_STATUS_HEADERS, MAX_RESPONSE_HEADERS,
    format_content_length, read_body, start_response, write_json_response, write_message,
    write_response, write_status_only,
};
pub use router::PrefixRouter;
pub use serve::{Service, bind_tcp, serve_worker, split_work_buffer};
#[doc(no_inline)]
pub use static_cell::{ConstStaticCell, StaticCell};
pub use status::{Status, StatusMessage};
