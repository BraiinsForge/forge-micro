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

//! The temperature register of a TMP102, for a supply that carries one
//! as its own sensor.

use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::units::Temperature;

use crate::Error;

#[cfg(test)]
#[path = "tests/tmp102.rs"]
mod tests;

const REG_TEMPERATURE: u8 = 0x00;

/// The ends of the range that the part measures.
const MIN_TEMPERATURE: Temperature = Temperature::from_millicelsius(-55_000);
const MAX_TEMPERATURE: Temperature = Temperature::from_millicelsius(150_000);

/// The word that a bus with no part on it reads as.
const UNDRIVEN_WORD: [u8; 2] = [0xFF; 2];

/// One step of the 12-bit value is 62.5 millidegrees.
const MILLICELSIUS_NUMERATOR: i32 = 125;
const MILLICELSIUS_DENOMINATOR: i32 = 2;

/// Read the temperature of the part at `address`. A word that no part
/// drove and a value outside the range of the part are both
/// [`Error::OutOfRange`].
pub(crate) async fn read<I: I2c>(
    i2c: &mut I,
    address: SevenBitAddress,
) -> Result<Temperature, Error<I::Error>> {
    let mut word = [0u8; 2];
    i2c.write_read(address, &[REG_TEMPERATURE], &mut word)
        .await
        .map_err(Error::Bus)?;
    if word == UNDRIVEN_WORD {
        return Err(Error::OutOfRange);
    }
    // The 12-bit value sits left-justified in the word, so the arithmetic
    // shift extends its sign and drops the four padding bits.
    let steps = i16::from_be_bytes(word) >> 4;
    let temperature = Temperature::from_millicelsius(
        i32::from(steps) * MILLICELSIUS_NUMERATOR / MILLICELSIUS_DENOMINATOR,
    );
    if !(MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&temperature) {
        return Err(Error::OutOfRange);
    }
    Ok(temperature)
}
