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

//! The seam to a screen: what it draws from, and what it yields.
//!
//! A screen yields fills. A fill is a rectangle and the colors that fill
//! it, row by row from its top-left corner, one color for each pixel.

use core::net::Ipv4Addr;

use embassy_time::Duration;
use embedded_graphics::primitives::Rectangle;
use ubos_core::units::{FanPwm, FanRpm, Hashrate, Temperature};
use ubos_mining::MiningState;
use ubos_psu::PsuReading;

/// The values that a screen shows at one moment, `None` for each one that
/// is unknown. A screen reads it alone, so a test states a frame without
/// a handle or a clock.
#[derive(Clone, Copy)]
pub struct Snapshot {
    /// The sum over the wired chains.
    pub hashrate: Hashrate,
    /// The hottest filtered reading of the kind that the fan control
    /// follows.
    pub temperature: Option<Temperature>,
    /// The target temperature of the fan control, `None` while the fan
    /// control follows none or has published no state.
    pub target: Option<Temperature>,
    /// The speed of the fastest fan, `None` on a board without a fan.
    pub fan_rpm: Option<FanRpm>,
    /// The duty of the fan output, `None` on a board without a fan.
    pub fan_pwm: Option<FanPwm>,
    /// The power and the output voltage of the PSU.
    pub psu: Option<PsuReading>,
    /// The time since the boot.
    pub uptime: Duration,
    /// `None` before the miner publishes its first state.
    pub state: Option<MiningState>,
    /// `None` while the network stack holds no address.
    pub ipv4: Option<Ipv4Addr>,
    /// The UTC time as seconds since the Unix epoch, from NTP.
    pub unix_secs: Option<u64>,
}

/// What a panel shows, as fills that [`run`](crate::task::run) sends to
/// the driver.
pub trait Screen {
    /// The color of a pixel of the panel that the screen draws for.
    type Color;

    /// The fills of the boot frame, which covers the whole panel.
    fn boot(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Self::Color>)>;

    /// The fills that replace the boot frame, drawn once before the first
    /// frame. They hold what no frame changes, and a screen whose frames
    /// cover the whole panel yields none.
    fn backdrop(&self) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Self::Color>)>;

    /// The fills of one frame, which cover what the frame before them
    /// drew.
    fn frame(
        &self,
        snapshot: &Snapshot,
    ) -> impl Iterator<Item = (Rectangle, impl Iterator<Item = Self::Color>)>;
}
