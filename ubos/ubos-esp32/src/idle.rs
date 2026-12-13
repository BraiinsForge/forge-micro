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

//! The executor callbacks that record the idle time of their core.
//!
//! `esp_rtos::embassy::Executor::run_with_callbacks` has the hooks
//! `on_idle` and `before_poll`. [`IdleAccounting`] records the instant
//! in `on_idle` and adds the ticks since then in the `before_poll` of
//! the next iteration. `cpu_load` turns the idle time into
//! `cpu_busy_ratio`.
//!
//! The model that both platform crates share: `../../../docs/METRICS.md`.

use embassy_time::Instant;
use esp_rtos::embassy::Callbacks;

/// Brackets `flags.wait()` inside
/// `esp_rtos::embassy::Executor::run_with_callbacks`, which fires `on_idle`
/// only when the wait will actually block, so spurious wakes do not skew the
/// idle ticks recorded for `CPU_INDEX`.
pub struct IdleAccounting<const CPU_INDEX: usize> {
    idle_start: Option<Instant>,
}

impl<const CPU_INDEX: usize> IdleAccounting<CPU_INDEX> {
    /// The accounting of one core, which is not idle yet. An index past the
    /// count of cores fails the build.
    #[must_use]
    pub const fn new() -> Self {
        const {
            assert!(
                CPU_INDEX < crate::cpu_idle::MAX_CPUS,
                "CPU_INDEX exceeds MAX_CPUS"
            );
        }
        Self { idle_start: None }
    }
}

impl<const CPU_INDEX: usize> Default for IdleAccounting<CPU_INDEX> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CPU_INDEX: usize> Callbacks for IdleAccounting<CPU_INDEX> {
    fn before_poll(&mut self) {
        if let Some(start) = self.idle_start.take() {
            let elapsed = (Instant::now() - start).as_ticks();
            crate::cpu_idle::record_idle(CPU_INDEX, elapsed);
        }
    }

    fn on_idle(&mut self) {
        self.idle_start = Some(Instant::now());
    }
}
