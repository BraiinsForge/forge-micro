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
//! The loop of the thermal task.

use embassy_futures::select::{Either3, select3};
use embassy_futures::yield_now;
use embassy_time::{Duration, Ticker};
use ubos_config::Handle as ConfigHandle;
use ubos_logging::{info, warn};

use crate::chain::ChainTemperature;
use crate::danger::Danger;
use crate::handle::Runner;
use crate::metrics::publish_reading;
use crate::missing::Missing;
use crate::temps::Temperatures;
use crate::{Reading, TempSource};

#[cfg(test)]
#[path = "tests/run_thermal.rs"]
mod tests;

/// How many readings the loop takes before it yields. A yield costs a
/// round of the executor, so one reading per yield cannot keep up with a
/// burst of dies while the executor is busy. The batch stays well under
/// the depth of the metrics channel, which its ingest task drains only
/// when the loop yields.
const INPUT_BATCH: usize = 16;

/// Give `reading` its series, check it against the limit of its kind,
/// and keep it for the next tick: the die of a chip in the peak of its
/// chain, and any other reading in the temperatures. The check is
/// here so that a hot reading counts towards the flag when it arrives
/// and not on the next tick.
fn take_reading(
    reading: Reading,
    temperatures: &mut Temperatures,
    chains: &mut ChainTemperature,
    danger: &mut Danger,
) {
    publish_reading(reading);
    danger.on_reading(reading);
    match reading.source {
        TempSource::Chip { chain, chip } => chains.record(chain, chip, reading.value),
        _ => temperatures.update(reading),
    }
}

/// The time between two ticks of the loop of [`run`], and between two
/// samples of a source. The operator cannot change it, so every task that
/// waits on a tick of thermal states its wait from this one value.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// Log how many readings [`Handle::submit`](crate::Handle::submit)
/// dropped since the last tick.
fn report_dropped(runner: &Runner) {
    let dropped = runner.take_dropped();
    if dropped > 0 {
        warn!(
            "thermal: the input channel was full, {} readings dropped",
            dropped
        );
    }
}

/// Run the thermal task: take each reading that a producer submits when
/// it arrives, and on each tick take the dies of the chains, publish the
/// filtered temperatures and judge the two flags. A tick that follows a
/// rail cut drops the dies first, see
/// [`Handle::forget_chains`](crate::Handle::forget_chains). It
/// never returns. The tick is a timer of this task at
/// [`SAMPLE_INTERVAL`], so a board whose sources all fall silent
/// still publishes that it has no reading.
/// `runner` is borrowed mutably, so one task at a time runs.
pub async fn run(runner: &mut Runner, config_handle: ConfigHandle) -> ! {
    let mut subscription = config_handle.subscribe();
    let current = config_handle.current().await;
    let mut temperatures = Temperatures::new();
    let mut chains = ChainTemperature::new();
    let watches = runner.watches();
    let mut danger = Danger::new(&watches.danger, current.thermal.dangerous);
    danger.publish();
    let mut missing = Missing::new(&watches.missing_pid);
    missing.publish();
    let mut ticker = Ticker::every(SAMPLE_INTERVAL);

    info!("thermal: started");

    loop {
        // The tick comes first, so a stream of readings cannot hold it
        // back.
        match select3(ticker.next(), runner.receive(), subscription.changed()).await {
            Either3::First(()) => {
                // A loop that was held past its tick waits a whole
                // interval from now, so the ticks it missed do not fire in
                // a row and empty the filters before the waiting readings
                // count.
                ticker.reset();
                report_dropped(runner);
                danger.on_dropped(runner.dropped_hottest());
                // The flag judged each die when it arrived. The peak that
                // a chain holds is no reading, so it does not hold the flag
                // against an acknowledge.
                if runner.chains_forgotten() {
                    // A die that waits in the input is from before the
                    // cut, and one taken after the drop would start its
                    // chain again.
                    while let Some(reading) = runner.try_receive() {
                        take_reading(reading, &mut temperatures, &mut chains, &mut danger);
                    }
                    chains.forget_all();
                    temperatures.forget_dies();
                }
                if let Some(dies) = chains.sample() {
                    temperatures.update_dies(dies);
                }
                temperatures.sample_hashboards();
                let config = config_handle.current().await;
                temperatures.publish(watches);
                let pid = temperatures.publish_pid(config.cooling.target, watches);
                // The acknowledge follows the tick, so it clears a
                // dangerous flag that this tick set.
                if runner.acknowledged() {
                    danger.acknowledge();
                }
                missing.on_tick(pid.temp.is_some());
                danger.end_tick();
                temperatures.end_sample();
            }
            Either3::Second(reading) => {
                take_reading(reading, &mut temperatures, &mut chains, &mut danger);
                for _ in 1..INPUT_BATCH {
                    let Some(reading) = runner.try_receive() else {
                        break;
                    };
                    take_reading(reading, &mut temperatures, &mut chains, &mut danger);
                }
            }
            // A new limit judges the next reading, so a lowered limit does
            // not wait for a tick.
            Either3::Third(config) => {
                danger.set_limits(config.thermal.dangerous);
                continue;
            }
        }
        // The ingest task drains the metrics channel at each yield, and
        // while a backlog of inputs is written.
        yield_now().await;
    }
}

/// Task shell around [`run`].
#[macro_export]
macro_rules! thermal_task {
    () => {
        #[embassy_executor::task]
        async fn thermal_task(
            mut runner: ubos_thermal::Runner,
            config_handle: ubos_config::Handle,
        ) -> ! {
            ubos_thermal::run(&mut runner, config_handle).await
        }
    };
}
