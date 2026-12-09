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

//! What the tests of several modules share.

// The crate is `#![no_std]`; the host test binary links std for the heap
// that holds each test's park.
extern crate std;

use crate::park::Park;

/// A park of its own for the calling test, leaked so that it is `'static`
/// as `Chain::run` asks. One test's request or worker count then reaches
/// no other test.
pub(crate) fn park() -> &'static Park {
    std::boxed::Box::leak(std::boxed::Box::new(Park::new()))
}

/// The config that a first boot builds for the hashboard these tests
/// drive, on its fixed tuning.
pub(crate) fn default_config() -> ubos_config::Config {
    ubos_config::Config::for_board(
        &ubos_machine::BMM101_HASHBOARD.defaults,
        ubos_config::DefaultTuning::Fixed,
    )
}

/// The thermal handle of the test process with its runner, taken once,
/// because each chain, the miner and the PSU task hold the same handle.
pub(crate) static THERMAL: std::sync::OnceLock<(ubos_thermal::Runner, ubos_thermal::Handle)> =
    std::sync::OnceLock::new();

/// The thermal handle a board takes in `main`.
pub(crate) fn thermal() -> ubos_thermal::Handle {
    THERMAL.get_or_init(ubos_thermal::Handle::take).1
}

/// The reset pin of a chain in a test that reads no reset call.
pub(crate) struct NoResetPin;

impl crate::reset::ResetPin for NoResetPin {
    async fn enter_reset(&mut self) {}

    async fn exit_reset(&mut self) {}
}
