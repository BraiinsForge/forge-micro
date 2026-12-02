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

//! The errors of the chip-control operations of the miner.

use embedded_io::ErrorKind;
use ubos_core::units::Frequency;
use ubos_psu::PsuFailure;

#[cfg(test)]
#[path = "../tests/error.rs"]
mod tests;

/// Error type for chip-control operations. `Serial` wraps the
/// `embedded_io` error kind, so a caller is not coupled to the serial
/// actor's types.
#[derive(Debug)]
pub enum MinerError {
    /// The serial actor returned an error on a control operation.
    Serial(ErrorKind),
    /// The PSU rejected a voltage or enable/disable command. The
    /// payload is the cause without the bus error, so the caller is
    /// not generic over the bus of the board.
    Psu(PsuFailure),
    /// The chain driver rejected a frequency outside the chip's range.
    UnsupportedFrequency(Frequency),
}

ubos_events::cause! {
    /// Which part refused a tuner plan, one word for each variant of
    /// [`MinerError`].
    pub enum PlanFailure {
        Serial = "serial",
        Psu = "psu",
        Frequency = "frequency",
    }
}

impl From<&MinerError> for PlanFailure {
    fn from(error: &MinerError) -> Self {
        match error {
            MinerError::Serial(_) => PlanFailure::Serial,
            MinerError::Psu(_) => PlanFailure::Psu,
            MinerError::UnsupportedFrequency(_) => PlanFailure::Frequency,
        }
    }
}

impl From<ubos_asic::ChipError> for MinerError {
    fn from(error: ubos_asic::ChipError) -> Self {
        match error {
            ubos_asic::ChipError::UnsupportedFrequency(freq) => {
                MinerError::UnsupportedFrequency(freq)
            }
            // A refused host baud switch is a serial-line failure; the
            // rate itself is already logged by the transport.
            ubos_asic::ChipError::BaudSwitch(_) => MinerError::Serial(ErrorKind::Other),
        }
    }
}

impl From<embedded_io::ErrorKind> for MinerError {
    fn from(kind: embedded_io::ErrorKind) -> Self {
        MinerError::Serial(kind)
    }
}

#[cfg(feature = "defmt")]
impl defmt::Format for MinerError {
    fn format(&self, f: defmt::Formatter) {
        match self {
            MinerError::Serial(kind) => {
                defmt::write!(f, "Serial({:?})", defmt::Debug2Format(kind));
            }
            MinerError::Psu(kind) => {
                defmt::write!(f, "Psu({:?})", defmt::Debug2Format(kind));
            }
            MinerError::UnsupportedFrequency(freq) => {
                defmt::write!(f, "UnsupportedFrequency({} kHz)", freq.khz());
            }
        }
    }
}
