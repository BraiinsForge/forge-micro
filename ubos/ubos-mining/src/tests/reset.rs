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
//! the reset cycle leaves on the pin.

use core::convert::Infallible;

use embassy_futures::block_on;
use embedded_hal::digital::{ErrorType, OutputPin};

use super::{OutputResetPin, ResetPin};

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
