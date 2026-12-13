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

//! Integration test for the rail of the PSU in [`super::run_cooling`], on the shared
//! harness in `tests/harness.rs`.
//!
//! All phases share one `run_cooling` instance and the statics it reads
//! and writes, so the test runs as a single function with sequential
//! phases, in a process of its own.

use core::cell::Cell;
use core::pin::pin;

use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use ubos_config::FanMode;
use ubos_core::units::FanPwm;
use ubos_machine::PidTuning;

use super::run_cooling;
use super::tests_harness::{
    FakeTach, METRICS_STATICS, RecordingFan, Rig, default_config, drive, publish_config,
    publish_reading, run_config, warm_reading,
};
use crate::control::CONTROL_INTERVAL;
use crate::machine::RAIL_OFF_HOLD;

/// The duty that a time in fixed mode leaves on the fan, above the
/// default floor and below full. Either law leaves a warm board between
/// those two after it.
const MINING_DUTY: u8 = 60;

rusty_fork_test! {
    #[test]
    fn the_fan_idles_after_the_hold_and_follows_the_balance_when_the_rail_returns() {
        let (rig, mut runners) = Rig::take();
        let driver = MockDriver::get();
        driver.reset();

        let mut config_task = pin!(run_config(&rig, &mut runners.config));
        drive!(config_task);

        let floor_pwm = FanPwm::from_percent(default_config().cooling.min_fan_pwm);
        let mut fixed = default_config();
        fixed.cooling.mode = FanMode::Fixed;
        fixed.cooling.fixed_fan_pwm = MINING_DUTY;
        publish_config(&rig, fixed, || drive!(config_task));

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

        publish_config(&rig, default_config(), || drive!(config_task, cooling, ingest));
        publish_reading(&rig, &mut runners.thermal, driver, Some(warm_reading()), || drive!(cooling, ingest));
        let mining_pwm = rig.fan.current().expect("published").pwm;
        assert!(
            floor_pwm < mining_pwm && mining_pwm < FanPwm::FULL,
            "a warm reading must leave the fan between the floor and full, not at {mining_pwm:?}"
        );

        // The loop takes the rail on its next wake.
        runners.psu.publish_rail_cut(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        let held = rig.fan.current().expect("published");
        assert_eq!(held.pwm, mining_pwm, "a rail cut must keep the duty for the hold");
        assert_eq!(held.pid_source, None, "the balance follows nothing while the rail is off");

        driver.advance(RAIL_OFF_HOLD);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").pwm,
            floor_pwm,
            "the fan must run at the floor when the hold is over"
        );

        runners.thermal.publish_dangerous(true);
        driver.advance(CONTROL_INTERVAL);
        drive!(cooling, ingest);
        assert_eq!(
            rig.fan.current().expect("published").pwm,
            floor_pwm,
            "the dangerous flag must leave an idle fan at the floor"
        );
        runners.thermal.publish_dangerous(false);

        runners.psu.publish_rail_cut(false);
        drive!(cooling, ingest);
        publish_reading(&rig, &mut runners.thermal, driver, Some(warm_reading()), || drive!(cooling, ingest));
        let resumed = rig.fan.current().expect("published");
        assert!(
            resumed.pid_source.is_some(),
            "a reading after the rail returns must reach the balance"
        );
        assert_eq!(
            resumed.pwm, floor_pwm,
            "a balance with no inner rise must keep the duty of the idle fan"
        );
    }
}
