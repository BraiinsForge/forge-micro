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
use ubos_config::{
    DefaultTuning, FileStorage, MiningBounds, MiningInfo, Runner as ConfigRunner, TunerInfo,
};
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::{Efficiency, FanPwm, Frequency, Temperature, Voltage};
use ubos_thermal::{Reading, TempSource};

use super::*;

/// The directory of the config store of one test, removed when the test
/// ends.
struct StoreDir(std::path::PathBuf);

impl StoreDir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(std::format!(
            "ubos_temperature_{}_{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos()),
        )))
    }
}

impl Drop for StoreDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The defaults of the hashboard the tests run on.
static DEFAULTS: ubos_config::HashboardDefaults = ubos_config::HashboardDefaults {
    frequency: Frequency::from_mhz(525),
    voltage: Voltage::from_mv(1400),
    efficiency: Efficiency::from_mj_per_th(
        core::num::NonZeroU32::new(40_000).expect("BUG: efficiency is zero"),
    ),
    dangerous: ubos_config::TemperatureDescriptor {
        chip: None,
        hashboard: Some(Temperature::from_celsius(83)),
    },
    cooling_target: ubos_config::PidTarget {
        source: ubos_config::Source::Hashboard,
        statistic: ubos_config::Statistic::Max,
        temp: Temperature::from_celsius(60),
    },
    min_fan_pwm: FanPwm::from_percent(20),
};

fn default_config() -> ubos_config::Config {
    ubos_config::Config::for_board(&DEFAULTS, DefaultTuning::Fixed)
}

/// The bounds of a machine that offers the fixed tuner alone.
static BOUNDS: MiningBounds = ubos_config::bounds(
    Frequency::from_mhz(400)..=Frequency::from_mhz(600),
    Voltage::from_mv(1675),
    &[TunerInfo::Fixed { name: "Fixed" }],
    None,
);

static INFO: MiningInfo = ubos_config::mining_info(
    "BM1362",
    "miniminer",
    "blue",
    4,
    &DEFAULTS,
    &BOUNDS,
    DefaultTuning::Fixed,
);

/// The real config task over an empty store, which publishes the defaults
/// on its first poll.
fn run_config<'a>(
    store: &StoreDir,
    runner: &'a mut ConfigRunner,
) -> impl Future<Output = core::convert::Infallible> + use<'a> {
    let dir = store.0.clone();
    async move { ubos_config::run(runner, FileStorage::new(dir), &DEFAULTS, &INFO, None, None).await }
}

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

/// The sample interval of [`default_config`].
fn interval() -> Duration {
    Duration::from_millis(u64::from(default_config().thermal.sample_interval_ms))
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
rusty_fork_test! {
    #[test]
    fn a_new_interval_restarts_the_sampling() {
        static SAMPLES: portable_atomic::AtomicU8 = portable_atomic::AtomicU8::new(0);
        let samples = || SAMPLES.load(portable_atomic::Ordering::SeqCst);
        let driver = MockDriver::get();
        driver.reset();
        let mut temperature_runner = Runner::take();
        let (_thermal_runner, thermal_handle) = ubos_thermal::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take();
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let source = CountedChip { thermal: thermal_handle, samples: &SAMPLES };
        let mut sampling = pin!(run(source, &mut temperature_runner, config));
        prime(&mut sampling);
        assert_eq!(samples(), 1, "the start takes a sample");
        driver.advance(interval());
        settle(&mut sampling);
        assert_eq!(samples(), 2);

        let mut doubled = default_config();
        doubled.thermal.sample_interval_ms *= 2;
        let interval = u64::from(doubled.thermal.sample_interval_ms);
        assert!(config.try_send(ubos_config::Message::Update(doubled)));
        settle(&mut config_task);
        settle(&mut sampling);
        assert_eq!(samples(), 3, "the restart takes a sample");

        driver.advance(Duration::from_millis(interval / 2));
        settle(&mut sampling);
        assert_eq!(samples(), 3, "the old interval ends no wait");
        driver.advance(Duration::from_millis(interval / 2));
        settle(&mut sampling);
        assert_eq!(samples(), 4, "the new interval does");
    }
}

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
        let (mut config_runner, config) = ubos_config::Handle::take();
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        // The first sample passes three deadlines.
        let source = SlowFirst { first: interval() * 7 / 2, samples: &SAMPLES };
        let mut sampling = pin!(run(source, &mut temperature_runner, config));
        prime(&mut sampling);
        driver.advance(interval() * 7 / 2);
        settle(&mut sampling);
        assert_eq!(samples(), 1, "no missed deadline takes a sample");
        driver.advance(interval());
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
        let (mut config_runner, config) = ubos_config::Handle::take();
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let source = CountedChip { thermal: thermal_handle, samples: &SAMPLES };
        let mut sampling = pin!(run(source, &mut temperature_runner, config));
        prime(&mut sampling);
        // Nothing polls the task while three of its deadlines pass.
        driver.advance(interval() * 7 / 2);
        settle(&mut sampling);
        assert_eq!(samples(), 2, "no missed deadline takes a sample");
        driver.advance(interval());
        settle(&mut sampling);
        assert_eq!(samples(), 3, "the next sample is one interval later");
    }
}
