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

//! Tests for [`wait_for_hold`] over a fake button, stepped one sample at
//! a time on `embassy_time::MockDriver`.
//!
//! Each test polls the future by hand and moves the clock one poll
//! interval between polls, so a test names the exact sample on which the
//! hold resolves. The mock clock is one for the process, so each test
//! runs in a process of its own.

use core::cell::Cell;
use core::future::Future;
use core::pin::{Pin, pin};
use core::task::{Context, Waker};

use embassy_time::{Duration, MockDriver};
use embedded_hal::digital::{ErrorKind, ErrorType, InputPin};
use rusty_fork::rusty_fork_test;

use super::{HoldConfig, wait_for_hold};

/// The interval between two samples of the fake button.
const POLL: Duration = Duration::from_millis(10);

/// The samples that follow the one that sees the press before the hold
/// has elapsed.
const HOLD_SAMPLES: u32 = 5;

/// The unbroken hold the tests ask for.
const HOLD: Duration = Duration::from_millis(POLL.as_millis() * HOLD_SAMPLES as u64);

/// The samples a test takes to show that a state never triggers, several
/// times the hold.
const LONG_SAMPLES: u32 = HOLD_SAMPLES * 4;

/// A pulled-up momentary button, the usual wiring.
const ACTIVE_LOW: HoldConfig = HoldConfig {
    poll: POLL,
    hold: HOLD,
    active_low: true,
};

/// What the fake line answers to a level read.
#[derive(Clone, Copy)]
enum Line {
    Low,
    High,
    Fault,
}

/// A button whose line the test sets between samples.
struct FakeButton<'a>(&'a Cell<Line>);

impl ErrorType for FakeButton<'_> {
    type Error = ErrorKind;
}

impl InputPin for FakeButton<'_> {
    fn is_high(&mut self) -> Result<bool, ErrorKind> {
        self.is_low().map(|low| !low)
    }

    fn is_low(&mut self) -> Result<bool, ErrorKind> {
        match self.0.get() {
            Line::Low => Ok(true),
            Line::High => Ok(false),
            Line::Fault => Err(ErrorKind::Other),
        }
    }
}

/// Poll `wait` once and answer whether the hold resolved.
fn resolved(wait: &mut Pin<&mut impl Future<Output = ()>>) -> bool {
    wait.as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_ready()
}

/// Move the clock one poll interval, so `wait` takes one more sample, and
/// answer whether the hold resolved on it.
fn sample(wait: &mut Pin<&mut impl Future<Output = ()>>) -> bool {
    MockDriver::get().advance(POLL);
    resolved(wait)
}

/// Take `count` samples and answer whether the hold resolved on any.
fn any_sample_resolves(wait: &mut Pin<&mut impl Future<Output = ()>>, count: u32) -> bool {
    (0..count).any(|_| sample(wait))
}

rusty_fork_test! {
    #[test]
    fn line_pressed_since_entry_never_triggers() {
        let line = Cell::new(Line::Low);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        assert!(!any_sample_resolves(&mut wait, LONG_SAMPLES));
    }

    #[test]
    fn line_that_fails_to_read_never_triggers() {
        let line = Cell::new(Line::Fault);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        assert!(!any_sample_resolves(&mut wait, LONG_SAMPLES));
    }

    #[test]
    fn read_fault_during_a_hold_abandons_the_press() {
        let line = Cell::new(Line::High);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        line.set(Line::Low);
        assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES));
        line.set(Line::Fault);
        assert!(!sample(&mut wait));
        line.set(Line::Low);
        // The press after the fault is a fresh one, so the sample that
        // would have ended the first hold only arms it.
        assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES));
    }

    #[test]
    fn release_before_the_hold_elapses_abandons_the_press() {
        let line = Cell::new(Line::High);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        // Two presses, each one sample short of the hold, are together
        // longer than the hold and still do not trigger.
        for _ in 0..2 {
            line.set(Line::Low);
            assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES));
            line.set(Line::High);
            assert!(!sample(&mut wait));
        }
    }

    #[test]
    fn unbroken_hold_resolves_on_the_sample_that_completes_it() {
        let line = Cell::new(Line::High);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        line.set(Line::Low);
        // The first sample sees the press and starts the hold.
        assert!(!sample(&mut wait));
        assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES - 1));
        assert!(sample(&mut wait));
    }

    #[test]
    fn press_held_through_entry_triggers_after_a_release_and_a_fresh_hold() {
        let line = Cell::new(Line::Low);
        let mut button = FakeButton(&line);
        let mut wait = pin!(wait_for_hold(&mut button, ACTIVE_LOW));
        assert!(!resolved(&mut wait));
        assert!(!any_sample_resolves(&mut wait, LONG_SAMPLES));
        line.set(Line::High);
        assert!(!sample(&mut wait));
        line.set(Line::Low);
        assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES));
        assert!(sample(&mut wait));
    }

    #[test]
    fn active_high_button_triggers_on_a_high_line_and_rests_on_a_low_one() {
        let line = Cell::new(Line::Low);
        let mut button = FakeButton(&line);
        let active_high = HoldConfig {
            active_low: false,
            ..ACTIVE_LOW
        };
        let mut wait = pin!(wait_for_hold(&mut button, active_high));
        assert!(!resolved(&mut wait));
        assert!(!any_sample_resolves(&mut wait, LONG_SAMPLES));
        line.set(Line::High);
        assert!(!any_sample_resolves(&mut wait, HOLD_SAMPLES));
        assert!(sample(&mut wait));
    }
}
