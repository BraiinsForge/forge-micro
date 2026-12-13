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

//! TMP102 I2C temperature sensor driver.
//!
//! The part powers on in continuous-conversion mode at 4 Hz with 12-bit
//! resolution, so a read-only user needs no configuration write.

use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::index::HashboardIndex;
use ubos_core::units::Temperature;

use crate::Readings;
use crate::sensor::add_source;
use ubos_thermal::TempSource;

#[cfg(test)]
#[path = "tests/tmp102.rs"]
mod tests;

/// Power-on reset selects this register, so a plain two-byte read also
/// works while nothing has moved the pointer.
const REG_TEMPERATURE: u8 = 0x00;

/// The lowest reading accepted. The part measures down to −40 °C, and the
/// floor sits 15 °C under that so a valid reading near the limit is kept
/// while a glitched word that decodes far below it is refused.
const MIN_TEMPERATURE: Temperature = Temperature::from_millicelsius(-55_000);
/// The highest reading accepted. It sits above the positive full scale of
/// the register, so every hot word is kept: a part past the 125 °C it
/// measures is on a board that is too hot, and the thermal task must see it.
const MAX_TEMPERATURE: Temperature = Temperature::from_millicelsius(150_000);

/// The word a bus reads when the part acknowledges and then drives no data
/// bit, because an idle data line is pulled high. The part never sends it,
/// as it holds the low four bits of the register at zero, and it would
/// decode to a reading just under 0 °C that hides a dead sensor.
const UNDRIVEN_WORD: [u8; 2] = [0xFF; 2];

/// LSB is 0.0625 °C = 62.5 m°C, encoded as 125/2 to stay in integer math.
const MILLICELSIUS_NUMERATOR: i32 = 125;
const MILLICELSIUS_DENOMINATOR: i32 = 2;

/// One sensor with a single channel and a 0.0625 °C step: its address and what
/// it measures.
#[derive(Clone, Copy)]
pub struct Tmp102 {
    pub(crate) address: SevenBitAddress,
    /// What the sensor's own channel measures.
    pub(crate) local: TempSource,
}

impl Tmp102 {
    /// The sensor at `address` that measures the hashboard on `chain`.
    /// The source of its readings carries the same address, so a board
    /// states it once.
    #[must_use]
    pub const fn hashboard(chain: u8, address: SevenBitAddress) -> Self {
        let chain = HashboardIndex(chain);
        Self {
            address,
            local: TempSource::Hashboard { chain, address },
        }
    }

    /// What the sensor's own channel measures.
    #[must_use]
    pub const fn local(&self) -> TempSource {
        self.local
    }

    /// Read the temperature register once.
    ///
    /// # Errors
    ///
    /// [`Error::I2c`] when the transfer fails, [`Error::Undriven`] for a
    /// word of all ones, and [`Error::OutOfRange`] for a value outside
    /// the range the part is rated for.
    pub async fn read_temperature<I, E>(&self, i2c: &mut I) -> Result<Temperature, Error<E>>
    where
        I: I2c<Error = E>,
    {
        let mut buffer = [0u8; 2];
        i2c.write_read(self.address, &[REG_TEMPERATURE], &mut buffer)
            .await
            .map_err(Error::I2c)?;
        if buffer == UNDRIVEN_WORD {
            return Err(Error::Undriven);
        }
        let temperature: Temperature = RawTmp102(buffer).into();
        if !(MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&temperature) {
            return Err(Error::OutOfRange(temperature));
        }
        Ok(temperature)
    }

    /// Read the temperature as what [`local`](Self::local) names, or the
    /// fault that kept it from one.
    pub async fn read_temperatures<I: I2c>(&self, i2c: &mut I) -> Readings<I::Error> {
        [add_source(self.local, self.read_temperature(i2c).await)]
            .into_iter()
            .collect()
    }
}

/// Why a read of the sensor gave no temperature.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus transfer failed, with the error of the bus.
    I2c(E),
    /// The decoded value, which is outside the range the part is rated for.
    OutOfRange(Temperature),
    /// Every bit read as one, so no part drove the bus.
    Undriven,
}

/// The 16-bit big-endian temperature register as read from the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawTmp102(pub(crate) [u8; 2]);

/// The 12-bit value sits left-justified in the 16-bit word, so the
/// arithmetic shift sign-extends it and discards the four padding bits,
/// which are zero in 12-bit mode.
impl From<RawTmp102> for Temperature {
    fn from(raw: RawTmp102) -> Self {
        let raw12 = i16::from_be_bytes(raw.0) >> 4;
        Self::from_millicelsius(
            i32::from(raw12) * MILLICELSIUS_NUMERATOR / MILLICELSIUS_DENOMINATOR,
        )
    }
}
