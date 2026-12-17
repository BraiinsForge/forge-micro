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

//! The LCD of a front panel: a 480x320 controller that takes the MIPI DCS
//! command set over a write-only SPI bus.

/// The code of a MIPI DCS command.
pub type Command = u8;
/// A byte of the parameters of a MIPI DCS command.
pub type Param = u8;

/// The MIPI DCS command that sets the scan order and the color order.
const SET_ADDRESS_MODE: Command = 0x36;
/// The parameter of [`SET_ADDRESS_MODE`] for rows and columns exchanged,
/// which is landscape, in BGR color order.
const LANDSCAPE_BGR: Param = 0x28;
/// The MIPI DCS command that inverts every pixel.
const ENTER_INVERT_MODE: Command = 0x21;

/// What sets one LCD controller apart from another.
pub struct LcdDescriptor {
    /// The format in which the driver sends each pixel.
    pub pixel_format: PixelFormat,
    /// The commands between sleep-out and display-on, each with its
    /// parameters.
    pub init: &'static [(Command, &'static [Param])],
}

/// The format of the pixels the controller takes over the bus. The
/// discriminant is the parameter of the MIPI DCS `set_pixel_format`.
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum PixelFormat {
    /// 16 bits a pixel, in two bytes.
    Rgb565 = 0x55,
}

/// The ST7365P, mounted landscape. Its IPS panel shows true colors only
/// when inverted.
pub const ST7365P: LcdDescriptor = LcdDescriptor {
    pixel_format: PixelFormat::Rgb565,
    init: &[
        (SET_ADDRESS_MODE, &[LANDSCAPE_BGR]),
        (ENTER_INVERT_MODE, &[]),
    ],
};
