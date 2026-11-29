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

//! What the tests of this crate share: the lock of the mock clock and
//! the config of the hashboard they run on.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Serialises every test that reads the mock clock: they share the
/// clock, the config watch and the global gauge channel.
static LOOP_MUTEX: Mutex<()> = Mutex::new(());

/// A poisoned lock only means an earlier test panicked.
pub(crate) fn clock() -> MutexGuard<'static, ()> {
    LOOP_MUTEX.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The config that a first boot builds for the hashboard the tests run
/// on.
pub(crate) fn default_config() -> ubos_config::Config {
    ubos_config::Config::for_board(
        &ubos_machine::BMM101_HASHBOARD.defaults,
        ubos_config::DefaultTuning::Fixed,
    )
}
