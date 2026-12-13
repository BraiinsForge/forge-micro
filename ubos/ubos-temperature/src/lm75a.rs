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

//! LM75A / LM75B I2C temperature sensor driver.
//!
//! The two parts share a register layout and differ only in resolution,
//! 0.5 °C on the LM75A and 0.125 °C on the LM75B, so one driver reads
//! either.

use embedded_hal_async::i2c::{I2c, SevenBitAddress};
use ubos_core::index::HashboardIndex;
use ubos_core::units::Temperature;

use crate::Readings;
use crate::sensor::add_source;
use ubos_thermal::TempSource;

#[cfg(test)]
#[path = "tests/lm75a.rs"]
mod tests;

const REG_TEMPERATURE: u8 = 0x00;

/// Supported range of the part, exclusive of garbage readings on bus
/// errors that produce e.g. `0xff80`, which decodes to a plausible
/// −1°C, or `0x7fff`. The chip itself only reports −55..=125°C.
const MIN_TEMPERATURE: Temperature = Temperature::from_millicelsius(-55_000);
const MAX_TEMPERATURE: Temperature = Temperature::from_millicelsius(125_000);

/// The word a bus reads when the part acknowledges and then drives no data
/// bit, because an idle data line is pulled high. It is refused although a
/// part whose reserved low bits read as ones sends it at −0.125 °C, because
/// a dead sensor would otherwise read as just under 0 °C.
const UNDRIVEN_WORD: [u8; 2] = [0xFF; 2];

/// One sensor with a single channel and a 0.125 °C step: its address and what
/// it measures.
#[derive(Clone, Copy)]
pub struct Lm75a {
    pub(crate) address: SevenBitAddress,
    /// What the sensor's own channel measures.
    pub(crate) local: TempSource,
}

impl Lm75a {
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
        let temperature: Temperature = RawLm75a(buffer).into();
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
pub(crate) struct RawLm75a(pub(crate) [u8; 2]);

/// The high byte is signed whole degrees and the low byte's top 3 bits
/// are the fraction in 0.125 °C steps. The bottom 5 bits are reserved and
/// some clones leave noise there, so the mask is spelled out rather than
/// left to the shift.
impl From<RawLm75a> for Temperature {
    fn from(raw: RawLm75a) -> Self {
        let masked = [raw.0[0], raw.0[1] & 0xE0];
        let eighths = i16::from_be_bytes(masked) >> 5;
        Self::from_millicelsius(i32::from(eighths) * 125)
    }
}
