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

//! The wait for a stopped miner, which a firmware update takes before
//! it writes the flash.

use embassy_futures::block_on;
use embassy_futures::join::join;
use embassy_futures::yield_now;
use embassy_time::Duration;
use rusty_fork::rusty_fork_test;

use super::{CHAINS_WATCH, Handle, MiningState, power_target};
use crate::chain;
use crate::stats::ChainPresence;
use ubos_core::units::Power;
use ubos_metrics::value::Value;

/// Longer than any test runs, so only a stopped miner ends the wait.
const NEVER: Duration = Duration::from_secs(3600);

/// Short enough that the test of a miner that keeps running ends at once.
const SHORT: Duration = Duration::from_millis(1);

#[test]
fn the_power_target_is_zero_while_no_power_tuning_runs() {
    for (target, milliwatts) in [(None, 0), (Some(Power::from_mw(2_400_000)), 2_400_000)] {
        let metric = power_target(target);
        assert_eq!(metric.name(), "tuner_power_target_watts");
        assert!(matches!(metric.value(), Value::Power(power) if power.mw() == milliwatts));
    }
}

// Each test takes the one mining handle, so each runs in a process of
// its own.
rusty_fork_test! {
    #[test]
    fn a_miner_that_never_started_counts_as_stopped() {
        let (_runner, mining) = Handle::take();

        assert_eq!(mining.state(), None);
        assert!(block_on(mining.wait_stopped(NEVER)));
    }

    #[test]
    fn the_wait_ends_when_the_miner_reports_stopped() {
        let (runner, mining) = Handle::take();
        runner.publish(MiningState::Running);

        let (stopped, ()) = block_on(join(mining.wait_stopped(NEVER), async {
            // Let the wait subscribe before the state changes.
            yield_now().await;
            runner.publish(MiningState::Starting);
            yield_now().await;
            runner.publish(MiningState::Stopped);
        }));

        assert!(stopped);
    }

    #[test]
    fn a_refresh_reaches_only_a_chain_that_the_miner_published() {
        static TABLE: [chain::Handle; 2] = chain::Handle::table();
        let (_runner, mining) = Handle::take();
        TABLE[0]
            .stats()
            .set_presence(ChainPresence::Present { chips: 4 });

        TABLE[0].refresh();
        assert_eq!(mining.chains().iter().count(), 0);

        CHAINS_WATCH.sender().send([TABLE[0].snapshot()].into_iter().collect());
        TABLE[0].stats().add_uart_error();
        TABLE[0].refresh();
        TABLE[1].refresh();

        let chains = mining.chains();
        let published: std::vec::Vec<_> = chains.iter().collect();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].chips(), 4);
        assert_eq!(published[0].uart_errors, 1);
    }

    #[test]
    fn the_wait_gives_up_on_a_miner_that_keeps_running() {
        let (runner, mining) = Handle::take();
        runner.publish(MiningState::Running);

        assert!(!block_on(mining.wait_stopped(SHORT)));
        assert_eq!(mining.state(), Some(MiningState::Running));
    }
}
