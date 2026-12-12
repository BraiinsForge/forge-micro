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

//! Tuning for the metrics store: the labels and the TTL.
//!
//! A constant of the store is in [`Metrics`], and the line budget
//! [`METRIC_LINE_BYTES`](crate::metrics::METRIC_LINE_BYTES) is beside
//! the metric. The budget of a board, `MAX_METRICS`,
//! `METRICS_RESPONSE_BYTES` and `METRICS_CHANNEL_DEPTH`, is in the
//! `config.rs` of the board, and the doc of
//! [`MetricsStatics`](crate::metrics::MetricsStatics) says what each
//! one buys.
//!
//! A publisher with its own rate states two constants beside its push
//! site: its push interval, and its TTL as [`Metrics::ttl_of`] that
//! interval. Each has a doc comment that names the bound it keeps.

use embassy_time::Duration;

/// Metrics store settings.
pub struct Metrics;
impl Metrics {
    /// The labels that one series can carry.
    pub const MAX_LABELS: usize = 4;
    /// Pushes a series may miss in a row before it expires. Two lost
    /// samples in a row do not remove a series. A publisher with its own
    /// rate states its TTL with [`Self::ttl_of`].
    pub const TTL_INTERVALS: u32 = 3;
    /// The longest push interval of a publisher that states no TTL.
    pub const SLOWEST_PUSH_INTERVAL: Duration = Duration::from_secs(60);
    /// The TTL of a measured metric that states none.
    pub const DEFAULT_TTL: Duration = Self::ttl_of(Self::SLOWEST_PUSH_INTERVAL);

    /// The TTL of a series that is pushed once for each `interval`.
    #[must_use]
    pub const fn ttl_of(interval: Duration) -> Duration {
        Duration::from_millis(interval.as_millis() * Self::TTL_INTERVALS as u64)
    }
}
