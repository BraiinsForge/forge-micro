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

//! Firmware entry point for the Hashnode, an RP2350 with a W5500
//! ethernet controller, the ubos-mining backend driving a 4-chip BM1370
//! hashboard, and a `SIC45x`-based `BfmPsuDriver` power stage.
//!
//! Core 0 runs embassy-net and every peripheral task; core 1 runs only the
//! chip serial worker.
//!
//! # I2C bus sharing
//!
//! `main` owns the mutex of the I2C1 bus, a [`ubos_rp::i2c::Bus`]. The
//! PSU of `psu` takes one `I2cDevice` handle from that mutex, and the
//! temperature sensors each take a handle of their own from the same
//! mutex. Every I2C consumer runs on the core 0 executor, and
//! `chain_task` on core 1 never touches I2C, which is the condition
//! that [`ubos_rp::i2c::Bus`] states for its `NoopRawMutex`.
//!
//! # Temperature sensors
//!
//! `main` binds [`ubos_temperature::SensorArray`] to the I2C1 bus from
//! the sensor table of [`ubos_machine::HASHNODE`], which is the table of
//! [`ubos_machine::BFMX4_HASHBOARD`].
//!
//! The hashboard carries a TMP461 sensor and two TMP102 sensors on the
//! shared I2C1 bus. The TMP461 remote channel reads the ASIC die. The
//! TMP461 local channel and the two TMP102 sensors read the hashboard.
//! The overheat stop judges each kind of reading against its own
//! threshold: a die reading against `dangerous_chip_temp` while the
//! remote channel answers, and a hashboard reading against
//! `dangerous_hashboard_temp` on every sample. A limit that the operator
//! turned off is `null` in the config, and it judges nothing. See "The
//! overheat stop" in `docs/MINING.md`.
//!
//! Board docs: `../../../docs/STRUCTURE.md`
//! Wiring/build: `../../../docs/SETUP.md`

#![no_std]
#![no_main]

use core::cell::RefCell;
use defmt::{info, unwrap};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_net::StackResources;
use embassy_net_wiznet::chip::W5500;
use embassy_net_wiznet::{Device, Runner, State};
use embassy_rp::flash::{Blocking as FlashBlocking, Flash};
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, I2C1, PIO0, PIO1, SPI0, TRNG, UART1};
#[cfg(feature = "display")]
use embassy_rp::peripherals::{DMA_CH2, SPI1};
use embassy_rp::pio::{InterruptHandler as PioInterruptHandler, Pio};
use embassy_rp::spi::{Async, Config as SpiConfig, Spi};
use embassy_rp::trng;
use embassy_rp::uart::BufferedInterruptHandler;
use embassy_rp::watchdog::Watchdog;
use embassy_rp::{bind_interrupts, dma};
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::Delay;
#[cfg(feature = "display")]
use embassy_time::{Duration, Timer};
use embedded_hal_bus::spi::ExclusiveDevice;
use static_cell::{ConstStaticCell, StaticCell};
use ubos_config::{FlashStorage, SyncFlash};
#[cfg(feature = "display")]
use ubos_display::sh1106::{Rotation, Sh1106};
use ubos_eeprom::HashboardEeprom as _;
use ubos_rp::i2c;

use ubos_net::net;

mod config;
mod fan;
mod mining;
mod psu;

/// The hardware identity of the machine, which the boot fills once and
/// passes to every task that reads it.
static HARDWARE_IDENTITY: StaticCell<ubos_machine::hardware::Identity> = StaticCell::new();

static CORE1_STACK: ConstStaticCell<embassy_rp::multicore::Stack<{ config::Core1::STACK_BYTES }>> =
    ConstStaticCell::new(embassy_rp::multicore::Stack::new());

/// CPU cycles per core-1 park poll: 15 000 cycles at 150 MHz `clk_sys` is
/// 100 µs per iteration.
const PARK_POLL_DELAY_CYCLES: u32 = 15_000;

static OTA_TARGET: StaticCell<
    ubos_rp::ota::RpOtaTarget<{ config::Flash::SIZE }, PARK_POLL_DELAY_CYCLES>,
> = StaticCell::new();

/// Placed in `.uninit`, which the startup code does not zero, so the ring
/// survives a warm reset. See [`ubos_firmware::events::install`].
#[unsafe(link_section = ".uninit")]
static mut EVENT_LOG_BACKING: ubos_events::RetainedRing<
    { config::MACHINE.control_board.event_log_capacity },
