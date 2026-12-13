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

//! The reset line that one GPIO output drives: the level each half of
//! the reset cycle leaves on the pin. The reset and mode pair: the levels
//! each call writes, in the order across both lines.

use core::cell::RefCell;
use core::convert::Infallible;

use embassy_futures::block_on;
use embedded_hal::digital::{ErrorType, OutputPin};

use super::{ModeResetPin, OutputResetPin, ResetPin};

/// An output that keeps the last level written to it.
#[derive(Default)]
struct Level(Option<bool>);

impl ErrorType for Level {
    type Error = Infallible;
}

impl OutputPin for Level {
    fn set_low(&mut self) -> Result<(), Infallible> {
        self.0 = Some(false);
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        self.0 = Some(true);
        Ok(())
    }
}

#[test]
fn reset_holds_the_line_low_and_release_drives_it_high() {
    let mut line = OutputResetPin::new(Level::default());

    block_on(line.enter_reset());
    assert_eq!(line.pin.0, Some(false));

    block_on(line.exit_reset());
    assert_eq!(line.pin.0, Some(true));
}

#[test]
fn entering_work_mode_leaves_a_plain_line_released() {
    let mut line = OutputResetPin::new(Level::default());
    block_on(line.exit_reset());

    block_on(line.enter_work_mode());

    assert_eq!(line.pin.0, Some(true));
}

/// One of the two lines of a [`ModeResetPin`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Mode,
    Reset,
}

use Line::{Mode, Reset};

/// Every level written to either line, in the order of the writes.
type Writes = RefCell<heapless::Vec<(Line, bool), 8>>;

/// An output that records each write in the log it shares with the
/// other line, so a test sees the order across the two.
struct Logged<'a> {
    line: Line,
    writes: &'a Writes,
}

impl Logged<'_> {
    fn write(&mut self, level: bool) {
        self.writes
            .borrow_mut()
            .push((self.line, level))
            .expect("more writes than a test makes");
    }
}

impl ErrorType for Logged<'_> {
    type Error = Infallible;
}

impl OutputPin for Logged<'_> {
    fn set_low(&mut self) -> Result<(), Infallible> {
        self.write(false);
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        self.write(true);
        Ok(())
    }
}

fn mode_reset_pin(writes: &Writes) -> ModeResetPin<Logged<'_>, Logged<'_>> {
    let line = |line| Logged { line, writes };
    ModeResetPin {
        mode: line(Mode),
        reset: line(Reset),
    }
}

#[test]
fn a_mode_reset_pair_holds_the_chain_in_reset_in_config_mode() {
    let writes = Writes::default();
    let mut lines = mode_reset_pin(&writes);

    block_on(lines.enter_reset());

    assert_eq!(*writes.borrow(), [(Mode, true), (Reset, false)]);
}

#[test]
fn a_mode_reset_pair_releases_the_chain_in_config_mode() {
    let writes = Writes::default();
    let mut lines = mode_reset_pin(&writes);

    block_on(lines.exit_reset());

    assert_eq!(*writes.borrow(), [(Mode, true), (Reset, true)]);
}

#[test]
fn work_mode_drops_the_mode_line_and_then_the_reset_line() {
    let writes = Writes::default();
    let mut lines = mode_reset_pin(&writes);
    block_on(lines.exit_reset());

    block_on(lines.enter_work_mode());

    assert_eq!(
        *writes.borrow(),
        [(Mode, true), (Reset, true), (Mode, false), (Reset, false)]
    );
}

#[test]
fn a_chain_that_hashes_returns_to_config_mode_before_its_reset() {
    let writes = Writes::default();
    let mut lines = mode_reset_pin(&writes);
    block_on(lines.exit_reset());
    block_on(lines.enter_work_mode());

    block_on(lines.enter_reset());

    assert_eq!(
        *writes.borrow(),
        [
            (Mode, true),
            (Reset, true),
            (Mode, false),
            (Reset, false),
            (Mode, true),
            (Reset, false),
        ]
    );
}
