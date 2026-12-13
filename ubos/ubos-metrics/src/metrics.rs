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

//! The metric a task pushes, its labels and the line budget of one
//! series. The store that receives a push is re-exported from here, so a
//! caller names one module.
//!
//! # The push
//!
//! Any async context builds a [`Metric`] with the `metric!` macro and
//! pushes it into the channel of the board. [`Metric::push`] waits while
//! the channel is full. [`Metric::try_push`] drops the metric instead
//! and adds one to the count that [`dropped`] reads.
//!
//! The kind of the metric selects the call:
//!
//! - A sample uses [`Metric::try_push`], so a task that pushes a sample
//!   never waits for the ingest task. The next push replaces a dropped
//!   sample.
//! - A constant uses [`Metric::push`]. A constant never expires and no
//!   ticker pushes it again, so a dropped constant stays lost.
//! - A constant that a ticker also sends can use [`Metric::try_push`],
//!   because the next interval sends it again. The doc of
//!   [`Metric::constant`] says the same of a count.
//!
//! A loop that pushes more than one series for each chain calls
//! [`yield_to_ingest`] after each chain, for the reason its doc gives. A
//! publisher that yields can run again before the ingest task, so the
//! channel holds up to two chains of each publisher at once.
//!
//! # The three kinds
//!
//! | Kind | Timestamp | TTL | Use |
//! |------|-----------|-----|-----|
//! | measurement, [`Metric::ttl`] or the default | yes | interval times 3 | a value that was sampled at a known time |
//! | state, [`Metric::state`] | no | interval times 3 | a state that changes too fast for a push on each change |
//! | constant, [`Metric::constant`] | no | none | a value that its owner pushes on each change, or a fact that does not change |
//!
//! Every push of a measurement is one sample of one value, and it
//! carries the time of the push. A sample says nothing about the value
//! between two pushes, so a measured series is no state. A driver pushes
//! each reading when it takes the reading, and the TTL ends the series
//! of a chip that stops.
//!
//! A state is exported by its owner on the ticker of the owner, with
//! [`Metrics::ttl_of`] the push interval as its TTL. The scraper stamps
//! each sample and marks the series stale when it leaves the exposition,
//! and the TTL frees the slot in the store when the owner stops.
//!
//! A constant stays in the store with its last value, so a series that
//! its owner pushes on each change does not expire between two changes.
//!
//! How a series expires is the module doc of `freshness.rs`, and how a
//! line gets its timestamp is the module doc of `render.rs`.

use core::fmt::Write as _;

use embassy_time::{Duration, Instant};
#[cfg(feature = "metrics")]
use portable_atomic::Ordering;

use crate::consts::Metrics;
use crate::freshness::Expiry;
use crate::name::{Name, Unit};
#[cfg(feature = "metrics")]
use crate::store::{DROPPED, sender};
use crate::value::Value;

#[cfg(feature = "metrics")]
pub use crate::render::Exposition;
#[cfg(feature = "metrics")]
pub use crate::store::{MetricsStatics, run_ingest};

/// Bytes a series key may take, the name with its labels expanded. The
/// store asserts it against the longest key any metric renders, and each
/// byte costs one byte per map slot, so a board pays it `MAX_METRICS`
/// times over.
///
/// The budget is beside the metric because a board sizes its render
/// buffer from it in every build, and the store is absent from some.
pub(crate) const KEY_CAPACITY: usize = 80;

/// Characters of the widest number a line carries, the digits of
/// `u64::MAX`. The text of every [`Value`] fits it, and a test of the
/// value holds that.
pub(crate) const MAX_INTEGER_CHARS: usize = u64::MAX.ilog10() as usize + 1;

/// Bytes the longest series line takes in a scrape: the key, a space, the
/// value, a space, the millisecond timestamp, and the newline. A
/// board sizes its render buffer as this times its series cap, so the
/// buffer holds a full map.
pub const METRIC_LINE_BYTES: usize =
    KEY_CAPACITY + 1 + MAX_INTEGER_CHARS + 1 + MAX_INTEGER_CHARS + 1;

