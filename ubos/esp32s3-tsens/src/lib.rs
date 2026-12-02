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

//! ESP32-S3 internal temperature sensor (TSENS) driver.
//!
//! esp-hal 1.0.0 does not expose TSENS for the ESP32-S3, so this crate
//! drives the sensor through the SENS PAC peripheral directly. The
//! register sequence comes from esp-idf v4.4
//! `components/driver/esp32s3/rtc_tempsensor.c`, and the conversion
//! formula and range table from esp-idf v5.4
//! `components/hal/esp32s3/include/hal/temperature_sensor_ll.h`.
//!
//! The SAR I2C analog block, regi2c bus block 0x69, is shared with the
//! Wi-Fi and Bluetooth radios, and a call to [`Tsens::new`] while a radio
//! is using regi2c can corrupt the DAC calibration register. Initialize
//! the temperature sensor before any radio comes up.

#![no_std]

mod range;
mod tsens;

pub use range::Range;
pub use tsens::Tsens;
