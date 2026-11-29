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

use embassy_sync::once_lock::OnceLock;

use crate::Severity;

/// Width of a single argument as stored in the [`crate::EventRecord`] payload.
///
/// The decoder reads arg values from the payload using these widths,
/// so the record itself carries no per-arg type tags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArgWidth {
    U8,
    U16,
    U32,
    I8,
    I16,
    I32,
    /// A temperature, stored as its signed 32-bit millicelsius. The browser
    /// shows it in degrees.
    Temperature,
    /// A frequency, stored as its unsigned 32-bit kHz. The browser shows it
    /// in MHz.
    Frequency,
    /// A voltage, stored as its unsigned 32-bit mV. The browser shows it in
    /// volts.
    Voltage,
    /// A power, stored as its unsigned 32-bit mW. The browser shows it in
    /// watts.
    Power,
    /// An efficiency, stored as its unsigned 32-bit mJ/TH. The browser shows
    /// it in J/TH.
    Efficiency,
}

/// Maximum byte length of an event format string.
///
/// The `/api/system/events/catalog` route serialises each [`EventDef`]
/// into a fixed `DEF_JSON_MAX`-byte buffer with roughly 88 bytes of fixed
/// overhead, leaving 168 bytes for the escaped `fmt`. This 160-byte bound,
/// enforced by the [`crate::events!`] macro at compile time, sits below that so
/// a handful of escaped `"`/`\` characters cannot push the serialised
/// form over budget.
pub const MAX_FMT_LEN: usize = 160;

/// Static descriptor for one event type, used by the HTTP `/catalog` endpoint.
///
/// One `EventDef` is generated per entry by the [`crate::events!`] macro and
/// collected into a `pub static CATALOG` slice in the generated `events`
/// module. Firmware assembles per-crate catalogs into a single registry
/// served to the browser.
#[derive(Clone, Copy, Debug)]
pub struct EventDef {
    /// Matches the [`crate::EventRecord::code`] recorded for this event.
    pub code: u32,
    /// Declared severity of this event.
    pub severity: Severity,
    /// Positional `{}` format string rendered by the browser.
    pub fmt: &'static str,
    /// Argument widths in declaration order, used by the browser decoder.
    pub args: &'static [ArgWidth],
}

/// The per-crate event catalogs, injected by firmware at boot.
///
/// Each subsystem crate's `events!` macro emits a `CATALOG`; firmware
/// assembles those into one `&[&[EventDef]]` and installs it here so the
/// `/catalog` HTTP endpoint can serve the decode table. See [`catalogs`]
/// for its behaviour before `set_catalogs` runs.
///
/// A `OnceLock` rather than a `Mutex`, because the slot is written once and
/// read many times, and `catalogs()` should not pay a critical section for
/// every read of a value that never changes after boot. `OnceLock::init`
/// stores the value and then marks the slot ready with a relaxed store, and
/// `try_get` reads that flag relaxed too, so a relaxed store does not by
/// itself publish the value to another core. That is safe here only because
/// every board starts its second core after `set_catalogs` runs, and a core
/// start orders memory between the two cores.
static CATALOGS: OnceLock<&'static [&'static [EventDef]]> = OnceLock::new();

/// Installs the assembled per-crate catalogs. Called once at boot.
///
/// Installs once: a stray second call keeps the first catalogs rather than
/// replacing them, mirroring [`crate::init`]'s install-once discipline. `init`
/// returns `Err` on a second call; that error is deliberately discarded.
pub fn set_catalogs(catalogs: &'static [&'static [EventDef]]) {
    let _ = CATALOGS.init(catalogs);
}

/// Returns the installed catalogs, or an empty slice before `set_catalogs`.
///
/// Uses `try_get`, not `get`: `get` returns a future that busy-polls the
/// executor until the slot is filled, which is only useful for a value
/// installed after other tasks start awaiting it. `try_get` is a single
/// relaxed load and returns immediately either way.
#[must_use]
pub fn catalogs() -> &'static [&'static [EventDef]] {
    CATALOGS.try_get().copied().unwrap_or(&[])
}

/// Returns `true` if every event `code` across all catalogs in `registry` is
/// unique. Codes are [`crate::const_fnv1a`] hashes assembled from several crates
/// at the firmware site, so a collision would silently merge two events in
/// the decode table; `const` so this can run inside a compile-time
/// `assert!` over the assembled registry.
#[must_use]
pub const fn codes_unique(registry: &[&[EventDef]]) -> bool {
    let mut catalog = 0;
    while catalog < registry.len() {
        let events = registry[catalog];
        let mut index = 0;
        while index < events.len() {
            if count_code(registry, events[index].code) > 1 {
                return false;
            }
            index += 1;
        }
        catalog += 1;
    }
    true
}

/// Counts how many events across all catalogs in `registry` carry `code`.
const fn count_code(registry: &[&[EventDef]], code: u32) -> usize {
    let mut total = 0;
    let mut catalog = 0;
    while catalog < registry.len() {
        let events = registry[catalog];
        let mut index = 0;
        while index < events.len() {
            if events[index].code == code {
                total += 1;
            }
            index += 1;
        }
        catalog += 1;
    }
    total
}

#[cfg(test)]
#[path = "tests/catalog.rs"]
mod tests;
