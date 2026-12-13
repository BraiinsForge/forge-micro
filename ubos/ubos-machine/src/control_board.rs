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

//! Control-board descriptors.
//!
//! # HTTP pool depths
//!
//! The pool depths are per board, because the RAM budget is not shared.
//! Each board takes the largest depth its RAM links, and the
//! [`HttpPoolSizes`] of its `CONTROL_BOARD_*` constant holds the shipped
//! depths. The buffer sizes are the same on every board; they are the
//! constants of `ubos_http::consts::Http` and
//! `ubos_prometheus::Prometheus`.
//!
//! - **bmm-pico, rp2350, hashnode, forge-axe:** ample SRAM, and they
//!   share the deepest pools: [`CONTROL_BOARD_BMM_ADAPTER`],
//!   [`CONTROL_BOARD_RP2350`], [`CONTROL_BOARD_HASHNODE`] and
//!   [`FORGE_AXE_HTTP_POOL_SIZES`].
//! - **esp32s3:** the stack floor of its link bounds the pool, as
//!   [`CONTROL_BOARD_ESP32S3`] says.
//! - **rp2040:** tight, and at the floor, as [`CONTROL_BOARD_RP2040`]
//!   says.
//!
//! The link is what finds the ceiling of a board: see "Pool size is
//! bounded at link time" in `ubos_http::serve`.
//!
//! # Names
//!
//! Each `name` is the name of the real hardware.
//! [`CONTROL_BOARD_BMM_ADAPTER`] is a Wiznet W5500-EVB-Pico2 module on
//! the BMM Adapter carrier, so its name is that of the module, and the
//! board crate that builds for it keeps the directory name `bmm-pico`.
//! [`CONTROL_BOARD_HASHNODE`] and [`HASHNODE`](crate::HASHNODE) name the
//! product and not its hashboard: see "Names" in [`crate::hashboard`].

use ubos_eeprom::forge::ControlBoardEepromLayout;

use crate::forge_axe::{FORGE_AXE_EVENT_LOG_CAPACITY, FORGE_AXE_HTTP_POOL_SIZES};
use crate::platform::{ESP32S3, PlatformDescriptor, RP2040, RP2350};

/// The sizes of the two HTTP worker pools of a board. Each size is the
/// task pool of one listener, so it is fixed at build time.
#[derive(Clone, Copy)]
pub struct HttpPoolSizes {
    /// Number of concurrent connections the one HTTP listener serves. A
    /// connection that stays open holds its slot, so this is the ceiling
    /// on simultaneous connections rather than on clients: count two for
    /// each browser and one for each machine client.
    ///
    /// Two is the floor on every board. A single slot puts the OTA
    /// recovery path behind whatever worker an open dashboard holds, and
    /// that is the path a wedged board is recovered over. It also leaves
    /// a board with an open page unreachable to every other client,
    /// because the 2 s poll holds that one worker.
    ///
    /// A slot costs more than the buffers it names, because every slot
    /// must be able to serve the REST API, whose handler future is far
    /// larger than the dashboard's.
    pub http: usize,
    /// Number of workers of the metrics listener, which keeps a pool of
    /// its own so a Prometheus scrape draws its own worker instead of
    /// contending for the shared pool.
    ///
    /// The depth has no effect on a board built without the `metrics`
    /// feature, which `rp2040` is by default.
    pub metrics: usize,
}

/// The board the firmware runs on.
///
/// Carries the platform, the MAC family byte, the HTTP pool sizes, and
/// the event-log ring capacity. Realization details that a
/// trait already abstracts stay out: the pin and peripheral wiring is a
/// type-level concern the binary expresses directly, and the fan PWM
/// mechanism is abstracted by the `ubos_cooling::FanOutput` trait.
#[derive(Clone, Copy)]
pub struct ControlBoardDescriptor {
    /// Product name reported to external clients.
    pub name: &'static str,
    /// The MCU this board is built around.
    pub platform: PlatformDescriptor,
    /// MAC address family byte. The runtime folds a per-unit id into the
    /// remaining octets so each board type self-assigns stable, distinct
    /// MACs on a shared segment.
    pub mac_family: u8,
    /// The sizes of the HTTP worker pools.
    pub http_pool_sizes: HttpPoolSizes,
    /// Capacity of the retained event-log ring.
    pub event_log_capacity: usize,
    /// The layout of the board-specific data at the start of the reserved
    /// bytes of the Forge EEPROM of the board, or `None` on a board without
    /// one.
    pub eeprom_layout: Option<ControlBoardEepromLayout>,
}

