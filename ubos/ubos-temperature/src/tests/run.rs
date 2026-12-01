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

//! The sampling task, driven against `embassy_time::MockDriver` the same
//! way `ubos-cooling`'s `run_cooling` tests drive that loop.
//!
//! The task never returns, so it is polled manually rather than run
//! under an executor, and each phase polls it until it parks.

use core::future::Future;
use core::pin::{Pin, pin};
use core::task::{Context, Waker};

use embassy_time::{Duration, MockDriver};
use rusty_fork::rusty_fork_test;
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::Temperature;
use ubos_thermal::{Reading, SAMPLE_INTERVAL, TempSource};

use super::*;

/// Polls per phase. One tick's chain of awaits is a handful of polls, so
/// this covers it with room to spare.
const POLL_BUDGET: usize = 16;

/// Poll `task` far enough for the awaits one phase triggers to settle.
fn settle<F: Future>(task: &mut Pin<&mut F>) {
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..POLL_BUDGET {
        let _ = task.as_mut().poll(&mut cx);
    }
}

/// Poll `task` to its first park, with no clock advance.
fn prime<F: Future>(task: &mut Pin<&mut F>) {
    settle(task);
}

fn chip_reading(celsius: i32) -> Reading {
    Reading {
        source: TempSource::chip(HashboardIndex(0), ChipAddress::One(0)),
        value: Temperature::from_celsius(celsius),
    }
}

/// A source that counts its samples and submits one chip reading of 70 °C
/// on each.
struct CountedChip {
    thermal: ubos_thermal::Handle,
    samples: &'static portable_atomic::AtomicU8,
}

impl ReadingSource for CountedChip {
    async fn sample(&mut self) {
        self.samples.fetch_add(1, portable_atomic::Ordering::SeqCst);
        self.thermal.submit(chip_reading(70));
    }
}

// Each test takes the one thermal handle of the process, so each runs in
// a process of its own.
/// A source that counts its samples and takes `first` for the first of
/// them.
struct SlowFirst {
    first: Duration,
    samples: &'static portable_atomic::AtomicU8,
}

impl ReadingSource for SlowFirst {
    async fn sample(&mut self) {
        if self.samples.fetch_add(1, portable_atomic::Ordering::SeqCst) == 0 {
            embassy_time::Timer::after(self.first).await;
        }
    }
}

rusty_fork_test! {
    #[test]
    fn a_sample_that_overran_its_interval_is_followed_by_one_sample_an_interval_later() {
        static SAMPLES: portable_atomic::AtomicU8 = portable_atomic::AtomicU8::new(0);
        let samples = || SAMPLES.load(portable_atomic::Ordering::SeqCst);
        let driver = MockDriver::get();
        driver.reset();
        let mut temperature_runner = Runner::take();
        // The first sample passes three deadlines.
        let source = SlowFirst { first: SAMPLE_INTERVAL * 7 / 2, samples: &SAMPLES };
        let mut sampling = pin!(run(source, &mut temperature_runner));
        prime(&mut sampling);
        driver.advance(SAMPLE_INTERVAL * 7 / 2);
        settle(&mut sampling);
        assert_eq!(samples(), 1, "no missed deadline takes a sample");
        driver.advance(SAMPLE_INTERVAL);
        settle(&mut sampling);
        assert_eq!(samples(), 2, "the next sample is one interval later");
    }

    #[test]
    fn a_late_wake_is_followed_by_one_sample_an_interval_later() {
        static SAMPLES: portable_atomic::AtomicU8 = portable_atomic::AtomicU8::new(0);
        let samples = || SAMPLES.load(portable_atomic::Ordering::SeqCst);
        let driver = MockDriver::get();
        driver.reset();
        let mut temperature_runner = Runner::take();
        let (_thermal_runner, thermal_handle) = ubos_thermal::Handle::take();
        let source = CountedChip { thermal: thermal_handle, samples: &SAMPLES };
        let mut sampling = pin!(run(source, &mut temperature_runner));
        prime(&mut sampling);
        // Nothing polls the task while three of its deadlines pass.
        driver.advance(SAMPLE_INTERVAL * 7 / 2);
        settle(&mut sampling);
        assert_eq!(samples(), 2, "no missed deadline takes a sample");
        driver.advance(SAMPLE_INTERVAL);
        settle(&mut sampling);
        assert_eq!(samples(), 3, "the next sample is one interval later");
    }
}
