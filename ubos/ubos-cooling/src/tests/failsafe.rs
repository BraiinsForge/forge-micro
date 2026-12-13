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

//! Integration test for the states of the fan in [`super::run_cooling`].
//!
//! Drives the real `run_cooling` task against `embassy_time::MockDriver`
//! so a control tick passes without a real clock, on the shared harness
//! in `tests/harness.rs`.
//!
//! All phases share one `run_cooling` instance and the process-global
//! statics it reads and writes: the mock clock, the handles, and the
//! metrics channel. The test runs as a single function with sequential
//! phases, and in a process of its own.

use core::cell::Cell;
use core::pin::pin;

use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use ubos_core::units::FanPwm;
use ubos_machine::PidTuning;

use super::run_cooling;
use super::tests_harness::{
    FakeTach, LastDuty, METRICS_STATICS, RecordingFan, Rig, default_config, drive,
    fill_metrics_channel, moderate_reading, publish_reading, run_config,
};
use crate::control::CONTROL_INTERVAL;

rusty_fork_test! {
    #[test]
    fn the_dangerous_flag_forces_and_releases_full_fan() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        // `Thermal::run` and `run_cooling` wait for the config that this
        // task publishes on its first poll.
        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);

        let default_config = default_config();
        let floor_pwm = FanPwm::from_percent(default_config.cooling.min_fan_pwm);

        // The thermal watch holds the last reading and a fresh subscriber
        // sees it as changed, so seed a known clean one before the task
        // starts.
        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || {});

        let boot_command = Cell::new(None);
        let mut cooling = pin!(run_cooling(
            RecordingFan(&boot_command),
            FakeTach,
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
            PidTuning::FACTORY,
        ));
        let mut ingest = pin!(ubos_metrics::metrics::run_ingest(&METRICS_STATICS));

        drive!(cooling, ingest);
        // Asserted on the first command, not the watch: see `RecordingFan`.
        assert_eq!(
            boot_command.get(),
            Some(floor_pwm),
            "auto mode must start the fan on the floor, not the fixed duty"
        );

        let settled_state = rig.fan.current().expect("run_cooling publishes");
        assert_eq!(
            settled_state.pwm, floor_pwm,
            "the seeded reading is well below target, so the balance leaves the \
             fan on the min_fan_pwm floor"
        );

        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(true), || drive!(cooling, ingest));
        assert_eq!(
            rig.fan.current().expect("published").pwm,
            floor_pwm,
            "a reading with no measurement must leave the fan on its duty"
        );

        runners.thermal.publish_dangerous(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").pwm,
            FanPwm::FULL,
            "the dangerous flag must force the fan to full within one control tick"
        );

        runners.thermal.publish_dangerous(false);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").pwm,
            FanPwm::FULL,
            "a clear flag must not end the full fan before a reading"
        );

        publish_reading(&rig, &mut runners.thermal, driver, moderate_reading(false), || drive!(cooling, ingest));
        let resumed = rig.fan.current().expect("published");
        assert!(
            resumed.pid_source.is_some(),
            "a reading after the flag must return the fan to the balance"
        );
        assert_eq!(
            resumed.pwm,
            FanPwm::FULL,
            "a balance with no inner rise must keep the duty that the flag left"
        );
    }

    #[test]
    fn a_full_metrics_channel_does_not_hold_back_the_fan() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        // `run_cooling` waits for the config that this task publishes on
        // its first poll.
        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);

        let default_config = default_config();
        let floor_pwm = FanPwm::from_percent(default_config.cooling.min_fan_pwm);

        fill_metrics_channel();
        let dropped = ubos_metrics::metrics::dropped();
        let duty = Cell::new(None);
        let mut cooling = pin!(run_cooling(
            LastDuty(&duty),
            FakeTach,
            &mut runners.fan,
            rig.thermal,
            rig.psu,
            rig.config,
            PidTuning::FACTORY,
        ));

        // The fan comes up on the floor, and the gauges of the start find
        // no room in the channel.
        drive!(cooling);
        assert_eq!(duty.get(), Some(floor_pwm));
        assert!(
            ubos_metrics::metrics::dropped() > dropped,
            "the channel was not full, so the test showed nothing"
        );

        // Nothing empties the channel. The dangerous flag still reaches
        // the fan, so a stopped metrics ingest leaves the board cooled.
        runners.thermal.publish_dangerous(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling);
        assert_eq!(
            duty.get(),
            Some(FanPwm::FULL),
            "a full metrics channel must not keep the dangerous flag from the fan"
        );
    }
}
