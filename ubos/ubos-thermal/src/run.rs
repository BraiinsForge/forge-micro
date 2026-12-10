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

/// The time between two ticks of the loop of [`run`], and between two
/// samples of a source. The operator cannot change it, so every task that
/// waits on a tick of thermal states its wait from this one value.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// The state of the thermal task, and the runner that it reads its input
/// and publishes through. The runner is borrowed mutably, so one task at
/// a time runs.
struct Thermal<'a> {
    runner: &'a mut Runner,
    config: ConfigHandle,
    temperatures: Temperatures,
    chains: ChainTemperature,
    danger: Danger,
    missing: Missing,
}

impl<'a> Thermal<'a> {
    /// The task over `runner`, which reads its limits from `config` when
    /// it runs. It reads the clock, so the first summary of the chains is
    /// due from this call and not from the start of the loop.
    fn new(runner: &'a mut Runner, config: ConfigHandle) -> Self {
        let watches = runner.watches();
        Self {
            runner,
            config,
            temperatures: Temperatures::new(),
            chains: ChainTemperature::new(),
            danger: Danger::new(&watches.danger),
            missing: Missing::new(&watches.missing_pid),
        }
    }

    /// Give `reading` its series, check it against the limit of its kind,
    /// and keep it for the next tick: the die of a chip in the peak of its
    /// chain, and any other reading in the temperatures. The check is
    /// here so that a hot reading counts towards the flag when it arrives
    /// and not on the next tick.
    fn take_reading(&mut self, reading: Reading) {
        publish_reading(reading);
        self.danger.on_reading(reading);
        match reading.source {
            TempSource::Chip { chain, chip } => self.chains.record(chain, chip, reading.value),
            _ => self.temperatures.update(reading),
        }
    }

    /// Take `first` and the readings that wait behind it, up to
    /// [`INPUT_BATCH`] in all.
    fn take_batch(&mut self, first: Reading) {
        self.take_reading(first);
        for _ in 1..INPUT_BATCH {
            let Some(reading) = self.runner.try_receive() else {
                break;
            };
            self.take_reading(reading);
        }
    }

    /// Take the dies of the chains, publish the filtered temperatures
    /// and judge the two flags.
    async fn on_tick(&mut self) {
        let dropped = self.runner.take_dropped();
        if dropped > 0 {
            warn!(
                "thermal: the input channel was full, {} readings dropped",
                dropped
            );
        }
        self.danger.on_dropped(self.runner.dropped_hottest());
        // The flag judged each die when it arrived. The peak that a chain
        // holds is no reading, so it does not hold the flag against an
        // acknowledge.
        if self.runner.chains_forgotten() {
            // A die that waits in the input is from before the cut, and
            // one taken after the drop would start its chain again.
            while let Some(reading) = self.runner.try_receive() {
                self.take_reading(reading);
            }
            self.chains.forget_all();
            self.temperatures.forget_dies();
        }
        if let Some(dies) = self.chains.sample() {
            self.temperatures.update_dies(dies);
        }
        self.temperatures.sample_hashboards();
        let config = self.config.current().await;
        let watches = self.runner.watches();
        self.temperatures.publish(watches);
        let pid = self
            .temperatures
            .publish_pid(config.cooling.target, watches);
        // The acknowledge follows the tick, so it clears a dangerous flag
        // that this tick set.
        if self.runner.acknowledged() {
            self.danger.acknowledge();
        }
        self.missing.on_tick(pid.temp.is_some());
        self.danger.end_tick();
        self.temperatures.end_sample();
    }

    /// Run the loop of the task.
    async fn run(&mut self) -> ! {
        let mut subscription = self.config.subscribe();
        let current = self.config.current().await;
        self.danger.set_limits(current.thermal.dangerous);
        self.danger.publish();
        self.missing.publish();
        let mut ticker = Ticker::every(SAMPLE_INTERVAL);

        info!("thermal: started");

        loop {
            // The tick comes first, so a stream of readings cannot hold
            // it back.
            match select3(ticker.next(), self.runner.receive(), subscription.changed()).await {
                Either3::First(()) => {
                    // A loop that was held past its tick waits a whole
                    // interval from now, so the ticks it missed do not
                    // fire in a row and empty the filters before the
                    // waiting readings count.
                    ticker.reset();
                    self.on_tick().await;
                }
                Either3::Second(reading) => self.take_batch(reading),
                // A new limit judges the next reading, so a lowered limit
                // does not wait for a tick.
                Either3::Third(config) => {
                    self.danger.set_limits(config.thermal.dangerous);
                    continue;
                }
            }
            // The ingest task drains the metrics channel at each yield,
            // and while a backlog of inputs is written.
            yield_now().await;
        }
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
    Thermal::new(runner, config_handle).run().await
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
