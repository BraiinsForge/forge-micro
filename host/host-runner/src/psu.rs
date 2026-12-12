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

//! Workspace-static `BmmPsuDriver` over the Linux i2c-dev bus.
//!
//! `UBOS_I2C_BUS=/dev/i2c-N` names the bus, and `/dev/i2c-0` is the bus
//! when the env var is unset. When the env var is empty or the bus does
//! not open, `open()` returns `None` and the runner skips the miner
//! spawn, and every other task reads the handle that `absent` returns
//! instead.
//!
//! The host harness is not one of the boards, so it builds its driver
//! from `BMM_PSU`, the descriptor that every miniminer holds, and cannot
//! drift from the firmware.

use embedded_i2c_unix::I2c as HostI2c;
use log::{error, info};
use ubos_psu::{BMM_PSU, BmmPsu, PowerSupply};

/// Env var that points at the i2c-dev character device wired to the
/// BMM101 PSU. Empty means no hashboard is attached and the runner
/// skips the miner.
pub const I2C_BUS_ENV: &str = "UBOS_I2C_BUS";

ubos_psu::psu!(BmmPsu, HostI2c);

/// Returns `None` if the env var is empty or the bus cannot be opened.
pub fn open() -> Option<&'static mut PowerSupply<BoardPsu>> {
    let env_path = std::env::var(I2C_BUS_ENV);
    let path = env_path.as_deref().unwrap_or("/dev/i2c-0");
    if path.is_empty() {
        return None;
    }
    let i2c = match HostI2c::open(path) {
        Ok(i2c) => i2c,
        Err(error) => {
            error!("psu: cannot open {path}: {error}");
            return None;
        }
    };
    info!("psu: opened {path}");
    Some(init(&BMM_PSU, i2c))
}
