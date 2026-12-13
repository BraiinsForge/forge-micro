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

//! The scrape service: the HTTP handler on [`Prometheus::PORT`] that
//! answers with the exposition the metrics store renders, and its mDNS
//! advertisement. It is a handler crate beside the REST API and the
//! dashboard, so the store holds no transport.
//!
//! # Listener
//!
//! The service has its own listener on [`Prometheus::PORT`], apart from
//! the port 80 listener that the dashboard and the REST API share. The
//! listener and its `_prometheus._tcp.local.` entry
//! ([`PROMETHEUS_SERVICE`]) exist only in a firmware built with the
//! `metrics` feature, as `docs/METRICS.md` describes.
//!
//! The listener closes the connection after each scrape: every response
//! carries `Connection: close`. A worker of its pool is therefore free
//! between two scrapes, where a worker of port 80 stays with one client
//! for as long as the connection is open. The capacity model of both
//! listeners is "Capacity model" in the crate docs of [`ubos_http`].
//!
//! # Endpoint
//!
//! | Method | Path       | Description                                                |
//! |--------|------------|------------------------------------------------------------|
//! | GET    | `/metrics` | Prometheus text exposition (`text/plain; version=0.0.4`)   |
//!
//! No auth, no allow-list. Any other path → `404`; any other method on
//! `/metrics` → `405 Allow: GET`.
//!
//! Each response carries `Access-Control-Allow-Origin: *`, the errors
//! included. The dashboard on port 80 reads this endpoint from another
//! origin, and the wildcard is safe on a listener with no authentication.
//!
//! # Buffer sizes
//!
//! [`Prometheus`] holds the sizes, and the rustdoc of each constant gives
//! its reason:
//!
//! | Listener | RX | TX | request-parse | per-connection |
//! |----------|----|----|---------------|----------------|
//! | :8081 [`Prometheus`] | 512 B | 4 KiB | 512 B | **5 KiB** |
//!
//! The sizes are the same on every board, and the buffers sit in main
//! SRAM. The row of port 80 is "Buffer sizes" in [`ubos_http::consts`].

#![no_std]

mod consts;
#[cfg(feature = "gzip")]
mod gzip;
mod service;

pub use consts::{PROMETHEUS_SERVICE, Prometheus};
pub use service::PrometheusMetricsService;
