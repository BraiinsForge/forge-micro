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
//!
//! The controller keeps the image in its own memory, so the driver holds no
//! framebuffer and each [`Lcd::fill`] sends one rectangle.

use core::convert::Infallible;
use core::iter;

use embassy_time::{Duration, Timer};
use embedded_graphics::pixelcolor::{Rgb565, Rgb888};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;
use embedded_hal::digital::OutputPin;
use embedded_hal_async::spi::SpiBus;

/// The code of a MIPI DCS command.
pub type Command = u8;
/// A byte of the parameters of a MIPI DCS command.
pub type Param = u8;

const EXIT_SLEEP_MODE: Command = 0x11;
const SET_DISPLAY_ON: Command = 0x29;
const SET_COLUMN_ADDRESS: Command = 0x2A;
const SET_PAGE_ADDRESS: Command = 0x2B;
const WRITE_MEMORY_START: Command = 0x2C;
const SET_PIXEL_FORMAT: Command = 0x3A;

/// The MIPI DCS command that sets the scan order and the color order.
const SET_ADDRESS_MODE: Command = 0x36;
/// The parameter of [`SET_ADDRESS_MODE`] for rows and columns exchanged,
/// which is landscape, in BGR color order.
const LANDSCAPE_BGR: Param = 0x28;
/// The MIPI DCS command that inverts every pixel.
const ENTER_INVERT_MODE: Command = 0x21;

/// The screen in pixels, landscape, the same for every controller that the
/// driver drives.
pub const SIZE: Size = Size::new(480, 320);

/// The controller ignores commands for this long after a reset or a
/// sleep-out.
const WAKE: Duration = Duration::from_millis(120);

/// One row of pixels, two bytes a pixel.
const LINE_BYTES: usize = SIZE.width as usize * 2;

/// The color of the screen where nothing is drawn, and under every
/// transparent pixel. It is fixed: to show another, draw an image that
/// covers the whole screen with no transparent pixel.
pub const BACKGROUND_COLOR: Rgb888 = Rgb888::BLACK;

/// Why a PNG did not reach the panel.
#[derive(Debug)]
pub enum PngError<E> {
    /// The PNG does not decode, or not into the buffer.
    Decode(minipng::Error),
    /// The image is larger than the screen.
    TooLarge,
    /// A transfer on the SPI bus failed.
    Spi(E),
}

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

/// The controller, its data/command select and its reset line.
pub struct Lcd<SPI, DC, RST> {
    spi: SPI,
    dc: DC,
    reset: RST,
    descriptor: &'static LcdDescriptor,
}

