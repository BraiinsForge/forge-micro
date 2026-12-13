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

//! Reset pin driven through the carrier's TCA9554 I/O expander.
//!
//! One line of the expander holds a hashboard's reset signal, active-low.
//! The other seven belong to whatever else the carrier wires to the expander,
//! so every write here changes this pin's bit alone and leaves the rest as
//! the device last reported them.
//!
//! The chain task on core 1 owns the reset line, and the async driver of
//! the I2C bus stays on the core that built it. So the line has two
//! ends: [`RemoteResetPin`] for the chain, and [`ExpanderResetPin`] for
//! a task on core 0 that writes what the other end asks.

use defmt::warn;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use tca9554::{Address, Tca9554};

use crate::i2c::{Bus, Device};

/// The direction register's power-on value: every line an input.
const ALL_INPUTS: u8 = 0xFF;

/// Builds the expander driver for one access, because its full type has
/// a part its crate keeps private and a field cannot name it.
fn expander(bus: &'static Bus) -> Tca9554<Device, impl Sized> {
    Tca9554::new(I2cDevice::new(bus), Address::standard())
}

/// One hashboard reset line on the expander.
pub struct ExpanderResetPin {
    bus: &'static Bus,
    pin_bit: u8,
    /// The output register as last written, so a transition can change
    /// this pin's bit and nothing else. Seeded from the device in `new`.
    outputs: u8,
}

impl ExpanderResetPin {
    /// Carve an expander handle from the shared I2C bus, configure the
    /// given pin as an output and assert reset by driving it low, so the
    /// miner task controls release timing. A failed expander access is
    /// logged and ignored, per [`ubos_mining::reset::ResetPin`].
    pub async fn new(bus: &'static Bus, pin_bit: u8) -> Self {
        let mut expander = expander(bus);
        // Both registers are read back first so the other lines keep
        // whatever state the carrier gave them. The pin is driven low
        // before it is switched to an output: the output latch powers up
        // high, so writing the direction first would briefly drive the
        // pin high and deassert reset before the output write lands.
        let outputs = expander.read_output().await.unwrap_or(0) & !pin_bit;
        let direction = expander.read_direction().await.unwrap_or(ALL_INPUTS) & !pin_bit;
        if expander.write_output(outputs).await.is_err()
            || expander.write_direction(direction).await.is_err()
        {
            warn!("expander: TCA9554 reset-pin init failed");
        }
        Self {
            bus,
            pin_bit,
            outputs,
        }
    }

    /// Write the port with this pin's bit set to `high` and the other
    /// bits as last written. The shadow follows the device only on a
    /// successful write, so a failed transition is retried from the
    /// state the device still holds.
    async fn set_pin(&mut self, high: bool, what: &str) {
        let outputs = if high {
            self.outputs | self.pin_bit
        } else {
            self.outputs & !self.pin_bit
        };
        if expander(self.bus).write_output(outputs).await.is_err() {
            warn!("expander: TCA9554 {} write failed", what);
            return;
        }
        self.outputs = outputs;
    }

    /// Write each level that the [`RemoteResetPin`] of `link` asks for,
    /// and answer it once the write is done.
    pub async fn serve(mut self, link: &'static ResetLink) -> ! {
        loop {
            let (tag, high) = link.request.receive().await;
            let what = if high { "exit_reset" } else { "enter_reset" };
            self.set_pin(high, what).await;
            link.done.signal(tag);
        }
    }
}

/// What joins the two ends of one reset line. Construct as a `static`.
pub struct ResetLink {
    /// The level to write, with the tag of the request.
    request: Channel<CriticalSectionRawMutex, (u32, bool), 1>,
    /// The tag of the request last written, so an answer to a request
    /// whose caller was dropped is not taken for the next one.
    done: Signal<CriticalSectionRawMutex, u32>,
}

impl ResetLink {
    /// A link with no request pending.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            request: Channel::new(),
            done: Signal::new(),
        }
    }
}

impl Default for ResetLink {
    fn default() -> Self {
        Self::new()
    }
}

/// The reset line as the chain task holds it.
pub struct RemoteResetPin {
    link: &'static ResetLink,
    next_tag: u32,
}

impl RemoteResetPin {
    /// The chain end of `link`. One line has one such end, because the answers
    /// carry the tags of one counter.
    #[must_use]
    pub const fn new(link: &'static ResetLink) -> Self {
        Self { link, next_tag: 0 }
    }

    /// Ask the other end for the level and wait until it is written.
    ///
    /// CAUTION: the chain task cannot park while it waits here, and a
    /// flash access on core 0 spins for the park without running the task
    /// that writes the level. A flash access that starts during this wait
    /// therefore misses its park and is refused.
    async fn set(&mut self, high: bool) {
        let tag = self.next_tag;
        self.next_tag = tag.wrapping_add(1);
        self.link.request.send((tag, high)).await;
        while self.link.done.wait().await != tag {}
    }
}

impl ubos_mining::reset::ResetPin for RemoteResetPin {
    async fn enter_reset(&mut self) {
        self.set(false).await;
    }

    async fn exit_reset(&mut self) {
        self.set(true).await;
    }
}
