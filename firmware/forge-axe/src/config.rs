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

//! Board constants and peripheral extraction for the Forge Axe, an
//! RP2350B with a W5500 driving a four-chip single-domain BM1370
//! hashboard and a TPS53647-based `ForgeAxePsuDriver`.
//!
//! Pin source: `BRAIINS_AXE.kicad_sch` rev 1.00 and the `HASHNODEx4`
//! to FORGE AXE firmware GPIO diff. That file keeps the name it was
//! drawn under, because a hardware file does not follow a software
//! rename; renaming the schematic is a hardware decision.

pub const CHAINS: usize = ubos_machine::forge_axe::FORGE_AXE_CHAINS;

use embassy_rp::Peri;
use embassy_rp::peripherals::{
    CORE1, DMA_CH0, DMA_CH1, DMA_CH3, FLASH, I2C1, PIN_2, PIN_3, PIN_4, PIN_5, PIN_6, PIN_7, PIN_8,
    PIN_9, PIN_16, PIN_17, PIN_18, PIN_19, PIN_20, PIN_24, PIN_30, PIN_32, PIN_33, PIN_45, PIO1,
    SPI0, TRNG, UART1, WATCHDOG,
};
#[cfg(feature = "display")]
use embassy_rp::peripherals::{DMA_CH2, PIN_15, PIN_26, PIN_27, PIN_28, PIN_29, SPI1};
use embassy_time::Duration;

pub struct Board {
    pub watchdog: Peri<'static, WATCHDOG>,
    /// Status LEDs, assumed active-low like the Hashnode GPIO6 LED: each
    /// is off when driven high. Green #1 (GPIO6) carries the heartbeat
    /// blink; red #1 (GPIO7), green #2 (GPIO8) and red #2 (GPIO9) are
    /// held off until firmware gives them a meaning.
    pub led_green1: Peri<'static, PIN_6>,
    pub led_red1: Peri<'static, PIN_7>,
    pub led_green2: Peri<'static, PIN_8>,
    pub led_red2: Peri<'static, PIN_9>,
    pub spi: Peri<'static, SPI0>,
    /// W5500 SPI0: SCLK=GPIO18, MOSI=GPIO19, MISO=GPIO16.
    pub sck: Peri<'static, PIN_18>,
    pub mosi: Peri<'static, PIN_19>,
    pub miso: Peri<'static, PIN_16>,
    /// W5500 chip-select (GPIO17, active-low; driven as GPIO Output).
    pub cs: Peri<'static, PIN_17>,
    /// W5500 interrupt line (GPIO20, active-low input).
    pub phy_int: Peri<'static, PIN_20>,
    /// W5500 reset line (GPIO24, active-low output).
    pub phy_reset: Peri<'static, PIN_24>,
    pub rx_dma: Peri<'static, DMA_CH0>,
    pub tx_dma: Peri<'static, DMA_CH1>,
    /// UART1 drives the BM1370 chip serial: TX=GPIO4, RX=GPIO5.
    pub uart: Peri<'static, UART1>,
    pub uart_tx: Peri<'static, PIN_4>,
    pub uart_rx: Peri<'static, PIN_5>,
    /// Power I2C1 bus: SDA=GPIO2, SCL=GPIO3. Devices: TPS53647
    /// `PMBus`, TMP464, two TMP102, EMC2302 fan controller.
    pub i2c: Peri<'static, I2C1>,
    pub sda: Peri<'static, PIN_2>,
    pub scl: Peri<'static, PIN_3>,
    /// Hashboard reset (GPIO32). HIGH = enabled / out-of-reset;
    /// LOW = held in reset. Drive LOW at boot until the miner task
    /// is ready to bring up the hashboard.
    pub hb_rst: Peri<'static, PIN_32>,
    /// TPS53647 ENABLE (GPIO33, active-high output). Held low at boot;
    /// the PSU wrapper raises it during miner bring-up.
    pub pwr_en: Peri<'static, PIN_33>,
    /// TPS53647 `VR_RDY` power-good (GPIO30, input). Logged after enable;
    /// no gating logic until hardware behavior is known.
    pub vr_rdy: Peri<'static, PIN_30>,
    /// PIO block clocking the WS2812 status ring.
    pub pio1: Peri<'static, PIO1>,
    /// ARGB header data line (GPIO45).
    pub rgb_data: Peri<'static, PIN_45>,
    /// DMA channel feeding the WS2812 PIO FIFO.
    pub rgb_dma: Peri<'static, DMA_CH3>,
    pub flash: Peri<'static, FLASH>,
    // TODO: The final board switches the display supplies. GPIO46 is
    // 3V3_OUT_EN and GPIO47 is 3V3_OUT_OCS.
    #[cfg(feature = "display")]
    pub display_spi: Peri<'static, SPI1>,
    /// Display SPI1: SCK=GPIO26, MOSI=GPIO27.
    #[cfg(feature = "display")]
    pub display_sck: Peri<'static, PIN_26>,
    #[cfg(feature = "display")]
    pub display_mosi: Peri<'static, PIN_27>,
    // TODO: The final board moves display D/C to GPIO35.
    // GPIO28 becomes DISP_MISO.
    /// Display data/command select (GPIO28).
    #[cfg(feature = "display")]
    pub display_dc: Peri<'static, PIN_28>,
    /// Display SPI CS (GPIO29, active-low, driven as GPIO Output).
    #[cfg(feature = "display")]
    pub display_cs: Peri<'static, PIN_29>,
    /// Display reset (GPIO15, active-low output).
    #[cfg(feature = "display")]
    pub display_rst: Peri<'static, PIN_15>,
    #[cfg(feature = "display")]
    pub display_tx_dma: Peri<'static, DMA_CH2>,
    pub core1: Peri<'static, CORE1>,
    /// Drawn once at boot; see `ubos_rp::boot::seeds_from_trng`.
    pub trng: Peri<'static, TRNG>,
}