/// Bytes the text of one label value may take. The longest value a push
/// site writes is a short word or an index, and each byte costs one byte
/// for every label of every queued metric.
const LABEL_VALUE_CAPACITY: usize = 24;

// Only the store reads a label, and a build without it has no reader.
#[cfg_attr(not(feature = "metrics"), allow(dead_code))]
pub(crate) struct Label {
    pub(crate) name: &'static str,
    pub(crate) value: heapless::String<LABEL_VALUE_CAPACITY>,
}

/// Fixed-capacity label vector carried by a [`Metric`].
type Labels = heapless::Vec<Label, { Metrics::MAX_LABELS }>;

/// A single metric observation to push into the exposition channel.
///
/// Fields are private; construct through the `metric!` macro, which
/// checks the name and stamps the metric with the current monotonic
/// time, add each label with [`Metric::label`], and push it with
/// [`Metric::push`] or [`Metric::try_push`].
///
/// A measured metric stores the time of its measurement in **monotonic
/// milliseconds since boot** (`embassy_time::Instant::now().as_millis()`)
/// and a TTL. The exposition path adds the NTP epoch offset at scrape
/// time to render an absolute Unix-epoch timestamp. A state has a TTL
/// and renders with no timestamp. A constant has neither.
pub struct Metric {
    name: &'static str,
    labels: Labels,
    value: Value,
    expiry: Option<Expiry>,
}

/// How many pushes [`Metric::try_push`] has dropped since boot. It is
/// always 0 in a build without the `metrics` feature, which has no
/// channel to fill.
#[must_use]
pub fn dropped() -> u32 {
    #[cfg(feature = "metrics")]
    return DROPPED.load(Ordering::Relaxed);
    #[cfg(not(feature = "metrics"))]
    0
}

/// Whether the board installed the channel, so that a push reaches the
/// store. It is always false in a build without the `metrics` feature.
/// A caller that records before the install asks first, because a push
/// without a channel counts in [`dropped`].
#[must_use]
pub fn installed() -> bool {
    #[cfg(feature = "metrics")]
    return sender().is_some();
    #[cfg(not(feature = "metrics"))]
    false
}

/// Let the ingest task take what the channel holds. [`Metric::try_push`]
/// does not yield, so a loop that pushes one burst of series after
/// another calls this between the bursts, or the channel has to hold
/// them all.
// The function stays `async` in a build without the feature, where it
// awaits nothing, so that no push site depends on the feature.
#[allow(clippy::unused_async)]
pub async fn yield_to_ingest() {
    #[cfg(feature = "metrics")]
    embassy_futures::yield_now().await;
}

impl Metric {
    /// Build a metric with no labels under a checked name, stamped with
    /// the current monotonic time.
    ///
    /// Push sites reach it through the `metric!` macro, which builds the
    /// name in a `const` context so that the check runs in the build.
    #[must_use]
    pub fn new<U: Unit>(name: Name<U>, value: U) -> Self {
        Self::stamped(name.as_str(), value.into())
    }

    /// Build a constant with no labels under a checked name. It reads no
    /// clock, so a caller in an interrupt handler or in a host test needs
    /// no time driver. Push sites reach it through the `constant` arm of
    /// the `metric!` macro.
    #[must_use]
    pub fn constant_of<U: Unit>(name: Name<U>, value: U) -> Self {
        Self {
            name: name.as_str(),
            labels: Labels::new(),
            value: value.into(),
            expiry: None,
        }
    }

    /// Add the label `name` with the text of `value`.
    ///
    /// The store sorts the labels of a series, so the order of the calls
    /// does not change the series. Only the label capacity makes it
    /// matter, because the labels beyond it are dropped, the last first.
    /// A value that does not fit the capacity of a label value is not
    /// stored: the label keeps the pieces of the text that fitted, and a
    /// single text that is too long leaves it empty.
    #[must_use]
    pub fn label(mut self, name: &'static str, value: impl core::fmt::Display) -> Self {
        self.push_label(name, &value);
        self
    }

