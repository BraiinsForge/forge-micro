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
