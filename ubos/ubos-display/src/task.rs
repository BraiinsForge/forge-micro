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

//! The display task: it reads the handles into a [`Snapshot`], gives it
//! to the [`Screen`] of the board and sends the fills that the screen
//! yields to the [`Panel`]. The board hands over a panel that is out of
//! reset and initialized.

use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::primitives::Rectangle;

use crate::screen::{Screen, Snapshot};

/// How long a panel holds its boot frame before the first frame replaces
/// it.
const BOOT_HOLD: Duration = Duration::from_secs(3);

/// How often a frame is drawn.
const REFRESH: Duration = Duration::from_secs(1);

/// A driver that the display task sends fills to.
// async_fn_in_trait: implementations run on a cooperative
// single-threaded executor, so the futures need no `Send` bound.
#[allow(async_fn_in_trait)]
pub trait Panel {
    /// The color of a pixel.
    type Color;
    /// The error of the bus.
    type Error;

    /// Fills `area` with `colors`, row by row from its top-left corner.
    ///
    /// # Errors
    ///
    /// Returns the error of the bus if a transfer fails.
    async fn fill(
        &mut self,
        area: Rectangle,
        colors: impl IntoIterator<Item = Self::Color>,
    ) -> Result<(), Self::Error>;

    /// Shows the fills since the last call, on a panel that keeps them in
    /// a framebuffer until then.
    ///
    /// # Errors
    ///
    /// Returns the error of the bus if a transfer fails.
    async fn show(&mut self) -> Result<(), Self::Error>;
}

/// The handles that the display task reads.
#[derive(Clone, Copy)]
pub struct Sources {
    /// The hashrate of the chains and the state of the miner.
    pub mining: ubos_mining::Handle,
    /// The filtered temperatures.
    pub thermal: ubos_thermal::Handle,
    /// The power and the output voltage of the PSU.
    pub psu: ubos_psu::Handle,
    /// The fan speed and duty, and whether the fan control follows a target.
    pub cooling: ubos_cooling::Handle,
    /// The IP address of the board and the time from NTP.
    pub net: ubos_net::net::Handle,
    /// The target temperature of the fan control.
    pub config: ubos_config::Handle,
}

impl Sources {
    /// What the handles and the clock say now.
    fn snapshot(self) -> Snapshot {
        let target = self
            .config
            .try_current()
            .map(|config| config.cooling.target);
        let fan = self.cooling.current();
        let net = self.net.current();
        Snapshot {
            hashrate: self.mining.chains().machine_hashrate(),
            temperature: target
                .zip(self.thermal.filtered())
                .and_then(|(target, sample)| sample.temp_stats(target.source))
                .map(|stats| stats.max),
            target: fan
                .and_then(|fan| fan.control_source)
                .and(target)
                .map(|target| target.temp),
            fan_rpm: fan.map(|fan| fan.rpms.fastest()),
            fan_pwm: fan.map(|fan| fan.pwm),
            psu: self.psu.current(),
            uptime: Duration::from_ticks(Instant::now().as_ticks()),
            state: self.mining.state(),
            ipv4: net.and_then(|net| net.ipv4),
            unix_secs: self.net.unix_secs(),
        }
    }
}

/// Shows the boot frame of `screen` on `panel` for a while, then a frame
/// from the `sources` once a second, forever.
///
/// Every result is dropped, because a transient fault of the bus must not
/// stop the display for good.
pub async fn run<P, S>(panel: &mut P, screen: &S, sources: Sources) -> !
where
    P: Panel,
    S: Screen<Color = P::Color>,
{
    fill(panel, screen.boot()).await;
    let _ = panel.show().await;
    Timer::after(BOOT_HOLD).await;
    fill(panel, screen.backdrop()).await;
    loop {
        let snapshot = sources.snapshot();
        fill(panel, screen.frame(&snapshot)).await;
        let _ = panel.show().await;
        Timer::after(REFRESH).await;
    }
}

async fn fill<P: Panel>(
    panel: &mut P,
    fills: impl Iterator<Item = (Rectangle, impl Iterator<Item = P::Color>)>,
) {
    for (area, colors) in fills {
        let _ = panel.fill(area, colors).await;
    }
}

/// Task shell around [`run`], for the panel and the screen of a board.
///
/// The task is always named `display_task`, so a module holds one call.
#[macro_export]
macro_rules! display_task {
    ($panel:ty, $screen:ty) => {
        #[embassy_executor::task]
        async fn display_task(
            mut panel: $panel,
            screen: $screen,
            sources: $crate::task::Sources,
        ) -> ! {
            $crate::task::run(&mut panel, &screen, sources).await
        }
    };
}
