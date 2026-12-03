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

use core::convert::Infallible;
use core::pin::pin;
use core::task::{Context, Waker};

use embassy_futures::block_on;
use embassy_time::MockDriver;
use embedded_hal_async::i2c::SevenBitAddress;
use portable_atomic::{AtomicBool, Ordering};
use rusty_fork::rusty_fork_test;
use ubos_core::units::Temperature;
use ubos_events::{const_fnv1a, test_util};
use ubos_metrics::metrics::{MetricsStatics, run_ingest};
use ubos_thermal::{Reading, TempSource};

use super::*;
use crate::{ReadingError, Readings, SensorFault};

const ADDRESS: SevenBitAddress = 0x48;

const DOWN: u32 = const_fnv1a("sensor_down");
const RESTORED: u32 = const_fnv1a("sensor_restored");

/// Whether [`Removable`] gives a reading.
static PRESENT: AtomicBool = AtomicBool::new(true);

/// A driver of one channel that a test removes and returns through
/// [`PRESENT`].
struct Removable;

impl Sensor for Removable {
    type Error = Infallible;

    fn address(&self) -> SevenBitAddress {
        ADDRESS
    }

    async fn read(&mut self) -> Readings<Infallible> {
        let source = TempSource::Ambient;
        let result = if PRESENT.load(Ordering::Relaxed) {
            Ok(Reading {
                source,
                value: Temperature::from_celsius(25),
            })
        } else {
            Err(ReadingError {
                source,
                fault: SensorFault::Undriven,
            })
        };
        Readings::from_iter([result])
    }
}

/// Sample `sensor` once each [`SAMPLE_INTERVAL`] for `time`, with the
/// driver present or removed.
fn sample_for(sensor: &mut TempSensor<Removable>, present: bool, time: Duration) {
    PRESENT.store(present, Ordering::Relaxed);
    for _ in 0..time.as_secs() / SAMPLE_INTERVAL.as_secs() {
        MockDriver::get().advance(SAMPLE_INTERVAL);
        block_on(sensor.sample());
    }
}

/// Series slots of the store of a test.
const MAX_METRICS: usize = 16;

/// Bytes of the exposition of a test.
const METRICS_RESPONSE_BYTES: usize = 1024;

/// Pushes the channel holds between two polls of the ingest task.
const METRICS_CHANNEL_DEPTH: usize = 16;

static METRICS_STATICS: MetricsStatics<MAX_METRICS, METRICS_RESPONSE_BYTES, METRICS_CHANNEL_DEPTH> =
    MetricsStatics::new();

// Each test takes the one handle of thermal, so each runs in a process
// of its own.
rusty_fork_test! {
    #[test]
    fn a_sample_submits_the_reading_of_its_driver() {
        let (taken, thermal) = Handle::take();
        let mut sensor = TempSensor::new(Removable, thermal);
        block_on(sensor.sample());
        let expected = Reading {
            source: TempSource::Ambient,
            value: Temperature::from_celsius(25),
        };
        assert_eq!(taken.try_take_submitted(), Some(expected));
    }

    #[test]
    fn a_sensor_that_stays_silent_records_one_event_and_its_return_one_more() {
        MockDriver::get().reset();
        test_util::install();
        let (_taken, thermal) = Handle::take();
        let mut sensor = TempSensor::new(Removable, thermal);
        sample_for(&mut sensor, true, SAMPLE_INTERVAL);
        sample_for(&mut sensor, false, OUTAGE_AFTER);
        assert_eq!(test_util::codes_after(0), [0u32; 0], "the outage is too short yet");
        sample_for(&mut sensor, false, OUTAGE_AFTER);
        assert_eq!(test_util::codes_after(0), [DOWN]);
        sample_for(&mut sensor, true, OUTAGE_AFTER);
        assert_eq!(test_util::codes_after(0), [DOWN], "the return is too short yet");
        sample_for(&mut sensor, true, OUTAGE_AFTER);
        assert_eq!(test_util::codes_after(0), [DOWN, RESTORED]);
    }

    #[test]
    fn a_down_sensor_that_fails_before_its_return_is_long_records_no_event() {
        MockDriver::get().reset();
        test_util::install();
        let (_taken, thermal) = Handle::take();
        let mut sensor = TempSensor::new(Removable, thermal);
        sample_for(&mut sensor, false, OUTAGE_AFTER + OUTAGE_AFTER);
        for _ in 0..3 {
            sample_for(&mut sensor, true, OUTAGE_AFTER);
            sample_for(&mut sensor, false, SAMPLE_INTERVAL);
        }
        assert_eq!(test_util::codes_after(0), [DOWN]);
    }

    #[test]
    fn a_sensor_that_reads_before_the_outage_is_long_records_no_event() {
        MockDriver::get().reset();
        test_util::install();
        let (_taken, thermal) = Handle::take();
        let mut sensor = TempSensor::new(Removable, thermal);
        for _ in 0..3 {
            sample_for(&mut sensor, false, OUTAGE_AFTER);
            sample_for(&mut sensor, true, SAMPLE_INTERVAL);
        }
        assert_eq!(test_util::codes_after(0), [0u32; 0]);
    }

    #[test]
    fn a_sample_pushes_the_failures_and_the_outage_of_its_sensor() {
        MockDriver::get().reset();
        METRICS_STATICS.install();
        let (_taken, thermal) = Handle::take();
        let mut sensor = TempSensor::new(Removable, thermal);
        let mut ingest = pin!(run_ingest(&METRICS_STATICS));
        let mut cx = Context::from_waker(Waker::noop());
        // The series of a sample are read after its ingest, so each
        // sample is one poll of the ingest task.
        let mut exposition = |sensor: &mut TempSensor<Removable>, present, time: Duration| {
            for _ in 0..time.as_secs() / SAMPLE_INTERVAL.as_secs() {
                sample_for(sensor, present, SAMPLE_INTERVAL);
                let _ = ingest.as_mut().poll(&mut cx);
            }
            // An epoch offset of 0 is a clock that is not set, so a line
            // ends with its value.
            let rendered = block_on(METRICS_STATICS.render(0));
            std::string::String::from_utf8(rendered.as_bytes().to_vec())
                .expect("the exposition is text")
        };

        let text = exposition(&mut sensor, true, SAMPLE_INTERVAL);
        assert!(text.contains("temperature_sensor_failures{id=\"0x48\"} 0\n"), "in:\n{text}");
        assert!(text.contains("temperature_sensor_down{id=\"0x48\"} 0\n"), "in:\n{text}");

        let text = exposition(&mut sensor, false, OUTAGE_AFTER + SAMPLE_INTERVAL);
        let failures = OUTAGE_AFTER.as_secs() / SAMPLE_INTERVAL.as_secs() + 1;
        assert!(
            text.contains(&std::format!("temperature_sensor_failures{{id=\"0x48\"}} {failures}\n")),
            "in:\n{text}"
        );
        assert!(text.contains("temperature_sensor_down{id=\"0x48\"} 1\n"), "in:\n{text}");
    }
}
