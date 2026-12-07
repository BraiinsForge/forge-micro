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

#![no_std]

mod consts;
#[cfg(feature = "gzip")]
mod gzip;
mod service;

pub use consts::{PROMETHEUS_SERVICE, Prometheus};
pub use service::PrometheusMetricsService;
