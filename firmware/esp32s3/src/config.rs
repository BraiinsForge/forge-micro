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

//! Peripheral extraction for the Waveshare ESP32-S3-LCD-Driver-Board.
//!
//! Wiring/pinout: `../../../docs/SETUP.md`

pub use ubos_machine::MINIMINER_ESP32S3 as MACHINE;

/// How many hashboard chains this board drives. Every array sized over
/// the chains takes its length from here, so a machine that gains a
/// chain fails to build until each is wired.
pub const CHAINS: usize = MACHINE.chains;

use esp_hal::peripherals::{
    CPU_CTRL, FLASH, FROM_CPU_INTR0, FROM_CPU_INTR1, GPIO1, GPIO2, GPIO5, GPIO7, GPIO10, GPIO11,
    GPIO15, GPIO39, GPIO40, GPIO41, GPIO42, GPIO43, GPIO44, I2C0, LEDC, PCNT, SENS, SPI2, TIMG0,
    TIMG1, UART0,
};
#[cfg(feature = "display")]
use esp_hal::peripherals::{GPIO6, GPIO12, GPIO13, GPIO16, GPIO17, SPI3};
use esp_hal::time::Rate;

pub struct Spi;
impl Spi {
    /// The highest stable rate on this wiring: 25 MHz and above corrupt the
    /// received frame lengths.
    pub const FREQUENCY: Rate = Rate::from_mhz(20);
}

#[cfg(feature = "display")]
pub struct DisplaySpi;
#[cfg(feature = "display")]
impl DisplaySpi {
    pub const FREQUENCY: Rate = Rate::from_mhz(10);
}

/// The first two 4 KiB sectors of the `config` data partition, which begins
/// at `0x61_0000` above the `ota_1` app slot. The offset is absolute from
/// the flash base, so it must follow any move in `partitions.csv`.
pub struct Flash;
impl Flash {
    pub const CONFIG_RANGE: core::ops::Range<u32> = 0x0061_0000..0x0061_2000;
}

/// OTA upload limit, reported through `OtaTarget::max_image_bytes`. Equals
/// the `ota_N` app slot in `partitions.csv` (3 MiB): the image is written
/// into the inactive slot, so an image larger than the slot is rejected up
/// front.
pub struct Ota;
impl Ota {
    pub const MAX_IMAGE_BYTES: u64 = 3 * 1024 * 1024;
}

pub struct Watchdog;
impl Watchdog {
    pub const TIMEOUT: esp_hal::time::Duration = esp_hal::time::Duration::from_millis(2000);
}

/// Reported over the OTA API and used to label updates. Set at build time
/// through `UBOS_FW_VERSION`, which the flake image build passes; a local
/// build defaults to 1.
pub const FIRMWARE_VERSION: u32 = match option_env!("UBOS_FW_VERSION") {
    Some(raw) => ubos_ota::parse_version(raw),
    None => 1,
};

/// Every peripheral singleton the board consumes, extracted in one place.
pub struct Board<'d> {
    pub timg0: TIMG0<'d>,
    pub timg1: TIMG1<'d>,
    pub spi: SPI2<'d>,
    pub sck: GPIO1<'d>,
    pub mosi: GPIO2<'d>,
    pub miso: GPIO42<'d>,
    pub cs: GPIO39<'d>,
    pub phy_int: GPIO41<'d>,
    pub phy_reset: GPIO40<'d>,
    pub dma: esp_hal::peripherals::DMA_CH0<'d>,
    pub sens: SENS<'d>,
    /// Software interrupt the scheduler switches tasks with on core 0.
    pub scheduler_interrupt0: FROM_CPU_INTR0<'d>,
    /// The same for core 1.
    pub scheduler_interrupt1: FROM_CPU_INTR1<'d>,
    pub cpu_ctrl: CPU_CTRL<'d>,
    /// UART0 peripheral for the BM1362 chip serial link.
    pub uart0: UART0<'d>,
    /// UART0 TX pin (GPIO43, default ROM UART TX).
    pub uart_tx: GPIO43<'d>,
    /// UART0 RX pin (GPIO44, default ROM UART RX).
    pub uart_rx: GPIO44<'d>,
    /// I2C0 peripheral for the BMM101 PSU and LM75A temperature sensors.
    pub i2c: I2C0<'d>,
    /// I2C0 SDA pin (GPIO15, routed via the GPIO matrix). Shares the bus
    /// with the carrier's TCA9554 I/O expander and touch controller.
    pub sda: GPIO15<'d>,
    /// I2C0 SCL pin (GPIO7, routed via the GPIO matrix). Shares the bus
    /// with the carrier's TCA9554 I/O expander and touch controller.
    pub scl: GPIO7<'d>,
    /// Hashboard plug-detect pin (GPIO5, input pull-up).
    pub hb_plug: GPIO5<'d>,
    /// LEDC peripheral for 25 kHz fan PWM on GPIO10.
    pub ledc: LEDC<'d>,
    /// Fan PWM output pin (GPIO10).
    pub fan_pwm_pin: GPIO10<'d>,
    /// PCNT peripheral for fan tach pulse counting on GPIO11.
    pub pcnt: PCNT<'d>,
    /// Fan tach input pin (GPIO11).
    pub fan_tach_pin: GPIO11<'d>,
    /// On-board SPI flash for the ubos-config record store.
    pub flash: FLASH<'d>,
    #[cfg(feature = "display")]
    pub display_spi: SPI3<'d>,
    #[cfg(feature = "display")]
    pub display_sck: GPIO6<'d>,
    #[cfg(feature = "display")]
    pub display_mosi: GPIO13<'d>,
    #[cfg(feature = "display")]
    pub display_cs: GPIO12<'d>,
    #[cfg(feature = "display")]
    pub display_dc: GPIO16<'d>,
    #[cfg(feature = "display")]
    pub display_rst: GPIO17<'d>,
    #[cfg(feature = "display")]
    pub display_dma: esp_hal::peripherals::DMA_CH1<'d>,
}

