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

//! Integration tests for [`Thermal::run`], driven against
//! `embassy_time::MockDriver` the same way `ubos-cooling`'s `run_cooling`
//! tests drive that loop.
//!
//! [`Thermal::run`] never returns, so it is polled manually rather than
//! run under an executor: each phase moves the mock clock by one tick, then
//! polls the task until it parks, so the chain of awaits one tick
//! triggers has settled before the published values are asserted.

// The crate is `#![no_std]`; the host test binary links std for the
// sensor script queue.
extern crate std;

use core::future::Future;
use core::pin::{Pin, pin};
use core::task::{Context, Waker};

use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use ubos_config::{
    DefaultTuning, FileStorage, MiningBounds, MiningInfo, Runner as ConfigRunner, ThermalInfo,
    TunerInfo,
};
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::{Frequency, Temperature, Voltage};

use super::{Reading, SAMPLE_INTERVAL, TempSource, Thermal};
use crate::danger::DANGER_READINGS;
use crate::handle::{INPUT_DEPTH, input_len};
use crate::test_support::{DEFAULTS, clock, default_config};

/// The directory of the config store of one test, removed when the test
/// ends.
struct StoreDir(std::path::PathBuf);

impl StoreDir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(std::format!(
            "ubos_thermal_{}_{:x}",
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

/// The bounds of a machine that offers the fixed tuner alone.
static BOUNDS: MiningBounds = ubos_config::bounds(
    Frequency::from_mhz(400)..=Frequency::from_mhz(600),
    Voltage::from_mv(0)..=Voltage::from_mv(1675),
    &[TunerInfo::Fixed { name: "Fixed" }],
    None,
);

/// The mining metadata the config task runs on. The defaults it publishes
/// are those of [`default_config`].
static INFO: MiningInfo = ubos_config::mining_info(
    "BM1362",
    "miniminer",
    "blue",
    4,
    &DEFAULTS,
    &BOUNDS,
    DefaultTuning::Fixed,
);

/// The thermal info of a machine that reads both kinds of temperature.
static THERMAL_INFO: ThermalInfo = ubos_config::thermal_info(true, true);

/// The real config task over an empty store, which publishes the defaults
/// on its first poll. `Thermal::run` waits for that publish before it
/// reads its config.
fn run_config<'a>(
    store: &StoreDir,
    runner: &'a mut ConfigRunner,
) -> impl Future<Output = core::convert::Infallible> + use<'a> {
    let dir = store.0.clone();
    async move {
        ubos_config::run(
            runner,
            FileStorage::new(dir),
            &DEFAULTS,
            &THERMAL_INFO,
            None,
            None,
        )
        .await
    }
}

/// Polls per phase. One tick's chain of awaits is a handful of polls, so
/// this covers it with room to spare. Polling a task that has already
/// parked returns `Pending` and changes nothing, so a fixed count needs
/// no test for whether the task is still making progress.
const POLL_BUDGET: usize = 16;

/// Poll `thermal` far enough for the awaits one phase triggers to settle.
fn settle<F: Future>(thermal: &mut Pin<&mut F>) {
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..POLL_BUDGET {
        let _ = thermal.as_mut().poll(&mut cx);
    }
}

/// Poll `thermal` far enough to take a backlog of twice the depth of the
/// input channel. An input costs at most a poll, and one that waited on
/// the full channel costs a second.
fn settle_backlog<F: Future>(thermal: &mut Pin<&mut F>) {
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..4 * INPUT_DEPTH {
        let _ = thermal.as_mut().poll(&mut cx);
    }
}

/// Poll `task` to its first park, with no clock advance.
fn prime<F: Future>(task: &mut Pin<&mut F>) {
    settle(task);
}

/// Let one tick of `thermal` pass on the mock clock and poll it until
/// the awaits that the tick triggers have settled.
fn tick<F: Future>(thermal: &mut Pin<&mut F>) {
    // The loop takes what was submitted before the tick is due.
    settle(thermal);
    MockDriver::get().advance(SAMPLE_INTERVAL);
    settle(thermal);
}