/// The pools and the event ring are sized down for this RAM-constrained
/// board. The HTTP pool is at the floor with the default buffer sizes:
/// raising it needs a buffer trim first, and the `StackResources` of the
/// board must be re-checked.
pub const CONTROL_BOARD_RP2040: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "W6100-EVB-Pico",
    platform: RP2040,
    mac_family: 0x01,
    http_pool_sizes: HttpPoolSizes {
        http: 2,
        metrics: 1,
    },
    event_log_capacity: 32,
    eeprom_layout: None,
};

/// The W6100-EVB-Pico2, with the pools and the event ring at their full
/// sizes.
pub const CONTROL_BOARD_RP2350: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "W6100-EVB-Pico2",
    platform: RP2350,
    mac_family: 0x02,
    http_pool_sizes: HttpPoolSizes {
        http: 8,
        metrics: 5,
    },
    event_log_capacity: 128,
    eeprom_layout: None,
};

/// A W5500-EVB-Pico2 module on Braiins' own "BMM Adapter" carrier PCB,
/// which wires it into the miniminer's hashboard and PSU header. The
/// carrier is an interposer, not the control board product itself, so the
/// reported name names the module.
pub const CONTROL_BOARD_BMM_ADAPTER: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "W5500-EVB-Pico2",
    platform: RP2350,
    mac_family: 0x03,
    http_pool_sizes: HttpPoolSizes {
        http: 8,
        metrics: 5,
    },
    event_log_capacity: 128,
    eeprom_layout: None,
};

/// The pool lives in `.bss`, which shares `dram_seg` with the core-0
/// stack, so an oversized pool starves the boot stack and trips the
/// esp-hal stack-guard during `embassy_net::new`. The esp32s3 `build.rs`
/// link-time assert enforces the resulting stack floor, and 4 is the
/// deepest pool that clears it.
pub const CONTROL_BOARD_ESP32S3: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "Waveshare ESP32-S3-LCD-Driver-Board W5100S",
    platform: ESP32S3,
    mac_family: 0x05,
    http_pool_sizes: HttpPoolSizes {
        http: 4,
        metrics: 3,
    },
    event_log_capacity: 128,
    eeprom_layout: None,
};

/// Control board and hashboard are one integrated product, so the name
/// matches `crate::BFMX4_HASHBOARD.model` rather than naming a
/// separate control-board PCB. The RP2350B here has the same core and
/// target as the RP2350A, so it reuses the `RP2350` platform.
pub const CONTROL_BOARD_HASHNODE: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "Braiins Forge Miner x4",
    platform: RP2350,
    mac_family: 0x04,
    http_pool_sizes: HttpPoolSizes {
        http: 8,
        metrics: 5,
    },
    event_log_capacity: 128,
    eeprom_layout: None,
};

/// Control board and hashboard are one integrated product, so the name
/// matches `crate::FORGE_AXE_HASHBOARD.model`. The RP2350B here
/// differs from the RP2350A only in package and GPIO count, so it reuses
/// the `RP2350` platform.
pub const CONTROL_BOARD_FORGE_AXE: ControlBoardDescriptor = ControlBoardDescriptor {
    name: "Forge Axe",
    platform: RP2350,
    mac_family: 0x08,
    http_pool_sizes: FORGE_AXE_HTTP_POOL_SIZES,
    event_log_capacity: FORGE_AXE_EVENT_LOG_CAPACITY,
    eeprom_layout: Some(ControlBoardEepromLayout::V1),
};
