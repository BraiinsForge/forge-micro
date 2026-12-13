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

//! The sources of temperature readings and the task that samples them.
//!
//! A source implements [`ReadingSource`]: one [`sample`](ReadingSource::sample)
//! reads once and submits every reading it took through the handle of
//! `ubos-thermal`, and a
//! read that fails submits nothing. The task of [`run`] samples the source
//! at its start and on each [`SAMPLE_INTERVAL`], whatever the state of
//! the hashboard rail. This crate decides nothing about a reading, so a
//! board with nothing to measure submits nothing.

use embassy_time::{Instant, Timer};
use ubos_core::take_once::TakeOnce;
use ubos_logging::warn;
use ubos_thermal::SAMPLE_INTERVAL;

#[cfg(test)]
#[path = "tests/source.rs"]
mod tests;

/// Something that takes temperature readings. The implementor bounds its
/// own wait, because nothing else ends a read that never answers, and the
/// sources after it would never be sampled.
#[allow(async_fn_in_trait)]
pub trait ReadingSource {
    /// Read once and submit each reading to the handle of `ubos-thermal`. A
    /// read that fails submits nothing.
    async fn sample(&mut self);
}

/// A pair of sources is a source. It samples the first and then the
/// second, so a board names first the source that the stop needs.
impl<A: ReadingSource, B: ReadingSource> ReadingSource for (A, B) {
    async fn sample(&mut self) {
        self.0.sample().await;
        self.1.sample().await;
    }
}

static TAKEN: TakeOnce = TakeOnce::new("temperature");

/// The right to run the task that samples the sources.
///
/// It is not `Copy`, so a firmware that gives it to one task cannot give
/// it to a second.
pub struct Runner(());

impl Runner {
    /// The firmware's one runner of the sampling task. A second call
    /// panics.
    #[must_use]
    #[track_caller]
    pub fn take() -> Self {
        TAKEN.take();
        Self(())
    }
}

/// Sample `source` at the start and on each [`SAMPLE_INTERVAL`], and never
/// return. `_runner` is borrowed mutably, so one runner runs one task at a
/// time.
pub async fn run<S: ReadingSource>(mut source: S, _runner: &mut Runner) -> ! {
    let mut deadline = Instant::now() + SAMPLE_INTERVAL;
    loop {
        source.sample().await;
        // A slow sample or a late wake leaves the deadline behind, and the
        // next sample waits a whole interval and does not run at once to
        // catch up.
        let now = Instant::now();
        if deadline <= now {
            warn!(
                "temperature: sample ended {} ms after the next was due",
                (now - deadline).as_millis()
            );
            deadline = now + SAMPLE_INTERVAL;
        }
        Timer::at(deadline).await;
        deadline += SAMPLE_INTERVAL;
    }
}

/// Task shell around [`run`], over the one source type that holds every
/// sensor of the board.
#[macro_export]
macro_rules! temperature_task {
    ($source:ty) => {
        #[embassy_executor::task]
        async fn temperature_task(source: $source, mut runner: ubos_temperature::Runner) -> ! {
            ubos_temperature::run(source, &mut runner).await
        }
    };
}