/// The 4-chip BM1362 BMM101. Every crate that needs board facts takes it
/// explicitly rather than selecting a board behind a cargo feature.
pub const BOARD: &ubos_machine::HashboardDescriptor = &MACHINE.hashboard;

/// Injected into the mining actor as the concrete chain driver.
pub const CHIP: ubos_asic::Chip = ubos_asic::Chip::Bm1362;

/// The tuners this board runs. The miner builds them, and [`BOUNDS`]
/// lists them for the config and the mining form.
pub type TunerSet = ubos_mining::tuner::Tuners;

/// Accepted tuning ranges and tuners for [`BOARD`]; the API validates
/// against these.
pub const BOUNDS: ubos_config::MiningBounds = BOARD.bounds(
    <TunerSet as ubos_mining::tuner::MachineTuner<CHAINS>>::TUNERS,
    Some(ubos_machine::MINIMINER_INPUT_POWER),
);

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
pub const MAX_METRICS: usize = 64;

pub const METRICS_RESPONSE_BYTES: usize = MAX_METRICS * ubos_metrics::metrics::METRIC_LINE_BYTES;

/// Pushes the metrics channel holds until the ingest task runs; see
/// [`ubos_metrics::metrics::MetricsStatics`] for what a push costs.
pub const METRICS_CHANNEL_DEPTH: usize = 32;

impl Board<'static> {
    /// DNS-safe base hostname for mDNS. See `ubos_mdns::compose_hostname`
    /// for the per-unit suffix and RFC 6762 §9 conflict-resolution semantics.
    pub const MDNS_HOSTNAME_BASE: &str = "esp32s3";

    pub fn take(peripherals: esp_hal::peripherals::Peripherals) -> Self {
        Self {
            timg0: peripherals.TIMG0,
            timg1: peripherals.TIMG1,
            spi: peripherals.SPI2,
            sck: peripherals.GPIO1,
            mosi: peripherals.GPIO2,
            miso: peripherals.GPIO42,
            cs: peripherals.GPIO39,
            phy_int: peripherals.GPIO41,
            phy_reset: peripherals.GPIO40,
            dma: peripherals.DMA_CH0,
            sens: peripherals.SENS,
            scheduler_interrupt0: peripherals.FROM_CPU_INTR0,
            scheduler_interrupt1: peripherals.FROM_CPU_INTR1,
            cpu_ctrl: peripherals.CPU_CTRL,
            uart0: peripherals.UART0,
            uart_tx: peripherals.GPIO43,
            uart_rx: peripherals.GPIO44,
            i2c: peripherals.I2C0,
            sda: peripherals.GPIO15,
            scl: peripherals.GPIO7,
            hb_plug: peripherals.GPIO5,
            ledc: peripherals.LEDC,
            fan_pwm_pin: peripherals.GPIO10,
            pcnt: peripherals.PCNT,
            fan_tach_pin: peripherals.GPIO11,
            flash: peripherals.FLASH,
            #[cfg(feature = "display")]
            display_spi: peripherals.SPI3,
            #[cfg(feature = "display")]
            display_sck: peripherals.GPIO6,
            #[cfg(feature = "display")]
            display_mosi: peripherals.GPIO13,
            #[cfg(feature = "display")]
            display_cs: peripherals.GPIO12,
            #[cfg(feature = "display")]
            display_dc: peripherals.GPIO16,
            #[cfg(feature = "display")]
            display_rst: peripherals.GPIO17,
            #[cfg(feature = "display")]
            display_dma: peripherals.DMA_CH1,
        }
    }
}
