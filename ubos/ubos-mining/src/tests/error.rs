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

//! The errors the miner narrows from the chip driver and from the PSU.

use embedded_io::ErrorKind;
use ubos_asic::ChipError;
use ubos_core::units::Frequency;
use ubos_psu::{Error as PsuError, StatusFlags};

use super::{MinerError, PsuErrorKind};

#[test]
fn each_psu_error_keeps_its_kind() {
    let cases: [(PsuError<()>, PsuErrorKind); 6] = [
        (PsuError::Bus(()), PsuErrorKind::Bus),
        (
            PsuError::InitFailed(embedded_hal::i2c::ErrorKind::Other),
            PsuErrorKind::InitFailed,
        ),
        (PsuError::OutOfRange, PsuErrorKind::OutOfRange),
        (PsuError::Fault(StatusFlags::default()), PsuErrorKind::Fault),
        (PsuError::Terminated, PsuErrorKind::Terminated),
        (PsuError::Timeout, PsuErrorKind::Timeout),
    ];
    for (error, kind) in cases {
        assert_eq!(PsuErrorKind::from(error), kind);
    }
}

#[test]
fn chip_errors_become_a_frequency_or_a_serial_error() {
    let frequency = Frequency::from_khz(1);
    assert!(matches!(
        MinerError::from(ChipError::UnsupportedFrequency(frequency)),
        MinerError::UnsupportedFrequency(refused) if refused == frequency
    ));
    assert!(matches!(
        MinerError::from(ChipError::BaudSwitch(115_200)),
        MinerError::Serial(ErrorKind::Other)
    ));
    assert!(matches!(
        MinerError::from(ErrorKind::TimedOut),
        MinerError::Serial(ErrorKind::TimedOut)
    ));
}
