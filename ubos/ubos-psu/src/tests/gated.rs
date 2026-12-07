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

//! The order `GatedPsu` drives its enable lines and its inner supply
//! in, and what it does when the inner supply fails.

use core::cell::{Cell, RefCell};
use core::convert::Infallible;
use std::rc::Rc;

use crate::clock::BlockOnMock as _;
use embedded_hal::digital::{ErrorType, InputPin, OutputPin};

use super::*;
use rusty_fork::rusty_fork_test;

/// Every call the pins and the inner supply saw, in order.
type Log = Rc<RefCell<Vec<&'static str>>>;

/// The voltage the inner supply lands every command on.
const LANDED: Voltage = Voltage::from_mv(1200);
const INPUT_POWER: Power = Power::from_mw(40_000);
const OUTPUT_POWER: Power = Power::from_mw(36_000);
const OUTPUT_VOLTAGE: Voltage = Voltage::from_mv(1190);
const FEEDBACK_VOLTAGE: Voltage = Voltage::from_mv(1185);
const HEARTBEAT: Duration = Duration::from_secs(1);

/// An enable line that logs each level written to it.
struct Line {
    log: Log,
    high: &'static str,
    low: &'static str,
}

impl ErrorType for Line {
    type Error = Infallible;
}

impl OutputPin for Line {
    fn set_high(&mut self) -> Result<(), Infallible> {
        self.log.borrow_mut().push(self.high);
        Ok(())
    }

    fn set_low(&mut self) -> Result<(), Infallible> {
        self.log.borrow_mut().push(self.low);
        Ok(())
    }
}

/// A power-good input that logs each sample and reads one fixed level.
struct PowerGood {
    log: Log,
    high: bool,
}

impl ErrorType for PowerGood {
    type Error = Infallible;
}

impl InputPin for PowerGood {
    fn is_high(&mut self) -> Result<bool, Infallible> {
        self.log.borrow_mut().push("power good");
        Ok(self.high)
    }

    fn is_low(&mut self) -> Result<bool, Infallible> {
        self.is_high().map(|high| !high)
    }
}

/// An inner supply that logs its calls and fails every one on request.
struct Inner {
    log: Log,
    fails: bool,
    /// Makes the enable alone fail, as a supply that answers its status
    /// and then refuses the on command does.
    enable_fails: Cell<bool>,
}

impl Inner {
    fn call<T>(&self, name: &'static str, value: T) -> Result<T, Error<Infallible>> {
        self.log.borrow_mut().push(name);
        if self.fails {
            Err(Error::Timeout)
        } else {
            Ok(value)
        }
    }
}

impl PsuDriver for Inner {
    type BusError = Infallible;

    async fn enable(&self) -> Result<(), Error<Infallible>> {
        let result = self.call("inner enable", ());
        if self.enable_fails.get() {
            return Err(Error::Timeout);
        }
        result
    }
    async fn disable(&self) -> Result<(), Error<Infallible>> {
        self.call("inner disable", ())
    }
    async fn set_voltage(&self, _voltage: Voltage) -> Result<Voltage, Error<Infallible>> {
        self.call("set voltage", LANDED)
    }
    async fn read_input_power(&self) -> Result<Power, Error<Infallible>> {
        self.call("input power", INPUT_POWER)
    }
    async fn read_output_power(&self) -> Result<Power, Error<Infallible>> {
        self.call("output power", OUTPUT_POWER)
    }
    async fn read_output_voltage(&self) -> Result<Voltage, Error<Infallible>> {
        self.call("output voltage", OUTPUT_VOLTAGE)
    }
    async fn read_secondary_voltage(&self) -> Option<Result<Voltage, Error<Infallible>>> {
        Some(self.call("secondary voltage", FEEDBACK_VOLTAGE))
    }
    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Feedback
    }
    async fn read_status(&self) -> Result<StatusFlags, Error<Infallible>> {
        self.call("status", StatusFlags::default())
    }
    async fn model(&self) -> Option<ModelString> {
        let mut model = ModelString::new();
        let _ = model.push_str("fake");
        Some(model)
    }
    async fn heartbeat_interval(&self) -> Option<Duration> {
        Some(HEARTBEAT)
    }
    async fn heartbeat(&self) -> Result<(), Error<Infallible>> {
        self.call("heartbeat", ())
    }
    async fn terminate(&self) {
        self.log.borrow_mut().push("inner terminate");
    }
}

/// A supply behind two enable lines, with the log all of its parts
/// share.
fn gated(
    fails: bool,
    power_good: Option<bool>,
    inner_gate: InnerGate,
) -> (GatedPsu<Inner, Line, PowerGood, 2>, Log) {
    let log = Log::default();
    let lines = [
        Line {
            log: log.clone(),
            high: "first high",
            low: "first low",
        },
        Line {
            log: log.clone(),
            high: "second high",
            low: "second low",
        },
    ];
    let power_good = power_good.map(|high| PowerGood {
        log: log.clone(),
        high,
    });
    let inner = Inner {
        log: log.clone(),
        fails,
        enable_fails: Cell::new(false),
    };
    let psu = GatedPsu::new(
        inner,
        lines,
        power_good,
        Some(Duration::from_millis(1)),
        inner_gate,
    );
    (psu, log)
}

