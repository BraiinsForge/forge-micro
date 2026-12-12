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
use embassy_time::{Duration, Instant, Ticker, with_timeout};
use ubos_config::Handle as ConfigHandle;
use ubos_config::{Source, Statistic};
use ubos_core::units::{FanPwm, FanRpm, Power, ThermalConductance};
use ubos_logging::{Debug2Format, info, warn};
use ubos_metrics::catalog::{STAT_LABEL, TYPE_LABEL};
use ubos_metrics::metric;
use ubos_metrics::value::Flag;
use ubos_psu::{Handle as PsuHandle, PsuReading};
use ubos_thermal::Handle as ThermalHandle;

use crate::context::log_cooling;
use crate::control::{CONTROL_INTERVAL, Cooling, PidInput};
use crate::machine::Rail;
use crate::{FanOutput, FanState, PidTuning, Runner, TachReader};

#[cfg(test)]
#[path = "tests/run.rs"]
mod tests;

/// The longest the loop awaits one fan write or one tach read. Both calls
/// must end inside one `CONTROL_INTERVAL`, so a call that does not return
/// cannot stop the next pass of the loop.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_millis(250);

/// Whether the call before was late, so a warning shows once for each
/// outage.
struct Outage(bool);

impl Outage {
    /// Await `call` for at most `CALL_TIMEOUT`, and give `None` if it is
    /// late.
    async fn bound<R>(
        &mut self,
        warning: &str,
        call: impl core::future::Future<Output = R>,
    ) -> Option<R> {
        let output = with_timeout(CALL_TIMEOUT, call).await.ok();
        if output.is_none() && !self.0 {
            warn!("cooling: {}", warning);
        }
        self.0 = output.is_none();
        output
    }
}

/// The fan and the tach, each awaited for at most `CALL_TIMEOUT`.
struct BoundedIo<F, T> {
    fan: F,
    tach: T,
    fan_outage: Outage,
    tach_outage: Outage,
}

impl<F: FanOutput, T> BoundedIo<F, T> {
    fn new(fan: F, tach: T) -> Self {
        Self {
            fan,
            tach,
            fan_outage: Outage(false),
            tach_outage: Outage(false),
        }
    }

    /// Write `pwm` to the fan. A write that is late is dropped, and the
    /// loop writes the duty again on its next pass.
    async fn write(&mut self, pwm: FanPwm) {
        self.fan_outage
            .bound("the fan write was late", self.fan.set_pwm(pwm))
            .await;
    }

    /// Read the tach. A read that is late gives speeds of 0, as a tach
    /// that does not answer does.
    async fn read<const N: usize>(&mut self) -> [FanRpm; N]
    where
        T: TachReader<N>,
    {
        self.tach_outage
            .bound("the tach read was late", self.tach.read_rpms())
            .await
            .unwrap_or([FanRpm::from_rpm(0); N])
    }
}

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
        pid_source: pid.map(|input| input.target.source),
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
        for (role, temp) in [("measured", input.measured), ("target", input.target.temp)] {
            metric!("pid_temperature_celsius", temp)
                .label(TYPE_LABEL, role)
                .try_push();
        }
    }
    for source in [Source::Chip, Source::Hashboard] {
        for statistic in [Statistic::Max, Statistic::Mean] {
            let followed = pid.is_some_and(|input| {
                (input.target.source, input.target.statistic) == (source, statistic)
            });
            metric!("pid_source", Flag(followed))
                .label("source", source.as_str())
                .label(STAT_LABEL, statistic.as_str())
                .try_push();
        }
    }
}

/// Push the conductance from the heatsink to the air at the present duty,
/// which the heat balance holds while it drives the fan. It has no push
/// in another state or before the balance has one, so the series leaves
/// the exposition when its TTL passes.
fn publish_balance(conductance: Option<ThermalConductance>) {
    let Some(conductance) = conductance else {
        return;
    };
    metric!("cooling_conductance_wpc", conductance).try_push();
}