    /// Write `value` into a new label `name`. The value is a trait object
    /// so that the code is compiled once and not once for each type a
    /// push site labels with.
    fn push_label(&mut self, name: &'static str, value: &dyn core::fmt::Display) {
        let mut text = heapless::String::new();
        let _ = write!(text, "{value}");
        let _ = self.labels.push(Label { name, value: text });
    }

    /// Build a metric from a value that is already converted, stamped with
    /// the current monotonic time. The public constructor ends here, so
    /// the code is compiled once and not once for each unit pushed.
    fn stamped(name: &'static str, value: Value) -> Self {
        Self {
            name,
            labels: Labels::new(),
            value,
            expiry: Some(Expiry::new(
                Instant::now().as_millis(),
                Metrics::DEFAULT_TTL,
            )),
        }
    }

    /// Make the metric a measurement that expires `ttl` after now, rounded
    /// up to whole seconds. A publisher gives [`Metrics::ttl_of`] its push
    /// interval, so a series that stops leaves the exposition. The last
    /// of [`Metric::ttl`], [`Metric::state`] and [`Metric::constant`]
    /// wins.
    #[must_use]
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.expiry = Some(Expiry::new(Instant::now().as_millis(), ttl));
        self
    }

    /// Make the metric a state that expires `ttl` after now and renders
    /// with no timestamp. A publisher exports the state it owns on its own
    /// ticker and states the TTL as for [`Metric::ttl`]. The scraper
    /// stamps each sample, so a series that leaves the exposition is
    /// marked stale at once. The last of [`Metric::ttl`],
    /// [`Metric::state`] and [`Metric::constant`] wins.
    #[must_use]
    pub fn state(mut self, ttl: Duration) -> Self {
        self.expiry = Some(Expiry::unstamped(Instant::now().as_millis(), ttl));
        self
    }

    /// Make the metric a constant: it never expires and renders with no
    /// timestamp. Push it with [`Metric::push`], so it is never lost. A
    /// count can use [`Metric::try_push`], because its next push carries
    /// the full count. The last of [`Metric::ttl`], [`Metric::state`]
    /// and [`Metric::constant`] wins.
    #[must_use]
    pub fn constant(mut self) -> Self {
        self.expiry = None;
        self
    }

    /// Awaits while the channel is full. A build without the `metrics`
    /// feature has no channel, so the metric is dropped and the call
    /// returns at once.
    // The function stays `async` in a build without the feature, where it
    // awaits nothing, so that no push site depends on the feature.
    #[allow(clippy::unused_async)]
    pub async fn push(self) {
        #[cfg(feature = "metrics")]
        match sender() {
            Some(sender) => sender.send(self).await,
            None => {
                DROPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Drops the metric when the channel is full and counts the drop in
    /// [`dropped`], for a caller that must keep making progress while the
    /// ingest task cannot run. A ticker replaces a dropped sample with
    /// the next one. A driver that pushes a reading when it takes it
    /// keeps the older value until the next reading. A build without the
    /// `metrics` feature has no channel and drops every metric without a
    /// count.
    pub fn try_push(self) {
        #[cfg(feature = "metrics")]
        if sender().is_none_or(|sender| sender.try_send(self).is_err()) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The metric name without its labels, as the exposition prints it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The value as it was at the push.
    #[must_use]
    pub fn value(&self) -> Value {
        self.value
    }

    /// When the metric was measured and how long it stays valid, or
    /// `None` for a constant.
    // Only the store reads this, and a build without it has no reader.
    #[cfg_attr(not(feature = "metrics"), allow(dead_code))]
    pub(crate) fn expiry(&self) -> Option<Expiry> {
        self.expiry
    }

    #[must_use]
    // Only the store reads this, and a build without it has no reader.
    #[cfg_attr(not(feature = "metrics"), allow(dead_code))]
    pub(crate) fn labels(&self) -> &[Label] {
        &self.labels
    }
}