/// The board descriptor this firmware targets: the four-chip single-domain
/// BM1370 Forge Axe.
// TODO: the tasks drive the chips by this one descriptor at build time, so
// this needs a refactor before an EEPROM can name a hashboard of another
// chip, such as the BM1373.
pub const BOARD: &ubos_machine::HashboardDescriptor = &ubos_machine::FORGE_AXE_HASHBOARD;

/// Injected into the mining actor as the concrete chain driver.
pub const CHIP: ubos_asic::Chip = ubos_asic::Chip::Bm1370;

/// The tuners this board runs. The miner builds them, and [`BOUNDS`]
/// lists them for the config and the mining form. No power tuner: nobody
/// has measured what this board may draw.
pub type TunerSet = ubos_mining::tuner::fixed::FixedTuner;

/// Accepted tuning ranges and tuners for [`BOARD`] on the one PSU that
/// the lookup gives; the API validates against these. The bounds are a
/// constant and the EEPROMs name the boards at run time, so the machine
/// here is composed at build time.
pub const BOUNDS: ubos_config::MiningBounds = ubos_machine::MachineDescriptor::forge_axe(
    ubos_machine::CONTROL_BOARD_FORGE_AXE,
    *BOARD,
    ubos_psu::FAPS0001_PSU,
)
.bounds(<TunerSet as ubos_mining::tuner::MachineTuner<CHAINS>>::TUNERS);

pub const MINING_INFO: ubos_config::MiningInfo =
    BOARD.mining_info(&BOUNDS, ubos_config::DefaultTuning::Fixed);

pub const THERMAL_INFO: ubos_config::ThermalInfo = BOARD.thermal_info();

/// The fee pool this board mines for: the Braiins fee pool with the
/// worker the pool reads as an unregistered device, under the build's
/// `DEVFEE_*` overrides.
pub const FEE_POOL: ubos_config::FeePool = ubos_config::fee::BRAIINS_POOL.with_overrides();

/// Distinct series this board's exposition map holds; see
/// [`ubos_metrics::metrics::MetricsStatics`] for what the number buys and
/// what it must be.
pub const MAX_METRICS: usize = 128;

pub const METRICS_RESPONSE_BYTES: usize = MAX_METRICS * ubos_metrics::metrics::METRIC_LINE_BYTES;

/// Pushes the metrics channel holds until the ingest task runs; see
/// [`ubos_metrics::metrics::MetricsStatics`] for what a push costs.
pub const METRICS_CHANNEL_DEPTH: usize = 32;

