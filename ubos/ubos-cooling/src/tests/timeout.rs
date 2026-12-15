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

//! A fan write or a tach read that does not return, against
//! [`super::run_cooling`], on the shared harness in `tests/harness.rs`.

use core::cell::Cell;
use core::future::pending;
use core::pin::pin;

use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use ubos_core::units::{FanPwm, FanRpm};

use super::tests_harness::{
    METRICS_STATICS, RecordingFan, Rig, drive, moderate_reading, publish_reading, run_config,
};
use super::{FanOutput, TachReader, run_cooling};
use crate::control::CONTROL_INTERVAL;
use crate::run::CALL_TIMEOUT;

/// A fan that keeps the last duty written to it, and whose write does not
/// return while `stuck` holds.
struct StickyFan<'a> {
    stuck: &'a Cell<bool>,
    last: &'a Cell<Option<FanPwm>>,
}

impl FanOutput for StickyFan<'_> {
    async fn set_pwm(&mut self, pwm: FanPwm) {
        if self.stuck.get() {
            pending::<()>().await;
        }
        self.last.set(Some(pwm));
    }
}

/// A tach that reads 1000 RPM, and does not return while `stuck` holds.
struct StickyTach<'a>(&'a Cell<bool>);

impl TachReader<1> for StickyTach<'_> {
    const LABELS: [Option<&'static str>; 1] = [None];

    async fn read_rpms(&mut self) -> [FanRpm; 1] {
        if self.0.get() {
            pending::<[FanRpm; 1]>().await
        } else {
            [FanRpm::from_rpm(1000)]
        }
    }
}

rusty_fork_test! {
    #[test]
    fn a_fan_write_that_does_not_return_does_not_stop_the_loop() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);
        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || {});

        let stuck = Cell::new(false);
        let last = Cell::new(None);
        let tach_stuck = Cell::new(false);
        let mut cooling = pin!(run_cooling(
            StickyFan { stuck: &stuck, last: &last },
            StickyTach(&tach_stuck),
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
        ));
        let mut ingest = pin!(ubos_metrics::metrics::run_ingest(&METRICS_STATICS));
        drive!(cooling, ingest);

        stuck.set(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        driver.advance(CALL_TIMEOUT);
        drive!(cooling, ingest);

        stuck.set(false);
        runners.thermal.publish_dangerous(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        assert_eq!(
            last.get(),
            Some(FanPwm::FULL),
            "a write that was late must not hold back the next duty"
        );
    }

    #[test]
    fn a_tach_read_that_does_not_return_reads_as_stopped_fans() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);
        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || {});

        let stuck = Cell::new(false);
        let first = Cell::new(None);
        let mut cooling = pin!(run_cooling(
            RecordingFan(&first),
            StickyTach(&stuck),
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
        ));
        let mut ingest = pin!(ubos_metrics::metrics::run_ingest(&METRICS_STATICS));
        drive!(cooling, ingest);
        assert_eq!(rig.fan.current().expect("published").rpms.fastest().rpm(), 1000);

        stuck.set(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        driver.advance(CALL_TIMEOUT);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").rpms.fastest().rpm(),
            0,
            "a read that is late must give speeds of 0"
        );
        assert_eq!(
            rig.fan.current().expect("published").rpms.as_slice(),
            [FanRpm::from_rpm(0)],
            "each fan of the list must read 0 too"
        );

        stuck.set(false);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").rpms.fastest().rpm(),
            1000,
            "the loop must read the tach again on its next tick"
        );
    }
}