/// Submit `reading` as many times as set the flag when it is at its
/// limit.
fn submit_dangerous(handle: crate::Handle, reading: Reading) {
    for _ in 0..DANGER_READINGS {
        handle.submit(reading);
    }
}

fn die_reading(chain: HashboardIndex, chip: u8, celsius: i32) -> Reading {
    Reading {
        source: TempSource::chip(chain, ChipAddress::One(chip)),
        value: Temperature::from_celsius(celsius),
    }
}

/// Series slots, bytes of the exposition and pushes between two polls of
/// the ingest task, which hold what two ticks of the loop push.
static METRICS_STATICS: ubos_metrics::metrics::MetricsStatics<64, 4096, 64> =
    ubos_metrics::metrics::MetricsStatics::new();

fn chip_reading(celsius: i32) -> Reading {
    die_reading(HashboardIndex(0), 0, celsius)
}

fn ambient_reading(celsius: i32) -> Reading {
    Reading {
        source: TempSource::Ambient,
        value: Temperature::from_celsius(celsius),
    }
}

rusty_fork_test! {
    #[test]
    fn a_backlog_of_readings_is_taken_between_two_ticks() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        for _ in 0..32 {
            thermal_handle.submit(ambient_reading(25));
        }
        settle_backlog(&mut thermal);
        // One settle is shorter than the backlog, so the end of the
        // sample is reached only when nothing is left queued before it.
        tick(&mut thermal);
        assert_eq!(thermal_handle.ambient(), Some(Temperature::from_celsius(25)));
    }

    #[test]
    fn a_tick_pushes_the_range_of_each_kind_with_a_reading() {
        let _clock = clock();
        MockDriver::get().reset();
        METRICS_STATICS.install();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(die_reading(HashboardIndex(0), 0, 60));
        thermal_handle.submit(die_reading(HashboardIndex(0), 1, 80));
        thermal_handle.submit(Reading {
            source: TempSource::hashboard(HashboardIndex(0), 0x48),
            value: Temperature::from_celsius(50),
        });
        tick(&mut thermal);
        let mut ingest = pin!(ubos_metrics::metrics::run_ingest(&METRICS_STATICS));
        settle(&mut ingest);

        // An epoch offset of 0 is a clock that is not set, so a line ends
        // with its value.
        let exposition = embassy_futures::block_on(METRICS_STATICS.render(0));
        let text = core::str::from_utf8(exposition.as_bytes()).expect("the exposition is text");
        for (source, stat, celsius) in [
            ("chip", "min", 60),
            ("chip", "mean", 70),
            ("chip", "max", 80),
            ("hashboard", "min", 50),
            ("hashboard", "mean", 50),
            ("hashboard", "max", 50),
        ] {
            let line = std::format!(
                "source_temperature_celsius{{source=\"{source}\",stat=\"{stat}\"}} {celsius}.000"
            );
            assert!(text.lines().any(|found| found == line), "no {line} in:\n{text}");
        }
    }

    #[test]
    fn a_submitted_reading_reaches_the_watches_on_the_tick() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        assert_eq!(thermal_handle.control_temperature(), None);
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(chip_reading(70));
        tick(&mut thermal);
        let seventy = Temperature::from_celsius(70);
        let sample = thermal_handle.filtered();
        assert_eq!(
            sample.and_then(|sample| sample.chip).map(|chip| chip.max),
            Some(seventy)
        );
        // The default target follows the hashboard, which read nothing.
        let mut control = thermal_handle.subscribe_control_temperature();
        assert_eq!(control.try_get().map(|control| control.temp), Some(None));
        assert_eq!(thermal_handle.control_temperature(), None);
        assert_eq!(thermal_handle.ambient(), None);
    }

    #[test]
    fn the_ambient_reading_reaches_its_watch_on_the_tick() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        assert_eq!(thermal_handle.ambient(), None);
        thermal_handle.submit(ambient_reading(25));
        tick(&mut thermal);
        assert_eq!(thermal_handle.ambient(), Some(Temperature::from_celsius(25)));
    }

    #[test]
    fn a_reading_stays_for_its_tick_and_the_two_after() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let hashboard = || {
            let sample = thermal_handle.filtered()?;
            Some(sample.hashboard?.max)
        };
        thermal_handle.submit(hashboard_reading(70));
        tick(&mut thermal);
        let seventy = Some(Temperature::from_celsius(70));
        assert_eq!(hashboard(), seventy, "the tick that took the reading");
        for _ in 0..2 {
                tick(&mut thermal);
            assert_eq!(hashboard(), seventy, "a tick that missed it");
        }
        tick(&mut thermal);
        assert_eq!(hashboard(), None, "the third tick that missed it");
    }

    #[test]
    fn a_held_loop_ticks_once_for_the_ticks_it_missed() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(hashboard_reading(70));
        tick(&mut thermal);
        // Nothing polls the loop while four of its ticks pass, which is
        // more than the filter holds a fold for.
        MockDriver::get().advance(SAMPLE_INTERVAL * 4);
        settle(&mut thermal);
        let hashboard = thermal_handle.filtered().and_then(|sample| sample.hashboard);
        assert_eq!(
            hashboard.map(|stats| stats.max),
            Some(Temperature::from_celsius(70)),
            "the missed ticks emptied the hold"
        );
    }

    #[test]
    fn a_burst_of_readings_is_dropped_past_the_depth_and_taken_between_two_ticks() {
        let _clock = clock();
        let driver = MockDriver::get();
        driver.reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        // A producer submits more readings than the channel holds and
        // never waits: the ones past the depth are dropped.
        for _ in 0..2 * INPUT_DEPTH {
            thermal_handle.submit(chip_reading(70));
        }
        assert_eq!(input_len(), INPUT_DEPTH);
        settle_backlog(&mut thermal);
        assert!(
            input_len() == 0,
            "the loop takes the readings between two ticks"
        );
    }

    #[test]
    fn the_loop_takes_a_batch_of_readings_in_one_poll() {
        let _clock = clock();
        let driver = MockDriver::get();
        driver.reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let waiting = 2 * super::INPUT_BATCH + 8;
        for _ in 0..waiting {
            thermal_handle.submit(chip_reading(70));
        }
        let mut cx = Context::from_waker(Waker::noop());
        let _ = thermal.as_mut().poll(&mut cx);
        assert_eq!(input_len(), waiting - super::INPUT_BATCH);
    }

    #[test]
    fn a_few_readings_are_taken_at_once_and_the_loop_waits_for_more() {
        let _clock = clock();
        let driver = MockDriver::get();
        driver.reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        for _ in 0..5 {
            thermal_handle.submit(chip_reading(70));
        }
        let mut cx = Context::from_waker(Waker::noop());
        let _ = thermal.as_mut().poll(&mut cx);
        assert_eq!(input_len(), 0);
        settle(&mut thermal);
        thermal_handle.submit(chip_reading(71));
        let _ = thermal.as_mut().poll(&mut cx);
        assert_eq!(input_len(), 0, "the loop still takes a later reading");
    }

    #[test]
    fn a_chip_at_its_limit_sets_the_flag_and_the_tick_still_publishes() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        let mut control = thermal_handle.subscribe_control_temperature();
        prime(&mut thermal);
        // The default config judges no chip, so the test gives it a limit.
        let limit = Temperature::from_celsius(90);
        let mut judged = default_config();
        judged.thermal.dangerous.chip = Some(limit);
        assert!(config.try_send(ubos_config::Message::Update(judged)));
        settle(&mut config_task);
        tick(&mut thermal);
        submit_dangerous(thermal_handle, Reading {
            source: TempSource::chip(HashboardIndex(0), ChipAddress::One(0)),
            value: limit,
        });
        settle(&mut thermal);
        assert!(thermal_handle.is_dangerous());
        let _ = control.try_changed();
        for _ in 0..2 {
            tick(&mut thermal);
            assert!(control.try_changed().is_some(), "a tick sends the control watch");
        }
    }
}

