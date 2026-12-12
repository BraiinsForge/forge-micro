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

//! The expiry of a metric: when it was pushed, how long it stays in the
//! exposition, and whether its line carries that time. A constant has no
//! expiry, so a metric holds an `Option<Expiry>` and the kinds cannot
//! mix.
//!
//! # When a series leaves
//!
//! A series leaves the exposition when its publisher stops pushing it.
//! The render hides a series when the age of its sample is more than
//! its TTL, and the age is the monotonic time now minus the time of the
//! sample. The expiry therefore works before the first NTP sync.
//!
//! The map keeps a hidden entry until a push finds the map full. That
//! push removes every expired entry first.
//!
//! A measurement and a state each have a TTL, and both free their slot
//! this way. A constant has none: it never expires. A metric that
//! states no TTL takes
//! [`Metrics::DEFAULT_TTL`](crate::consts::Metrics::DEFAULT_TTL).
//!
//! # What the TTL does for a scraper
//!
//! Prometheus does not mark a sample stale when it has an explicit
//! timestamp and then disappears: the series stays visible until five
//! minutes after its last timestamp, and a TTL below five minutes does
//! not shorten that. The TTL matters for a series before the first NTP
//! sync, for a reader that is not Prometheus, and for the size of the
//! exposition.

use core::num::NonZeroU32;

use embassy_time::Duration;

#[cfg(test)]
#[path = "tests/freshness.rs"]
mod tests;

const MILLIS_PER_SECOND: u64 = 1_000;

/// The time of a push in monotonic milliseconds, the seconds it stays
/// valid, and whether the line carries the time. The render reads it to
/// omit a series whose publisher stopped pushing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Expiry {
    at_ms: u64,
    ttl_secs: NonZeroU32,
    stamped: bool,
}

/// Each slot of the map and of the channel holds an `Option<Expiry>`, so
/// its size is a RAM cost that a board pays many times over.
const _: () = assert!(
    size_of::<Option<Expiry>>() == 16,
    "Option<Expiry> no longer fits 16 bytes"
);

impl Expiry {
    /// An expiry for a measurement taken at `at_ms`, whose line carries
    /// that time. The TTL rounds up to whole seconds and is held between
    /// one second and `u32::MAX` seconds, so the zero value is never
    /// stored.
    pub(crate) fn new(at_ms: u64, ttl: Duration) -> Self {
        let secs = ttl.as_millis().div_ceil(MILLIS_PER_SECOND);
        let secs = u32::try_from(secs).unwrap_or(u32::MAX);
        Self {
            at_ms,
            ttl_secs: NonZeroU32::new(secs).unwrap_or(NonZeroU32::MIN),
            stamped: true,
        }
    }

    /// An expiry for a state pushed at `at_ms`, whose line carries no
    /// time. The scraper then stamps each sample and marks the series
    /// stale once it leaves the exposition.
    pub(crate) fn unstamped(at_ms: u64, ttl: Duration) -> Self {
        Self {
            stamped: false,
            ..Self::new(at_ms, ttl)
        }
    }

    /// Whether the measurement is older than its TTL at `now_ms`. The age
    /// saturates at zero, so a measurement stored after the clock was read
    /// is not expired.
    // Only the store reads this, and a build without it has no reader.
    #[cfg_attr(not(feature = "metrics"), allow(dead_code))]
    pub(crate) fn is_expired(self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.at_ms) > u64::from(self.ttl_secs.get()) * MILLIS_PER_SECOND
    }

    /// The time the line carries in monotonic milliseconds, or `None` for
    /// a state.
    // Only the store reads this, and a build without it has no reader.
    #[cfg_attr(not(feature = "metrics"), allow(dead_code))]
    pub(crate) fn stamp_ms(self) -> Option<u64> {
        self.stamped.then_some(self.at_ms)
    }

    /// The seconds the measurement stays valid.
    #[cfg(test)]
    pub(crate) fn ttl_secs(self) -> NonZeroU32 {
        self.ttl_secs
    }
}
