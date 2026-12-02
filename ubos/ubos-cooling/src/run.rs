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

//! The loop of the cooling task and the series it publishes.

use embassy_futures::select::{Either, select};
use embassy_time::{Instant, Ticker};
use ubos_config::Handle as ConfigHandle;
use ubos_config::{Source, Statistic};
use ubos_core::units::{FanPwm, FanRpm};
use ubos_logging::{Debug2Format, error, info};
use ubos_metrics::catalog::{STAT_LABEL, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Flag;
use ubos_thermal::Handle as ThermalHandle;

use crate::control::{CONTROL_INTERVAL, Cooling, Note, PidInput, log_cooling};
use crate::{FanOutput, FanState, PidTuning, Runner, TachReader};

/// Publish the [`FanState`] and the per-fan metrics. The caller passes
/// the most recent tach readings, so a thermal wake republishes fresh
/// PWM with the last sample instead of reading the counter over a short,
/// uneven window.
///
/// `fan_speed_control` is the duty the loop commands, in percent, and
/// `fan_rpm` is one series for each tachometer, with the `fan` label of
/// [`TachReader::LABELS`].
fn publish_state<const N: usize>(
    runner: &Runner,
    pwm: FanPwm,
    pid: Option<PidInput>,
    rpms: &[FanRpm; N],
    tach_labels: &[Option<&'static str>; N],
) {
    let fastest = rpms
        .iter()
        .copied()
        .max_by_key(|reading| reading.rpm())
        .unwrap_or(FanRpm::from_rpm(0));
    runner.publish(FanState {
        pwm,
        rpm: fastest,
        pid_source: pid.map(|input| input.source),
    });

    metric!("fan_speed_control", pwm).try_push();
    for (label, reading) in tach_labels.iter().zip(rpms.iter()) {
        let metric = metric!("fan_rpm", *reading);
        let metric = match *label {
            None => metric,
            Some(name) => metric.label("fan", name),
        };
        metric.try_push();
    }
    publish_pid(pid);
}

/// Push what the PID follows: its value and its setpoint while it runs,
/// as the `type="measured"` and `type="target"` series of one gauge, and
/// a `pid_source` series for each kind and statistic, 1 on the one
/// it follows. Every `pid_source` series is pushed on each step,
/// so a pair the PID stopped following reads 0, and all four read 0
/// while the PID does not run, as `miner_state` marks the miner's
/// state. The gauge has no push then, so both of its series leave the
/// exposition when their TTL passes.
fn publish_pid(pid: Option<PidInput>) {
    if let Some(input) = pid {
        for (role, temp) in [("measured", input.temp), ("target", input.target)] {
            metric!("pid_temperature_celsius", temp)
                .label(TYPE_LABEL, role)
                .try_push();
        }
    }
    for source in [Source::Chip, Source::Hashboard] {
        for statistic in [Statistic::Max, Statistic::Mean] {
            let followed =
                pid.is_some_and(|input| (input.source, input.statistic) == (source, statistic));
            metric!("pid_source", Flag(followed))
                .label("source", source.as_str())
                .label(STAT_LABEL, statistic.as_str())
                .try_push();
        }
    }
}

/// Run the cooling loop forever.
///
/// The loop runs on its own `CONTROL_INTERVAL` tick and treats the
/// thermal task as an input that may go stale rather than the clock that
/// drives it, selecting between the next reading and the tick. That is
/// what keeps a thermal task wedged in a hung bus read from leaving the
/// board uncooled: see `Hold` for the two failsafes, which apply in
/// both fan modes.
pub async fn run_cooling<F, T, const N: usize>(
    mut fan: F,
    mut tach: T,
    runner: &mut Runner,
    thermal_handle: ThermalHandle,
    config_handle: ConfigHandle,
    tuning: PidTuning,
) -> !
where
    F: FanOutput,
    T: TachReader<N>,
{
    let mut config_subscription = config_handle.subscribe();
    let mut cooling = Cooling::new(&config_handle.current().await, tuning, Instant::now());

    let tach_labels = T::LABELS;

    // Published at once, so the display shows fan state from boot.
    fan.set_pwm(cooling.pwm).await;

    let mut last_rpms = tach.read_rpms().await;
    publish_state(runner, cooling.pwm, None, &last_rpms, &tach_labels);
    log_cooling("cooling: started", &cooling.config);
    // The stored config holds no gain, so this line is the only place
    // an operator reads the tuning the loop runs on.
    info!("cooling: tuning {:?}", Debug2Format(&tuning));

    let mut subscription = thermal_handle.subscribe_pid_temperature();
    let mut ticker = Ticker::every(CONTROL_INTERVAL);
    loop {
        let event = select(subscription.changed(), ticker.next()).await;

        if let Some(updated) = config_subscription.try_changed() {
            cooling.reconfigure(&updated);
        }

        let step = match &event {
            Either::First(reading) => cooling.on_reading(*reading, Instant::now()),
            Either::Second(()) => cooling.on_tick(Instant::now()),
        };
        match step.note {
            Some(Note::Stalled(silence)) => error!(
                "cooling: no thermal reading for {} ms; forcing fan to 100%",
                silence.as_millis()
            ),
            Some(Note::Recovered) => info!("cooling: thermal task recovered after stall"),
            None => {}
        }
        // The fan is commanded first: `read_rpms` can await a transfer
        // that never completes, and the duty must not wait on it.
        // TODO: Is it safe to await this write with no timeout? Currently
        // there is no continuous watchdog.
        fan.set_pwm(step.pwm).await;
        // Once per control tick, so the edge count has a fixed window;
        // see `TachReader`.
        if let Either::Second(()) = event {
            last_rpms = tach.read_rpms().await;
        }
        publish_state(
            runner,
            step.pwm,
            cooling.pid_input(),
            &last_rpms,
            &tach_labels,
        );
    }
}

/// Task shell around [`run_cooling`].
#[macro_export]
macro_rules! cooling_task {
    ($fan:ty, $tach:ty) => {
        #[embassy_executor::task]
        async fn cooling_task(
            fan: $fan,
            tach: $tach,
            mut runner: ubos_cooling::Runner,
            thermal_handle: ubos_thermal::Handle,
            config_handle: ubos_config::Handle,
            tuning: ubos_cooling::PidTuning,
        ) -> ! {
            ubos_cooling::run_cooling(
                fan,
                tach,
                &mut runner,
                thermal_handle,
                config_handle,
                tuning,
            )
            .await
        }
    };
}
