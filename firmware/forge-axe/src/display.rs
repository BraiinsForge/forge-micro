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

//! Bring-up of the front-panel LCD on the display connector.
//!
//! Every output that must keep its level is forgotten rather than dropped,
//! because dropping an `Output` releases its pin: the supplies would fall
//! and the backlight pin would float.

use defmt::{Debug2Format, error, info};
use embassy_rp::clocks::clk_sys_freq;
use embassy_rp::gpio::{Level, Output};
use embassy_rp::i2c::{self, I2c};
use embassy_rp::peripherals::{I2C0, SPI1};
use embassy_rp::psram::{self, Psram};
use embassy_rp::qmi_cs1::QmiCs1;
use embassy_rp::spi::{self, Spi};
use embassy_time::{Duration, Timer, with_timeout};
use ubos_eeprom::forge::RECORD_LEN;
use ubos_eeprom::i2c::I2cEeprom;
use ubos_machine::FrontPanelDescriptor;
use ubos_machine::forge_axe::{ForgeAxeEeprom, forge_axe_front_panel};

use crate::{Irqs, config};

pub type Lcd =
    ubos_display::lcd::Lcd<Spi<'static, SPI1, spi::Async>, Output<'static>, Output<'static>>;

/// A record read moves about 259 bytes, 24 ms at the 100 kHz clock of the
/// bus, so a read that takes longer is stuck and the boot goes on without
/// the panel.
const EEPROM_ANSWER: Duration = Duration::from_millis(100);

/// The panel supplies settle within this long after they are switched on.
const SUPPLY_SETTLE: Duration = Duration::from_millis(120);

/// The logo of the boot screen, white on a transparent background.
// TODO: draw the logo of the assets partition when it holds one, and this
// one when it does not.
const LOGO: &[u8] = include_bytes!("logo.png");

/// Maps the PSRAM that the logo decodes into, `None` when it does not
/// answer.
///
/// The mapping pauses core 1, and that pause can outlast the watchdog, for
/// the reason the `ubos_rp::ota` module gives, so this runs before core 1
/// starts.
pub fn map_psram(psram: config::Psram) -> Option<&'static mut [u8]> {
    let mut config = psram::Config::aps6404l();
    config.clock_hz = clk_sys_freq();
    let psram = Psram::new(QmiCs1::new(psram.qmi_cs1, psram.cs), config)
        .inspect_err(|e| error!("display: the PSRAM failed: {}", e))
        .ok()?;
    // Safety: the window stays mapped for good, and nothing else in the
    // firmware reads or writes it.
    Some(unsafe { core::slice::from_raw_parts_mut(psram.base_address(), psram.size()) })
}

/// Switches the panel on, reads which panel it is from its EEPROM and
/// starts its LCD with the logo, decoded in `psram`, or a blank screen.
/// `None` when the EEPROM names no known panel, which leaves the backlight
/// off.
pub async fn bring_up(display: config::Display, psram: Option<&mut [u8]>) -> Option<Lcd> {
    // Chip select stays low because the LCD is alone on SPI1.
    core::mem::forget(Output::new(display.cs, Level::Low));
    let supplies = [
        Output::new(display.supply_3v3, Level::High),
        Output::new(display.supply_12v, Level::High),
    ];
    let mut backlight = Output::new(display.backlight, Level::Low);
    let dc = Output::new(display.dc, Level::Low);
    let reset = Output::new(display.reset, Level::Low);
    Timer::after(SUPPLY_SETTLE).await;

    let mut i2c = I2c::new_async(
        display.i2c,
        display.scl,
        display.sda,
        Irqs,
        i2c::Config::default(),
    );
    let front_panel = with_timeout(EEPROM_ANSWER, read_front_panel(&mut i2c))
        .await
        .inspect_err(|e| error!("EEPROM: front panel: {}", e))
        .ok()
        .flatten();
    let Some(front_panel) = front_panel else {
        switch_off(supplies, backlight);
        return None;
    };

    let mut spi_config = spi::Config::default();
    spi_config.frequency = config::DisplaySpi::FREQUENCY.hz();
    let spi = Spi::new_txonly(
        display.spi,
        display.sck,
        display.mosi,
        display.tx_dma,
        Irqs,
        spi_config,
    );
    let mut lcd = Lcd::new(spi, dc, reset, front_panel.lcd);
    // embassy-rp 0.10 reports no SPI error, so this arm cannot run yet.
    if let Err(e) = lcd.init().await {
        error!("display: the LCD init failed: {}", e);
        switch_off(supplies, backlight);
        return None;
    }
    match psram {
        Some(buffer) => show_logo(&mut lcd, buffer).await,
        None => clear(&mut lcd).await,
    }
    // The backlight lights only once the panel holds an image, so no
    // garbage shows.
    backlight.set_high();
    core::mem::forget((supplies, backlight));
    Some(lcd)
}

/// Draws the logo decoded in `psram`, or a blank screen when it does not
/// draw.
///
/// A flash write resets the PSRAM settings of the flash bus, so this runs
/// only before the first task that writes the flash starts.
// TODO: to show a logo after the boot, as during an OTA update, save the
// PSRAM settings of the flash bus before each flash write and restore them
// after it, with the XIP cache cleaned first.
async fn show_logo(lcd: &mut Lcd, psram: &mut [u8]) {
    if let Err(e) = lcd.draw_png(LOGO, psram).await {
        error!("display: the logo failed: {}", Debug2Format(&e));
        clear(lcd).await;
    }
}

async fn clear(lcd: &mut Lcd) {
    if let Err(e) = lcd.clear().await {
        error!("display: the LCD clear failed: {}", e);
    }
}

/// The front panel that its EEPROM names.
async fn read_front_panel(
    i2c: &mut I2c<'static, I2C0, i2c::Async>,
) -> Option<FrontPanelDescriptor> {
    let mut raw = [0; RECORD_LEN];
    let record = I2cEeprom::new(ForgeAxeEeprom::FRONT_PANEL, i2c)
        .read_record(&mut raw)
        .await;
    info!("EEPROM: front panel {}", record);
    forge_axe_front_panel(&record.ok()?)
        .inspect_err(|e| error!("EEPROM: front panel: {}", e))
        .ok()
}

/// Switches the panel supplies off, and keeps them and the backlight driven
/// low.
fn switch_off(mut supplies: [Output<'static>; 2], backlight: Output<'static>) {
    supplies.iter_mut().for_each(Output::set_low);
    core::mem::forget((supplies, backlight));
}