/// The power of the hashboard rail that the balance can use: one that
/// the supply measured in its last round. A round whose read failed
/// carries the power of an earlier one under `sensor_fault`.
fn usable_power(reading: Option<PsuReading>) -> Option<Power> {
    reading
        .filter(|reading| !reading.sensor_fault)
        .map(|reading| reading.output_power)
}

/// What the PSU says of the rail, as a free function because the handle
/// is a type of another crate. A board with no PSU task reads
/// [`Rail::On`], so a board that nothing vouches for keeps its cooling.
fn rail(psu: PsuHandle) -> Rail {
    if psu.is_rail_cut() {
        return Rail::Cut;
    }
    Rail::On
}

/// Run the cooling loop forever.
///
/// The loop selects between the next reading of the thermal task and
/// its own `CONTROL_INTERVAL` tick. The tick is the cadence of a fixed
/// duty and of the tach, and it bounds how late the loop takes the rail
/// of the PSU, the dangerous temperature flag and the end of the hold
/// after a rail cut, which every wake takes. Each wake is one event for the
/// `FanMachine`, which holds the states and their transitions.
pub async fn run_cooling<F, T, const N: usize>(
    fan: F,
    tach: T,
    runner: &mut Runner,
    thermal_handle: ThermalHandle,
    psu_handle: PsuHandle,
    config_handle: ConfigHandle,
    tuning: PidTuning,
) -> !
where
    F: FanOutput,
    T: TachReader<N>,
{
    let mut config_subscription = config_handle.subscribe();
    let mut cooling = Cooling::new(&config_handle.current().await, tuning);

    let tach_labels = T::LABELS;

    let mut io = BoundedIo::new(fan, tach);

    // Published at once, so the display shows fan state from boot.
    io.write(cooling.pwm()).await;

    let mut last_rpms = io.read().await;
    publish_state(runner, cooling.pwm(), None, &last_rpms, &tach_labels);
    log_cooling("cooling: started", cooling.config());
    // The stored config holds no gain, so this line is the only place
    // an operator reads the tuning the loop runs on.
    info!("cooling: tuning {:?}", Debug2Format(&tuning));

    let mut subscription = thermal_handle.subscribe_pid_temperature();
    let mut ticker = Ticker::every(CONTROL_INTERVAL);
    loop {
        let event = select(subscription.changed(), ticker.next()).await;
        let now = Instant::now();

        if let Some(updated) = config_subscription.try_changed() {
            cooling.reconfigure(&updated, now).await;
        }
        // Before the flag, so a rail that comes on under a set flag ends
        // in `Dangerous` on this wake.
        cooling.on_rail(rail(psu_handle), now).await;
        let pwm = if thermal_handle.is_dangerous() {
            cooling.on_danger(now).await
        } else {
            match &event {
                Either::First(reading) => {
                    let power = usable_power(psu_handle.current());
                    cooling
                        .on_reading(*reading, power, thermal_handle.ambient(), now)
                        .await
                }
                Either::Second(()) => cooling.on_tick(now).await,
            }
        };
        // The fan is commanded first, so the duty does not wait on the
        // tach read.
        io.write(pwm).await;
        // Once per control tick, so the edge count has a fixed window;
        // see `TachReader`.
        if let Either::Second(()) = event {
            last_rpms = io.read().await;
        }
        publish_state(runner, pwm, cooling.pid_input(), &last_rpms, &tach_labels);
        publish_balance(cooling.conductance());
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
            psu_handle: ubos_psu::Handle,
            config_handle: ubos_config::Handle,
            tuning: ubos_cooling::PidTuning,
        ) -> ! {
            ubos_cooling::run_cooling(
                fan,
                tach,
                &mut runner,
                thermal_handle,
                psu_handle,
                config_handle,
                tuning,
            )
            .await
        }
    };
}
