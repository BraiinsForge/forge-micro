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

//! BM1370 chip-side wiring for the ubos-mining backend.
//!
//! `chain_task` runs on core 1; every other task here is on core 0.
//! "Long-running tasks" in [`ubos_mining`] says what each task does.
//!
//! # Topology
//!
//! `config::Board` names the pad of each signal.
//!
//! ```text
//! +----------------------+    UART1 (BM1370 serial)              +--------------+
//! | firmware/hashnode    |<------------------------------------->| 4-chip       |
//! |                      |    I2C1 (SIC45x PSU + sensors)        | BM1370       |
//! | chain_task  (core1)  |<------------------------------------->| hashboard    |
//! | miner_task  (core0)  |    hashboard reset                    |              |
//! | psu_task             |<------------------------------------->|              |
//! +----------------------+    SIC_EN rail gate                   +--------------+
//! ```

/// The board's single hashboard chain.
pub static CHAINS: [ubos_mining::chain::Handle; crate::config::CHAINS] =
    ubos_mining::chain::Handle::table();

ubos_mining::chain_task!(
    chains = CHAINS,
    ubos_rp::uart::MinerUart,
    BoardResetPin,
    ubos_firmware::AsicSession<{ crate::POOL_SLOTS }>,
    ubos_asic::Bm13xxDriver,
    ubos_mining::scheduler::FeeScheduler<{ crate::POOL_SLOTS }>
);

/// The reset line is one push-pull output with no timings, so the shared
/// newtype drives it.
pub type BoardResetPin = ubos_mining::reset::OutputResetPin<embassy_rp::gpio::Output<'static>>;

ubos_mining::miner_task!(
    &crate::config::MACHINE,
    crate::config::CHAINS,
    crate::config::TunerSet
);
