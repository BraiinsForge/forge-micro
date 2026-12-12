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

//! A sensor as the temperature task samples it.
//!
//! [`TempSensor`] wraps one driver. Each [`sample`](ReadingSource::sample)
//! reads the driver, submits the readings through the [`Handle`] and
//! counts a sample that gave none. A sensor that gives no reading for
//! [`OUTAGE_AFTER`] is down: the sensor records one event then and one
//! more when it has read again for as long, so a read that fails or
//! answers now and then records nothing and shows in the count of its
//! series.
//!
//! A sensor of several channels reads while one of them does, so a
//! channel that fails alone records no event. No read logs above debug:
//! the event of the outage is what an operator sees.
//!
//! # Series
//!
//! A sensor pushes two state series on each sample:
//!
//! | Series | Value |
//! |--------|-------|
//! | `temperature_sensor_failures{id="0x48"}` | the samples since boot in which no channel of the sensor gave a reading |
//! | `temperature_sensor_down{id="0x48"}` | 1 from when the sensor is down until it has read again for [`OUTAGE_AFTER`], 0 otherwise |
//!
//! `id` is the I2C address of the sensor in hex, and an event shows the
//! same address in decimal. The sensor records `sensor_down` when the
//! second series becomes 1 and `sensor_restored` when it becomes 0
//! again.
//!
//! The sensor of a PSU has neither series, because the PSU task reads
//! it and it is no [`TempSensor`]. The events `psu_temperature_lost` and
//! `psu_temperature_restored` report its outage.

use embassy_time::{Duration, Instant, with_timeout};
use ubos_logging::{Debug2Format, debug};
use ubos_metrics::catalog::ID_LABEL;
use ubos_metrics::consts::Metrics;
use ubos_metrics::metric;
use ubos_metrics::value::{Count, Flag};
use ubos_thermal::{Handle, SAMPLE_INTERVAL};

use crate::{ReadingSource, Sensor, events};

#[cfg(test)]
#[path = "tests/temp_sensor.rs"]
mod tests;

/// The longest that the read of one sensor may take. A sensor that does not
/// answer in this time is passed over, so it cannot stop the reads of the
/// sensors behind it.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_millis(250);

/// How long a sensor gives no reading before it is down, and how long a
/// sensor that is down reads before it is restored. A rail that cycles or
/// a bus that recovers ends well inside it, so the event names a sensor
/// that an operator has to look at.
const OUTAGE_AFTER: Duration = Duration::from_secs(60);

/// The series of a sensor leave the exposition when its task stops,
/// after the pushes that [`Metrics::TTL_INTERVALS`] allows to miss.
const SERIES_TTL: Duration = Metrics::ttl_of(SAMPLE_INTERVAL);

/// Whether the samples of a sensor give a reading.
#[derive(Clone, Copy)]
enum State {
    Reads,
    /// No sample gave a reading since `since`.
    Fails {
        since: Instant,
    },
    /// No sample gave a reading for [`OUTAGE_AFTER`].
    Down,
    /// The sensor is down, and every sample gave a reading since `since`.
    Recovers {
        since: Instant,
    },
}

/// One sensor of the temperature task: its driver, and what its samples
/// showed.
pub struct TempSensor<S> {
    sensor: S,
    thermal: Handle,
    /// How many samples gave no reading since boot.
    failures: u32,
    state: State,
}

impl<S: Sensor> TempSensor<S> {
    /// Sample `sensor`. Each reading goes to `thermal`.
    #[must_use]
    pub const fn new(sensor: S, thermal: Handle) -> Self {
        Self {
            sensor,
            thermal,
            failures: 0,
            state: State::Reads,
        }
    }

    /// Read the driver within [`READ_TIMEOUT`] and submit each reading.
    /// Returns whether a channel gave one.
    async fn read(&mut self) -> bool {
        let address = self.sensor.address();
        let Ok(readings) = with_timeout(READ_TIMEOUT, self.sensor.read()).await else {
            debug!(
                "temperature: {:#x} gave no answer in {} ms",
                address,
                READ_TIMEOUT.as_millis()
            );
            return false;
        };
        let mut read = false;
        for result in readings {
            match result {
                Ok(reading) => {
                    self.thermal.submit(reading);
                    read = true;
                }
                Err(error) => debug!(
                    "temperature: {:?} {:#x} error: {:?}",
                    Debug2Format(&error.source),
                    address,
                    Debug2Format(&error.fault),
                ),
            }
        }
        read
    }

    /// Take one sample that gave a reading, which starts the end of an
    /// outage or completes it.
    fn reads(&mut self) {
        let now = Instant::now();
        match self.state {
            State::Down => self.state = State::Recovers { since: now },
            State::Recovers { since } if now.saturating_duration_since(since) >= OUTAGE_AFTER => {
                self.state = State::Reads;
                events::sensor_restored(self.sensor.address());
            }
            State::Recovers { .. } => {}
            State::Reads | State::Fails { .. } => self.state = State::Reads,
        }
    }

    /// Take one sample that gave no reading, which starts an outage or
    /// lengthens it.
    fn fails(&mut self) {
        self.failures = self.failures.saturating_add(1);
        let now = Instant::now();
        match self.state {
            State::Reads => self.state = State::Fails { since: now },
            State::Fails { since } if now.saturating_duration_since(since) >= OUTAGE_AFTER => {
                self.state = State::Down;
                events::sensor_down(self.sensor.address());
            }
            State::Recovers { .. } => self.state = State::Down,
            State::Fails { .. } | State::Down => {}
        }
    }

    /// Push the count of failed samples and whether the sensor is down,
    /// or drop them when the metrics channel is full. The next sample
    /// pushes both again.
    fn publish(&self) {
        let address = self.sensor.address();
        metric!(
            "temperature_sensor_failures",
            Count(u64::from(self.failures))
        )
        .label(ID_LABEL, format_args!("{address:#04x}"))
        .state(SERIES_TTL)
        .try_push();
        metric!(
            "temperature_sensor_down",
            Flag(matches!(self.state, State::Down | State::Recovers { .. }))
        )
        .label(ID_LABEL, format_args!("{address:#04x}"))
        .state(SERIES_TTL)
        .try_push();
    }
}

impl<S: Sensor> ReadingSource for TempSensor<S> {
    async fn sample(&mut self) {
        if self.read().await {
            self.reads();
        } else {
            self.fails();
        }
        self.publish();
    }
}