impl Board {
    /// See `ubos_mdns::compose_hostname` for the per-unit suffix and the
    /// RFC 6762 §9 conflict-resolution semantics.
    pub const MDNS_HOSTNAME_BASE: &str = "forge-axe";

    pub fn take(peripherals: embassy_rp::Peripherals) -> Self {
        Self {
            watchdog: peripherals.WATCHDOG,
            led_green1: peripherals.PIN_6,
            led_red1: peripherals.PIN_7,
            led_green2: peripherals.PIN_8,
            led_red2: peripherals.PIN_9,
            spi: peripherals.SPI0,
            sck: peripherals.PIN_18,
            mosi: peripherals.PIN_19,
            miso: peripherals.PIN_16,
            cs: peripherals.PIN_17,
            phy_int: peripherals.PIN_20,
            phy_reset: peripherals.PIN_24,
            rx_dma: peripherals.DMA_CH0,
            tx_dma: peripherals.DMA_CH1,
            uart: peripherals.UART1,
            uart_tx: peripherals.PIN_4,
            uart_rx: peripherals.PIN_5,
            i2c: peripherals.I2C1,
            sda: peripherals.PIN_2,
            scl: peripherals.PIN_3,
            hb_rst: peripherals.PIN_32,
            pwr_en: peripherals.PIN_33,
            vr_rdy: peripherals.PIN_30,
            pio1: peripherals.PIO1,
            rgb_data: peripherals.PIN_45,
            rgb_dma: peripherals.DMA_CH3,
            flash: peripherals.FLASH,
            #[cfg(feature = "display")]
            display_spi: peripherals.SPI1,
            #[cfg(feature = "display")]
            display_sck: peripherals.PIN_26,
            #[cfg(feature = "display")]
            display_mosi: peripherals.PIN_27,
            #[cfg(feature = "display")]
            display_dc: peripherals.PIN_28,
            #[cfg(feature = "display")]
            display_cs: peripherals.PIN_29,
            #[cfg(feature = "display")]
            display_rst: peripherals.PIN_15,
            #[cfg(feature = "display")]
            display_tx_dma: peripherals.DMA_CH2,
            core1: peripherals.CORE1,
            trng: peripherals.TRNG,
        }
    }
}

pub struct Spi;
impl Spi {
    pub const FREQUENCY: u32 = 33_000_000;
}

#[cfg(feature = "display")]
pub struct DisplaySpi;
#[cfg(feature = "display")]
impl DisplaySpi {
    pub const FREQUENCY: u32 = 10_000_000;
}

pub struct Watchdog;
impl Watchdog {
    pub const TIMEOUT: Duration = Duration::from_secs(2);
}

pub struct Core1;
impl Core1 {
    pub const STACK_BYTES: usize = 32_768;
}

/// `embassy-boot` stores no version metadata in flash, so this const is the
/// only version the running image exposes.
pub const FIRMWARE_VERSION: u32 = match option_env!("UBOS_FW_VERSION") {
    Some(raw) => ubos_ota::parse_version(raw),
    None => 1,
};

/// `SIZE` is the 2 MiB window this driver instance maps of the 16 MiB
/// device, and `CONFIG_RANGE` claims its final two 4 KiB erase sectors. The
/// linker script does not enforce that boundary, so an application binary
/// grown past the start of the range silently overwrites the config region.
/// `ASSETS_RANGE` starts where the window ends, so no write through the
/// driver reaches the brand assets in it, an OTA update included.
pub struct Flash;
impl Flash {
    pub const SIZE: usize = 2 * 1024 * 1024;
    pub const CONFIG_RANGE: core::ops::Range<u32> = 0x001F_E000..0x0020_0000;
    pub const ASSETS_RANGE: core::ops::Range<u32> =
        Self::CONFIG_RANGE.end..Self::CONFIG_RANGE.end + ubos_assets::PARTITION_LEN;
}

// The in-place view of the assets is sound only past the window.
const _: () = assert!(Flash::ASSETS_RANGE.start as usize >= Flash::SIZE);

/// The ACTIVE slot in `memory.x`: a larger image could never swap in.
pub struct Ota;
impl Ota {
    pub const MAX_IMAGE_BYTES: u64 = 952 * 1024;
}