#[test]
fn enable_raises_the_lines_in_order_before_the_inner_supply() {
    let (psu, log) = gated(false, Some(true), InnerGate::DriveOperation);

    assert!(psu.enable().block_on_mock().is_ok());

    assert_eq!(
        *log.borrow(),
        [
            "status",
            "heartbeat",
            "first high",
            "second high",
            "inner enable",
            "power good"
        ]
    );
}

#[test]
fn enable_raises_no_line_when_the_status_read_fails() {
    let (psu, log) = gated(true, Some(true), InnerGate::DriveOperation);

    assert!(matches!(psu.enable().block_on_mock(), Err(Error::Timeout)));

    assert_eq!(*log.borrow(), ["status"]);
}

#[test]
fn enable_drops_the_lines_in_reverse_when_the_inner_enable_fails() {
    let (psu, log) = gated(false, Some(true), InnerGate::DriveOperation);
    psu.inner.enable_fails.set(true);

    assert!(matches!(psu.enable().block_on_mock(), Err(Error::Timeout)));

    assert_eq!(
        *log.borrow(),
        [
            "status",
            "heartbeat",
            "first high",
            "second high",
            "inner enable",
            "inner disable",
            "second low",
            "first low"
        ]
    );
}

rusty_fork_test! {
    #[test]
    fn enable_succeeds_and_records_an_event_when_power_good_reads_low() {
        ubos_events::test_util::install();
        let (psu, log) = gated(false, Some(false), InnerGate::PinsOnly);

        assert!(psu.enable().block_on_mock().is_ok());

        assert_eq!(
            *log.borrow(),
            [
                "status",
                "heartbeat",
                "first high",
                "second high",
                "power good"
            ]
        );
        assert_eq!(
            ubos_events::test_util::codes_after(0),
            [ubos_events::const_fnv1a("psu_power_good_low")]
        );
    }
}

#[test]
fn disable_drops_the_lines_in_reverse_after_the_inner_supply() {
    let (psu, log) = gated(false, None, InnerGate::DriveOperation);

    assert!(psu.disable().block_on_mock().is_ok());

    assert_eq!(*log.borrow(), ["inner disable", "second low", "first low"]);
}

#[test]
fn disable_drops_the_lines_when_the_inner_supply_fails() {
    let (psu, log) = gated(true, None, InnerGate::DriveOperation);

    assert!(matches!(psu.disable().block_on_mock(), Err(Error::Timeout)));

    assert_eq!(*log.borrow(), ["inner disable", "second low", "first low"]);
}

#[test]
fn pins_only_disable_leaves_the_inner_supply_alone() {
    let (psu, log) = gated(true, None, InnerGate::PinsOnly);

    assert!(psu.disable().block_on_mock().is_ok());

    assert_eq!(*log.borrow(), ["second low", "first low"]);
}

#[test]
fn terminate_drops_the_lines_before_the_inner_supply_ends() {
    let (psu, log) = gated(true, None, InnerGate::DriveOperation);

    psu.terminate().block_on_mock();

    assert_eq!(
        *log.borrow(),
        [
            "inner disable",
            "second low",
            "first low",
            "inner terminate"
        ]
    );
}

#[test]
fn pins_only_terminate_sends_no_inner_disable() {
    let (psu, log) = gated(false, None, InnerGate::PinsOnly);

    psu.terminate().block_on_mock();

    assert_eq!(
        *log.borrow(),
        ["second low", "first low", "inner terminate"]
    );
}

#[test]
fn every_other_call_reaches_the_inner_supply_unchanged() {
    let (psu, log) = gated(false, None, InnerGate::DriveOperation);

    assert_eq!(psu.set_voltage(LANDED).block_on_mock().ok(), Some(LANDED));
    assert_eq!(
        psu.read_input_power().block_on_mock().ok(),
        Some(INPUT_POWER)
    );
    assert_eq!(
        psu.read_output_power().block_on_mock().ok(),
        Some(OUTPUT_POWER)
    );
    assert_eq!(
        psu.read_output_voltage().block_on_mock().ok(),
        Some(OUTPUT_VOLTAGE)
    );
    assert_eq!(
        psu.read_secondary_voltage()
            .block_on_mock()
            .and_then(Result::ok),
        Some(FEEDBACK_VOLTAGE)
    );
    assert_eq!(psu.voltage_source(), VoltageSource::Feedback);
    assert!(psu.read_status().block_on_mock().is_ok());
    assert_eq!(psu.model().block_on_mock().as_deref(), Some("fake"));
    assert_eq!(psu.heartbeat_interval().block_on_mock(), Some(HEARTBEAT));
    assert!(psu.heartbeat().block_on_mock().is_ok());

    assert_eq!(
        *log.borrow(),
        [
            "set voltage",
            "input power",
            "output power",
            "output voltage",
            "secondary voltage",
            "status",
            "heartbeat"
        ]
    );
}