impl<SPI, DC, RST> Lcd<SPI, DC, RST>
where
    SPI: SpiBus,
    DC: OutputPin<Error = Infallible>,
    RST: OutputPin<Error = Infallible>,
{
    /// Takes the controller held in reset, with its chip select held low.
    pub fn new(spi: SPI, dc: DC, reset: RST, descriptor: &'static LcdDescriptor) -> Self {
        Self {
            spi,
            dc,
            reset,
            descriptor,
        }
    }

    /// Releases the reset, wakes the controller and turns the display on.
    ///
    /// # Errors
    ///
    /// Returns the SPI error if a command transfer fails.
    pub async fn init(&mut self) -> Result<(), SPI::Error> {
        let Ok(()) = self.reset.set_high();
        Timer::after(WAKE).await;
        self.command(EXIT_SLEEP_MODE, &[]).await?;
        Timer::after(WAKE).await;
        for (code, params) in self.descriptor.init {
            self.command(*code, params).await?;
        }
        self.command(SET_PIXEL_FORMAT, &[self.descriptor.pixel_format as Param])
            .await?;
        self.command(SET_DISPLAY_ON, &[]).await
    }

    /// Paints the whole screen in [`BACKGROUND_COLOR`].
    ///
    /// # Errors
    ///
    /// Returns the SPI error if a transfer fails.
    pub async fn clear(&mut self) -> Result<(), SPI::Error> {
        let screen = self.bounding_box();
        self.fill(screen, screen.points().map(|_| BACKGROUND_COLOR))
            .await
    }

    /// Decodes `png` into `buffer` and draws it in the middle of the
    /// screen, on [`BACKGROUND_COLOR`].
    ///
    /// # Errors
    ///
    /// Returns a [`PngError`] when the PNG does not decode into `buffer`,
    /// is larger than the screen, or a transfer fails.
    pub async fn draw_png(
        &mut self,
        png: &[u8],
        buffer: &mut [u8],
    ) -> Result<(), PngError<SPI::Error>> {
        let mut image = minipng::decode_png(png, buffer).map_err(PngError::Decode)?;
        image.convert_to_rgba8bpc().map_err(PngError::Decode)?;
        let (Some(spare_width), Some(spare_height)) = (
            SIZE.width.checked_sub(image.width()),
            SIZE.height.checked_sub(image.height()),
        ) else {
            return Err(PngError::TooLarge);
        };
        let (left, top) = (spare_width / 2, spare_height / 2);
        let background = |pixels: u32| iter::repeat_n(BACKGROUND_COLOR, pixels as usize);
        // The screen fills row by row: the rows above the image, each row of
        // the image between its margins, then the rows below it.
        let (rgba, _) = image.pixels().as_chunks::<4>();
        let rows = rgba.chunks(image.width() as usize).flat_map(|row| {
            background(left)
                .chain(row.iter().copied().map(over_background))
                .chain(background(spare_width - left))
        });
        let colors = background(top * SIZE.width)
            .chain(rows)
            .chain(background((spare_height - top) * SIZE.width));
        self.fill(self.bounding_box(), colors)
            .await
            .map_err(PngError::Spi)
    }

    /// Fills `area` with `colors`, row by row from its top-left corner. An
    /// area that is empty or reaches left of or above the screen draws
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns the SPI error if a transfer fails.
    pub async fn fill(
        &mut self,
        area: Rectangle,
        colors: impl IntoIterator<Item = Rgb888>,
    ) -> Result<(), SPI::Error> {
        let Some(end) = area.bottom_right() else {
            return Ok(());
        };
        let (Some(columns), Some(pages)) = (
            address(area.top_left.x, end.x),
            address(area.top_left.y, end.y),
        ) else {
            return Ok(());
        };
        self.command(SET_COLUMN_ADDRESS, &columns).await?;
        self.command(SET_PAGE_ADDRESS, &pages).await?;
        self.command(WRITE_MEMORY_START, &[]).await?;
        let colors = colors.into_iter();
        match self.descriptor.pixel_format {
            PixelFormat::Rgb565 => self.write_pixels(colors.map(rgb565)).await,
        }
    }

    /// Sends `code` with D/C low, then its parameters with D/C high, where
    /// it stays for the pixels of a memory write.
    async fn command(&mut self, code: Command, params: &[Param]) -> Result<(), SPI::Error> {
        self.spi.flush().await?;
        let Ok(()) = self.dc.set_low();
        self.spi.write(&[code]).await?;
        self.spi.flush().await?;
        let Ok(()) = self.dc.set_high();
        if params.is_empty() {
            return Ok(());
        }
        self.spi.write(params).await
    }

    /// Sends `pixels` a line buffer at a time.
    async fn write_pixels<const N: usize>(
        &mut self,
        mut pixels: impl Iterator<Item = [u8; N]>,
    ) -> Result<(), SPI::Error> {
        let mut line = [0u8; LINE_BYTES];
        loop {
            let mut len = 0;
            for (slot, pixel) in line.as_chunks_mut::<N>().0.iter_mut().zip(&mut pixels) {
                *slot = pixel;
                len += N;
            }
            if len == 0 {
                return Ok(());
            }
            self.spi.write(&line[..len]).await?;
        }
    }
}

impl<SPI, DC, RST> OriginDimensions for Lcd<SPI, DC, RST> {
    fn size(&self) -> Size {
        SIZE
    }
}

/// The parameters of a column or page address command from `start` to
/// `end`, or `None` when either lies off the 16-bit range.
fn address(start: i32, end: i32) -> Option<[u8; 4]> {
    let [start_high, start_low] = u16::try_from(start).ok()?.to_be_bytes();
    let [end_high, end_low] = u16::try_from(end).ok()?.to_be_bytes();
    Some([start_high, start_low, end_high, end_low])
}

/// The color of an 8-bit RGBA pixel laid over [`BACKGROUND_COLOR`].
#[must_use]
pub fn over_background([red, green, blue, alpha]: [u8; 4]) -> Rgb888 {
    let blend = |channel: u8, background: u8| {
        let shown = u16::from(channel) * u16::from(alpha);
        let behind = u16::from(background) * u16::from(u8::MAX - alpha);
        u8::try_from((shown + behind) / u16::from(u8::MAX)).unwrap_or(u8::MAX)
    };
    Rgb888::new(
        blend(red, BACKGROUND_COLOR.r()),
        blend(green, BACKGROUND_COLOR.g()),
        blend(blue, BACKGROUND_COLOR.b()),
    )
}

fn rgb565(color: Rgb888) -> [u8; 2] {
    Rgb565::from(color).into_storage().to_be_bytes()
}