> = ubos_events::RetainedRing::new();

defmt::timestamp!("{=u64:iso8601s}", ubos_net::wall_clock_secs());

bind_interrupts!(struct Irqs {
    DMA_IRQ_0 =>
        dma::InterruptHandler<DMA_CH0>,
        dma::InterruptHandler<DMA_CH1>,
        #[cfg(feature = "display")]
        dma::InterruptHandler<DMA_CH2>;
    I2C1_IRQ => embassy_rp::i2c::InterruptHandler<I2C1>;
    UART1_IRQ => BufferedInterruptHandler<UART1>;
    TRNG_IRQ => trng::InterruptHandler<TRNG>;
    PIO0_IRQ_0 => PioInterruptHandler<PIO0>;
    PIO1_IRQ_0 => PioInterruptHandler<PIO1>;
});

type EthernetRunner = Runner<
    'static,
    W5500,
    ExclusiveDevice<Spi<'static, SPI0, Async>, Output<'static>, Delay>,
    Input<'static>,
    Output<'static>,
>;

ubos_firmware::ethernet_task!(EthernetRunner);

ubos_firmware::net_task!(Device<'static>);

ubos_core::watchdog_task!(ubos_rp::BoardWatchdog);

ubos_led::led_blink_task!(Output<'static>);

ubos_net::ntp_sync_task!();

ubos_api::ota_watchdog_task!();

const MDNS_SERVICES: &[&ubos_mdns::ServiceEntry] =
    ubos_firmware::mdns_services![&ubos_webui::WEBUI_SERVICE, &ubos_api::REST_API_SERVICE];

#[embassy_executor::task]
async fn mdns_task(stack: embassy_net::Stack<'static>, hostname: &'static str) -> ! {
    ubos_mdns::run_mdns(
        stack,
        hostname,
        config::MACHINE.control_board.name,
        config::MACHINE.control_board.platform.name,
        MDNS_SERVICES,
    )
    .await
}

ubos_thermal::thermal_task!();

ubos_temperature::temperature_task!(
    ubos_temperature::SensorArray<{ config::MACHINE.hashboard.temp.len() }, i2c::Device>
);

ubos_manager::manager_task!();

/// Storage chain behind [`config_task`]: `shared blocking Flash →
/// SharedBlockingFlash → SyncFlash → FlashStorage`. The one [`Flash`] driver
/// lives in the `'static` mutex the OTA updater also partitions, so both
/// reach the single FLASH peripheral.
type BoardConfigStorage =
    FlashStorage<SyncFlash<ubos_rp::ota::SharedBlockingFlash<{ config::Flash::SIZE }>>>;

ubos_config::config_task!(
    BoardConfigStorage,
    &config::BOARD.defaults,
    &config::THERMAL_INFO,
    FEE_SLOT
);

ubos_cooling::cooling_task!(fan::BoardFan, fan::BoardTach);

ubos_rp::cpu_load_task!(2);

ubos_mining::pool_weights_task!(&mining::CHAINS);

#[cfg(feature = "display")]
type OledDisplay = Sh1106<
    ExclusiveDevice<Spi<'static, SPI1, Async>, Output<'static>, embedded_hal_bus::spi::NoDelay>,
    Output<'static>,
    Output<'static>,
>;

#[cfg(feature = "display")]
ubos_display::display_task!(OledDisplay, ubos_screen::oled::Oled);

ubos_core::reset_task!(cortex_m::peripheral::SCB::sys_reset());

ubos_api::sync_credentials_task!();

ubos_net::network_control_task!();

ubos_firmware::serve_all!(
    config::MACHINE.control_board.http_pool_sizes,
    &config::BOUNDS,
    &config::THERMAL_INFO,
    config::MAX_METRICS,
    config::METRICS_RESPONSE_BYTES,
    config::METRICS_CHANNEL_DEPTH,
);

/// The operator's slots plus the fee slot the build ships: this board
/// has the RAM for a session task per slot.
pub(crate) const POOL_SLOTS: usize = ubos_config::POOL_SLOTS;

/// `None` on an off build, so the source reads the same in both states.
pub(crate) const FEE_SLOT: Option<ubos_config::FeeSlot> =
    ubos_config::FeeSlot::last_of(config::FEE_POOL, POOL_SLOTS);

static ASIC_SESSION: ubos_firmware::AsicSession<POOL_SLOTS> = ubos_firmware::AsicSession::new();

static PARK: ubos_mining::Park = ubos_mining::Park::new();

/// Board shell for [`ubos_firmware::run_stratum_session`]: the
/// `#[embassy_executor::task]` attribute sizes a typed task pool from this
/// board's `POOL_SLOTS` and rejects the generic function a shared shell
/// would be.
#[embassy_executor::task(pool_size = POOL_SLOTS)]
async fn stratum_client_task(
    stack: embassy_net::Stack<'static>,
    slot: usize,
    session: &'static ubos_firmware::AsicSession<POOL_SLOTS>,
    shared: ubos_firmware::StratumShared,
    config: ubos_config::Handle,
) -> ! {
    ubos_firmware::run_stratum_session(
        stack,
        slot,
        session,
        shared,
        config,
        &mut ubos_firmware::NoExtension,
    )
    .await
}

#[cortex_m_rt::entry]
fn main() -> ! {
    ubos_rp::executor::run_cortex_m_executor::<0, _>(|spawner| {
        spawner.spawn(unwrap!(boot(spawner)));
    })
}

#[embassy_executor::task]
// `items_after_statements` fires on the `StaticCell` declarations that follow
// `let` bindings inside the I2C and network scopes; static items must sit at
// statement position there, so the ordering is unavoidable.
#[allow(clippy::too_many_lines, clippy::items_after_statements)]
async fn boot(spawner: Spawner) {
    let peripherals = embassy_rp::init(embassy_rp::config::Config::default());
    let hw = config::Board::take(peripherals);

    let (runners, handles) = ubos_firmware::Handles::take(&config::MINING_INFO);

    // Safety: called once at boot, before any task runs.
    ubos_firmware::events::install(
        unsafe { &mut *core::ptr::addr_of_mut!(EVENT_LOG_BACKING) },
        ubos_rp::capture_reset_diag(),
    );

    // The board has one FLASH peripheral, so the config backend and the OTA
    // partitions borrow one driver from this mutex, which serialises their
    // flash ops.
    static SHARED_FLASH: StaticCell<ubos_rp::ota::SharedFlashMutex<{ config::Flash::SIZE }>> =
        StaticCell::new();
    let shared_flash: &'static ubos_rp::ota::SharedFlashMutex<{ config::Flash::SIZE }> =
        SHARED_FLASH.init(BlockingMutex::new(RefCell::new(Flash::<
            _,
            FlashBlocking,
            { config::Flash::SIZE },
        >::new_blocking(
            hw.flash
        ))));

    info!(
        "boot: firmware {}",
        ubos_core::build_id::build_id().as_str()
    );

    // Called before core 1 starts, so the core-1 park the flash op performs
    // has nothing to pause.
    ubos_rp::ota::mark_booted(shared_flash);

    let ota_target = OTA_TARGET.init(ubos_ota::OtaEngine::new(
        ubos_rp::ota::RpBackend::new(shared_flash),
        &PARK,
        config::Ota::MAX_IMAGE_BYTES,
    ));

    let reset = mining::BoardResetPin::new(Output::new(hw.hb_rst, Level::Low));
    ubos_rp::spawn_miner_core1!(
        core1 = hw.core1,
        stack = CORE1_STACK,
        irqs = Irqs,
        uart = (hw.uart, hw.uart_tx, hw.uart_rx),
        run = |miner_serial| {
            ubos_rp::executor::run_cortex_m_executor::<1, _>(|core1_spawner: Spawner| {
                let chain = mining::Chain::new(
                    &mining::CHAINS[0],
                    config::BOARD,
                    miner_serial,
                    reset,
                    ubos_asic::Bm13xxDriver::new(config::CHIP, config::BOARD.topology()),
                    ubos_mining::scheduler::FeeScheduler::new(config::FEE_POOL.permille),
                    handles.thermal,
                );
                core1_spawner.spawn(unwrap!(mining::chain_task(chain, &PARK, &ASIC_SESSION)));
            });
        },
    );

    // Before every pusher, for the reason `ubos_metrics::metrics::run_ingest`
    // gives.
    ubos_firmware::spawn_metrics_ingest!(spawner);

    spawner.spawn(unwrap!(watchdog_task(ubos_rp::BoardWatchdog::new(
        Watchdog::new(hw.watchdog),
        config::Watchdog::TIMEOUT,
    ))));
    spawner.spawn(unwrap!(reset_task()));

    let led = Output::new(hw.led, Level::High);
    spawner.spawn(unwrap!(led_blink_task(led)));

    use embassy_rp::i2c::{Config as I2cConfig, I2c};

    static I2C1_BUS: StaticCell<i2c::Bus> = StaticCell::new();
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = config::MACHINE.psu_bus_frequency.hz();
    let i2c = I2c::new_async(hw.i2c, hw.scl, hw.sda, Irqs, i2c_config);
    let bus: &'static i2c::Bus = I2C1_BUS.init(Mutex::new(i2c));

    let mut identity = ubos_machine::hardware::Identity::EMPTY;
    // Before anything is powered; see `HashboardEeprom::log_identity`.
    if let Some(address) = config::BOARD.eeprom_i2c_address {
        let mut device = embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice::new(bus);
        let serial = ubos_eeprom::i2c::I2cEeprom::new(address, &mut device)
            .log_identity(ubos_core::index::HashboardIndex(0))
            .await;
        identity = ubos_machine::hardware::Identity::single_hashboard(serial);
    }

    // SIC_EN starts low; the rail stays off until the miner task enables it.
    let psu = psu::init(
        &config::MACHINE.psu,
        (
            embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice::new(bus),
            Output::new(hw.sic_en, Level::Low),
        ),
    );
    spawner.spawn(unwrap!(psu::psu_task(psu, runners.psu, handles.thermal)));

    let subsystems = ubos_mining::Subsystems {
        psu: handles.psu,
        thermal: handles.thermal,
        config: handles.config,
    };
    spawner.spawn(unwrap!(mining::miner_task(
        mining::CHAINS.each_ref(),
        runners.mining,
        subsystems
    )));

    let hashboard_temp =
        ubos_temperature::SensorArray::new(config::MACHINE.hashboard.temp, handles.thermal, || {
            embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice::new(bus)
        });
    let board_fan = fan::BoardFan::new(
        hw.fan_pwm_slice,
        hw.fan_pwm_pin,
        hw.fan_pwm_pin_b,
        hw.fan_pwm_slice_c,
        hw.fan_pwm_pin_c,
    );
    let tach_pio0 = Pio::new(hw.pio, Irqs);
    let tach_pio1 = Pio::new(hw.pio1, Irqs);
    let board_tach = fan::BoardTach::new(
        tach_pio0,
        tach_pio1,
        hw.fan_tach_pin_a,
        hw.fan_tach_pin_b,
        hw.fan_tach_pin_c,
        hw.fan_tach_pin_d,
        hw.fan_tach_pin_e,
    );
    spawner.spawn(unwrap!(thermal_task(runners.thermal, handles.config)));
    spawner.spawn(unwrap!(temperature_task(
        hashboard_temp,
        runners.temperature
    )));
    spawner.spawn(unwrap!(manager_task(runners.manager, handles.mining)));
    spawner.spawn(unwrap!(cooling_task(
        board_fan,
        board_tach,
        runners.cooling,
        handles.thermal,
        handles.psu,
        handles.config,
    )));

    let config_storage = FlashStorage::new(
        SyncFlash(ubos_rp::ota::shared_blocking_flash(shared_flash, &PARK)),
        config::Flash::CONFIG_RANGE,
    );
    spawner.spawn(unwrap!(config_task(runners.config, config_storage, None)));

    spawner.spawn(unwrap!(cpu_load_task()));

    // Ahead of the network block so the display comes up early.
    #[cfg(feature = "display")]
    let display = {
        let rst = {
            let mut pin = Output::new(hw.display_rst, Level::Low);
            Timer::after(Duration::from_millis(10)).await;
            pin.set_high();
            Timer::after(Duration::from_millis(10)).await;
            pin
        };
        let mut display_spi_config = SpiConfig::default();
        display_spi_config.frequency = config::DisplaySpi::FREQUENCY;
        let display_spi = Spi::new_txonly(
            hw.display_spi,
            hw.display_sck,
            hw.display_mosi,
            hw.display_tx_dma,
            Irqs,
            display_spi_config,
        );
        let display_cs = Output::new(hw.display_cs, Level::High);
        let display_dc = Output::new(hw.display_dc, Level::Low);
        let Ok(spi_device) = ExclusiveDevice::new_no_delay(display_spi, display_cs);
        let mut display = Sh1106::new(spi_device, display_dc, rst, Rotation::Rotate180);
        // Display is reset and SPI is valid; init cannot fail.
        display.init().expect("BUG: SH1106 init failed");
        display
    };

    #[cfg(feature = "display")]
    let display_sources = ubos_display::task::Sources {
        mining: handles.mining,
        thermal: handles.thermal,
        psu: handles.psu,
        cooling: handles.cooling,
        net: handles.net,
        config: handles.config,
    };

    #[cfg(feature = "display")]
    spawner.spawn(unwrap!(display_task(
        display,
        ubos_screen::oled::Oled,
        display_sources
    )));

    let mut spi_config = SpiConfig::default();
    spi_config.frequency = config::Spi::FREQUENCY;
    let spi = Spi::new(
        hw.spi, hw.sck, hw.mosi, hw.miso, hw.rx_dma, hw.tx_dma, Irqs, spi_config,
    );
    let chip_select = Output::new(hw.cs, Level::High);
    let phy_int = Input::new(hw.phy_int, Pull::Up);
    let phy_reset = Output::new(hw.phy_reset, Level::High);

    let mac_addr = runners.net.publish_mac(
        config::MACHINE.control_board.mac_family,
        ubos_rp::boot::chip_id(),
    );
    static STATE: StaticCell<State<8, 8>> = StaticCell::new();
    let state = STATE.init(State::<8, 8>::new());
    let Ok(ethernet_spi) = ExclusiveDevice::new(spi, chip_select, Delay);
    let (device, runner) =
        ubos_rp::boot::wiznet_or_reset(mac_addr, state, ethernet_spi, phy_int, phy_reset).await;
    spawner.spawn(unwrap!(ethernet_task(runner)));

    let seeds = ubos_rp::boot::seeds_from_trng(hw.trng, Irqs).await;

    // For the slack above the asserted minimum, see
    // `firmware/rp2040/src/main.rs`.
    const STACK_SOCKETS: usize = 24;
    ubos_net::assert_stack_sockets!(
        STACK_SOCKETS,
        config::MACHINE.control_board.http_pool_sizes.http,
        config::MACHINE.control_board.http_pool_sizes.metrics,
    );
    let (net_config, mdns_hostname) =
        ubos_firmware::net::bring_up::<{ config::Board::MDNS_HOSTNAME_BASE.len() }>(
            handles.config,
            config::Board::MDNS_HOSTNAME_BASE,
            mac_addr[5],
        )
        .await;

    static RESOURCES: StaticCell<StackResources<STACK_SOCKETS>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        device,
        net_config,
        RESOURCES.init(StackResources::new()),
        seeds.net,
    );
    spawner.spawn(unwrap!(net_task(runner)));

    ubos_auth::csprng::seed_csprng(seeds.csprng);
    let stratum_shared =
        ubos_firmware::init_stratum(seeds.sv2, config::CHIP.chip_descriptor().rolls_ntime);

    spawner.spawn(unwrap!(ntp_sync_task(stack, runners.net)));

    spawner.spawn(unwrap!(mdns_task(stack, mdns_hostname)));

    spawner.spawn(unwrap!(pool_weights_task(handles.config)));

    info!("waiting for dhcp");
    let config = net::wait_for_config(stack, runners.net).await;
    info!("ip address: {:?}", config.address.address());

    for slot in 0..POOL_SLOTS {
        spawner.spawn(unwrap!(stratum_client_task(
            stack,
            slot,
            &ASIC_SESSION,
            stratum_shared,
            handles.config
        )));
    }

    // Registered before the REST API workers, so the OTA endpoints answer
    // from the first request.
    ubos_api::register_ota_target(ota_target).await;

    // Reclaims an abandoned chunk-ack session, so a client that vanishes
    // mid-upload does not strand the board with mining stopped.
    spawner.spawn(unwrap!(ota_watchdog_task(handles.manager)));
    spawner.spawn(unwrap!(network_control_task(
        stack,
        runners.net,
        handles.config
    )));

    let hardware_identity = HARDWARE_IDENTITY.init(identity);
    serve_all(
        spawner,
        stack,
        handles,
        config::MACHINE.control_board.name,
        hardware_identity,
    )
    .await;
}