/// The I2C address of the sensor that the hashboard readings name.
const SENSOR: u8 = 0x48;

fn hashboard_reading(celsius: i32) -> Reading {
    let chain = HashboardIndex(0);
    Reading {
        source: TempSource::hashboard(chain, SENSOR),
        value: Temperature::from_celsius(celsius),
    }
}

/// Cool ticks that the flag tests run, which is more than the hot pane
/// takes to leave the hold of the filter.
const COOL_TICKS: usize = 6;

rusty_fork_test! {
    #[test]
    fn a_hot_reading_sets_the_flag_and_an_acknowledge_clears_it() {
        // Far below the limit, and still only an acknowledge clears the
        // flag.
        const WARM: i32 = 30;
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        assert!(!thermal_handle.is_dangerous(), "the flag starts clear");
        submit_dangerous(thermal_handle, hashboard_reading(200));
        tick(&mut thermal);
        assert!(
            thermal_handle.is_dangerous(),
            "the readings above their limit set the flag"
        );
        for _ in 0..COOL_TICKS {
            thermal_handle.submit(hashboard_reading(WARM));
            tick(&mut thermal);
        }
        assert!(thermal_handle.is_dangerous(), "a cool board stays stopped");
        thermal_handle.acknowledge();
        thermal_handle.submit(hashboard_reading(WARM));
        tick(&mut thermal);
        assert!(
            !thermal_handle.is_dangerous(),
            "the acknowledge clears the flag"
        );
    }

    #[test]
    fn an_acknowledge_of_a_board_that_is_still_hot_keeps_the_flag() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        submit_dangerous(thermal_handle, hashboard_reading(200));
        tick(&mut thermal);
        assert!(thermal_handle.is_dangerous());
        // The acknowledge arrives between a tick and the next hot reading.
        thermal_handle.acknowledge();
        thermal_handle.submit(hashboard_reading(200));
        tick(&mut thermal);
        assert!(thermal_handle.is_dangerous(), "the hot reading drops it");
    }

    #[test]
    fn an_acknowledge_clears_the_flag_while_a_chain_still_holds_a_hot_peak() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let limit = Temperature::from_celsius(90);
        let mut judged = default_config();
        judged.thermal.dangerous.chip = Some(limit);
        assert!(config.try_send(ubos_config::Message::Update(judged)));
        settle(&mut config_task);
        tick(&mut thermal);
        submit_dangerous(thermal_handle, chip_reading(95));
        tick(&mut thermal);
        assert!(thermal_handle.is_dangerous());
        // The rail is cut, so no die arrives, and the peak of the chain
        // is still above the limit.
        thermal_handle.acknowledge();
        tick(&mut thermal);
        assert!(
            !thermal_handle.is_dangerous(),
            "a held peak is no reading at its limit"
        );
    }

    #[test]
    fn the_dies_of_a_chain_reach_its_readings_through_the_handle() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(die_reading(HashboardIndex(0), 0, 68));
        thermal_handle.submit(die_reading(HashboardIndex(0), 1, 61));
        thermal_handle.submit(die_reading(HashboardIndex(1), 0, 75));
        tick(&mut thermal);
        assert_eq!(
            thermal_handle.chains().dies(HashboardIndex(0)),
            Some(crate::TempStats {
                min: Temperature::from_celsius(61),
                max: Temperature::from_celsius(68),
                mean: Temperature::from_millicelsius(64_500),
            })
        );
        assert_eq!(
            thermal_handle.chains().hottest(HashboardIndex(1)),
            Some(Temperature::from_celsius(75))
        );
        let chip = thermal_handle.filtered().and_then(|sample| sample.chip);
        assert_eq!(
            chip.map(|chip| chip.max),
            Some(Temperature::from_celsius(75)),
            "the filter takes the hottest die of every chain"
        );
    }

    #[test]
    fn a_die_of_a_diode_leaves_the_chip_temperature_on_the_third_tick_without_a_die() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let chip = || Some(thermal_handle.filtered()?.chip?.max);
        // The second die of the sensor ends its first pass.
        thermal_handle.submit(chip_reading(70));
        thermal_handle.submit(chip_reading(70));
        tick(&mut thermal);
        let seventy = Some(Temperature::from_celsius(70));
        assert_eq!(chip(), seventy, "the tick that took the dies");
        for _ in 0..2 {
            tick(&mut thermal);
            assert_eq!(chip(), seventy, "a tick without a die");
        }
        tick(&mut thermal);
        assert_eq!(chip(), None, "the third tick without a die");
    }

    #[test]
    fn the_dies_of_a_sweep_hold_the_chip_temperature_until_the_work_starts() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let chip = || Some(thermal_handle.filtered()?.chip?.max);
        for (member, celsius) in [(0, 60), (1, 64), (2, 62)] {
            thermal_handle.submit(die_reading(HashboardIndex(0), member, celsius));
        }
        for _ in 0..crate::chain::SWEEP_TO_WORK.as_ticks() / SAMPLE_INTERVAL.as_ticks() {
            tick(&mut thermal);
            assert_eq!(chip(), Some(Temperature::from_celsius(64)));
        }
    }

    #[test]
    fn a_rail_cut_drops_the_dies_on_the_next_tick() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(chip_reading(70));
        tick(&mut thermal);
        assert!(thermal_handle.filtered().is_some());
        thermal_handle.forget_chains();
        tick(&mut thermal);
        assert!(
            thermal_handle.filtered().is_none(),
            "no die from before the cut stays in the hold"
        );
        assert!(
            thermal_handle
                .chains()
                .hottest(HashboardIndex(0))
                .is_none()
        );
    }

    #[test]
    fn a_rail_cut_drops_a_die_that_waits_in_the_input() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        // The tick is due before the die arrives, so the loop takes the
        // tick first.
        MockDriver::get().advance(SAMPLE_INTERVAL);
        thermal_handle.submit(chip_reading(70));
        thermal_handle.forget_chains();
        settle(&mut thermal);
        tick(&mut thermal);
        assert!(
            thermal_handle.filtered().is_none(),
            "no die from before the cut starts its chain again"
        );
    }

    #[test]
    fn a_reading_of_the_control_kind_clears_the_missing_flag_and_one_of_the_other_kind_does_not() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        assert!(thermal_handle.is_missing_control(), "the flag starts set");
        // The default target follows the hashboard.
        thermal_handle.submit(chip_reading(70));
        tick(&mut thermal);
        assert!(thermal_handle.is_missing_control(), "a die is no control reading");
        thermal_handle.submit(hashboard_reading(70));
        tick(&mut thermal);
        assert!(!thermal_handle.is_missing_control());
        assert_eq!(
            thermal_handle.control_temperature(),
            Some(Temperature::from_celsius(70))
        );
        let mut control = thermal_handle.subscribe_control_temperature();
        for _ in 1..crate::filter::SAMPLES {
            tick(&mut thermal);
            assert!(!thermal_handle.is_missing_control(), "the reading still stands");
        }
        tick(&mut thermal);
        assert_eq!(control.try_get().map(|control| control.temp), Some(None));
        assert!(thermal_handle.is_missing_control(), "the hold ran out");
    }

    #[test]
    fn readings_at_the_limit_set_the_flag_while_the_control_temperature_is_below_it() {
        const WARM: i32 = 50;
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let limit = DEFAULTS.dangerous.hashboard.expect("the board has a limit");
        for _ in 0..COOL_TICKS {
            thermal_handle.submit(hashboard_reading(WARM));
            tick(&mut thermal);
        }
        submit_dangerous(thermal_handle, Reading {
            source: TempSource::hashboard(HashboardIndex(0), SENSOR),
            value: limit,
        });
        tick(&mut thermal);
        assert!(thermal_handle.is_dangerous(), "the stop does not wait for the low-pass");
        let mut control = thermal_handle.subscribe_control_temperature();
        let followed = control
            .try_get()
            .and_then(|control| control.temp)
            .expect("the hashboard has a reading");
        assert!(followed < limit, "the control temperature is {followed:?}");
    }

    #[test]
    fn an_acknowledge_leaves_the_missing_flag_to_the_readings() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        // The fan control follows the hashboard, which reads nothing, and the die
        // of a chip is at its limit.
        let mut judged = default_config();
        judged.thermal.dangerous.chip = Some(Temperature::from_celsius(90));
        assert!(config.try_send(ubos_config::Message::Update(judged)));
        settle(&mut config_task);
        tick(&mut thermal);
        submit_dangerous(thermal_handle, chip_reading(95));
        tick(&mut thermal);
        assert!(thermal_handle.is_dangerous());
        assert!(thermal_handle.is_missing_control());
        thermal_handle.acknowledge();
        tick(&mut thermal);
        assert!(!thermal_handle.is_dangerous());
        assert!(thermal_handle.is_missing_control(), "the filter is still empty");
        thermal_handle.submit(hashboard_reading(70));
        tick(&mut thermal);
        assert!(!thermal_handle.is_missing_control(), "a reading clears it");
    }

    #[test]
    fn a_subscriber_wakes_once_when_a_reading_crosses_and_not_when_it_cools() {
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        let mut flag = thermal_handle.subscribe_dangerous();
        assert_eq!(flag.try_changed(), Some(false), "the first publish");
        submit_dangerous(thermal_handle, hashboard_reading(200));
        tick(&mut thermal);
        assert_eq!(flag.try_changed(), Some(true), "the readings crossed");
        thermal_handle.submit(hashboard_reading(200));
        tick(&mut thermal);
        assert_eq!(flag.try_changed(), None, "a second hot tick is no edge");
        let wakes: std::vec::Vec<bool> = (0..COOL_TICKS)
            .filter_map(|_| {
                thermal_handle.submit(hashboard_reading(30));
                tick(&mut thermal);
                flag.try_changed()
            })
            .collect();
        assert!(wakes.is_empty(), "cool readings are no edge: {wakes:?}");
    }

    #[test]
    fn a_lowered_limit_judges_the_next_reading() {
        // Below the default limit of the hashboard and above the lowered
        // one.
        const WARM: i32 = 55;
        const LOWERED: i32 = 50;
        let _clock = clock();
        MockDriver::get().reset();
        let (mut thermal_runner, thermal_handle) = crate::Handle::take();
        let (mut config_runner, config) = ubos_config::Handle::take(&INFO);
        let store = StoreDir::new();
        let mut config_task = pin!(run_config(&store, &mut config_runner));
        settle(&mut config_task);
        let mut thermal = pin!(Thermal::new(&mut thermal_runner, config).run());
        prime(&mut thermal);
        thermal_handle.submit(hashboard_reading(WARM));
        settle(&mut thermal);
        assert!(!thermal_handle.is_dangerous(), "the default limit is higher");
        let mut lowered = default_config();
        lowered.thermal.dangerous.hashboard = Some(Temperature::from_celsius(LOWERED));
        assert!(config.try_send(ubos_config::Message::Update(lowered)));
        settle(&mut config_task);
        settle(&mut thermal);
        submit_dangerous(thermal_handle, hashboard_reading(WARM));
        settle(&mut thermal);
        assert!(
            thermal_handle.is_dangerous(),
            "the new limit needs no end of a sample"
        );
    }
}
