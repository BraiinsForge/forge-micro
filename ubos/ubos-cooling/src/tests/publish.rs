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

//! The series that [`super::run_cooling`] pushes, read from the store as
//! a scrape reads them, on the shared harness in `tests/harness.rs`.

use core::cell::Cell;
use core::pin::pin;

use std::format;

use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use ubos_core::units::FanRpm;

use super::tests_harness::{
    METRICS_STATICS, RecordingFan, Rig, drive, moderate_reading, publish_reading, run_config,
};
use super::{TachReader, run_cooling};

/// The `fan` labels of [`TwoFans`].
const FANS: [&str; 2] = ["intake", "exhaust"];

/// The `control_source` series of a step, one for each kind and statistic.
const CONTROL_SOURCES: usize = 4;

/// What each fan of [`TwoFans`] reads, the slower one first so that the
/// order of the list is not the order of the speeds.
const SPEEDS: [FanRpm; 2] = [FanRpm::from_rpm(1200), FanRpm::from_rpm(3400)];

struct TwoFans;

impl TachReader<2> for TwoFans {
    const LABELS: [Option<&'static str>; 2] = [Some(FANS[0]), Some(FANS[1])];

    async fn read_rpms(&mut self) -> [FanRpm; 2] {
        SPEEDS
    }
}

rusty_fork_test! {
    #[test]
    fn a_step_pushes_each_fan_and_one_followed_control_source() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);
        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || drive!(config_task));

        let first_command = Cell::new(None);
        let mut cooling = pin!(run_cooling(
            RecordingFan(&first_command),
            TwoFans,
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
        ));
        let mut ingest = pin!(ubos_metrics::metrics::run_ingest(&METRICS_STATICS));
        drive!(config_task, cooling, ingest);

        // An epoch offset of 0 is a clock that is not set, so a line ends
        // with its value.
        let exposition = embassy_futures::block_on(METRICS_STATICS.render(0));
        let text = core::str::from_utf8(exposition.as_bytes()).expect("the exposition is text");
        for fan in FANS {
            assert!(
                text.contains(&format!("fan_rpm{{fan=\"{fan}\"}} ")),
                "no fan_rpm series for {fan} in:\n{text}"
            );
        }
        let sources = || text.lines().filter(|line| line.starts_with("control_source{"));
        assert_eq!(sources().count(), CONTROL_SOURCES, "in:\n{text}");
        assert_eq!(
            sources().filter(|line| line.ends_with(" 1")).count(),
            1,
            "the balance follows one pair in:\n{text}"
        );
    }

    #[test]
    fn the_handle_gives_the_speed_of_each_fan_in_the_order_of_the_labels() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);
        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || drive!(config_task));

        let first_command = Cell::new(None);
        let mut cooling = pin!(run_cooling(
            RecordingFan(&first_command),
            TwoFans,
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
        ));
        drive!(config_task, cooling);

        let state = rig.fan.current().expect("published");
        assert_eq!(state.rpms.as_slice(), SPEEDS);
        assert_eq!(state.rpms.fastest(), SPEEDS[1]);
    }
}
