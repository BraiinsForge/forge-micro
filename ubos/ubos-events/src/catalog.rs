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
    /// A cause, stored as one byte that numbers a word. The catalog serves the
    /// words, and the browser shows the word of the number.
    Cause(&'static [&'static str]),
}

/// Bytes of catalog JSON that the words of the cause arguments of one
/// event may add.
///
/// The catalog route budgets this beside [`MAX_FMT_LEN`], and the
/// [`events!`](crate::events) macro enforces it at compile time.
pub const MAX_CAUSE_JSON: usize = 128;

/// Bytes of JSON a cause argument adds around its words: the object that
/// names it and the brackets of its list.
const CAUSE_JSON_FRAME: usize = 12;

/// The catalog JSON bytes that the cause arguments in `args` add.
#[must_use]
pub const fn cause_json_len(args: &[ArgWidth]) -> usize {
    let mut total = 0;
    let mut arg = 0;
    while arg < args.len() {
        if let ArgWidth::Cause(words) = args[arg] {
            total += CAUSE_JSON_FRAME;
            let mut word = 0;
            while word < words.len() {
                // Two quotes and a comma around the word.
                total += words[word].len() + 3;
                word += 1;
            }
        }
        arg += 1;
    }
    total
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

/// The event catalogs the firmware installed: the list of the open crates
/// and the list of the board.
#[derive(Clone, Copy)]
struct Installed {
    open: &'static [&'static [EventDef]],
    board: &'static [&'static [EventDef]],
}

/// The per-crate event catalogs, injected by firmware at boot.
///
/// Each subsystem crate's `events!` macro emits a `CATALOG`; firmware
/// assembles those into two `&[&[EventDef]]` lists, one of the open crates
/// and one of the board, and installs them here so the `/catalog` HTTP
/// endpoint can serve the decode table. See [`catalogs`] for its behaviour
/// before `set_catalogs` runs.
///
/// A `OnceLock` rather than a `Mutex`, because the slot is written once and
/// read many times, and `catalogs()` should not pay a critical section for
/// every read of a value that never changes after boot. `OnceLock::init`
/// stores the value and then marks the slot ready with a relaxed store, and
/// `try_get` reads that flag relaxed too, so a relaxed store does not by
/// itself publish the value to another core. That is safe here only because
/// every board starts its second core after `set_catalogs` runs, and a core
/// start orders memory between the two cores.
static CATALOGS: OnceLock<Installed> = OnceLock::new();

/// Installs the open list and the board list. Called once at boot.
///
/// Installs once: a stray second call keeps the first catalogs rather than
/// replacing them, mirroring [`crate::init`]'s install-once discipline. `init`
/// returns `Err` on a second call; that error is deliberately discarded.
pub fn set_catalogs(open: &'static [&'static [EventDef]], board: &'static [&'static [EventDef]]) {
    let _ = CATALOGS.init(Installed { open, board });
}

/// Returns the installed catalogs, the open list first, or none before
/// `set_catalogs`.
///
/// Uses `try_get`, not `get`: `get` returns a future that busy-polls the
/// executor until the slot is filled, which is only useful for a value
/// installed after other tasks start awaiting it. `try_get` is a single
/// relaxed load and returns immediately either way.
pub fn catalogs() -> impl Iterator<Item = &'static [EventDef]> {
    let installed = CATALOGS.try_get().copied().unwrap_or(Installed {
        open: &[],
        board: &[],
    });
    installed.open.iter().chain(installed.board).copied()
}

/// Returns `true` if every event `code` across all catalogs in `registry` is
/// unique. Codes are [`crate::const_fnv1a`] hashes assembled from several crates
/// at the firmware site, so a collision would silently merge two events in
/// the decode table; `const` so this can run inside a compile-time
/// `assert!` over the assembled registry.
#[must_use]
pub const fn codes_unique(registry: &[&[EventDef]]) -> bool {
    codes_unique_with(registry, &[])
}

/// Returns `true` if every event `code` across the catalogs of `open` and
/// of `board` is unique. A board list is checked against the open list, so
/// a board event cannot take the code of an open event.
#[must_use]
pub const fn codes_unique_with(open: &[&[EventDef]], board: &[&[EventDef]]) -> bool {
    each_code_once(open, open, board) && each_code_once(board, open, board)
}

/// Returns `true` if every code in `registry` occurs once across `open` and
/// `board` together.
const fn each_code_once(
    registry: &[&[EventDef]],
    open: &[&[EventDef]],
    board: &[&[EventDef]],
) -> bool {
    let mut catalog = 0;
    while catalog < registry.len() {
        let events = registry[catalog];
        let mut index = 0;
        while index < events.len() {
            let code = events[index].code;
            if count_code(open, code) + count_code(board, code) > 1 {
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

/// Keeps the link section in an image that declares no event, so its two
/// bounds always resolve.
#[used]
#[unsafe(link_section = "ubos_events")]
static NO_EVENT: [EventDef; 0] = [];

// The linker defines the two bounds of a section whose name is a C
// identifier.
unsafe extern "Rust" {
    #[link_name = "__start_ubos_events"]
    static SECTION_START: EventDef;
    #[link_name = "__stop_ubos_events"]
    static SECTION_END: EventDef;
}

/// The definition of every event that a crate of this image declares.
///
/// The [`events!`](crate::events) macro puts each definition in the link
/// section `ubos_events`, and the linker joins the sections of all crates,
/// so no crate lists the events of another.
#[must_use]
pub fn catalog() -> &'static [EventDef] {
    let start = &raw const SECTION_START;
    let end = &raw const SECTION_END;
    let count = (end.addr() - start.addr()) / size_of::<EventDef>();
    // SAFETY: The section holds `EventDef` statics and nothing else, the
    // linker lays them end to end between the two bounds, and they never
    // change.
    unsafe { core::slice::from_raw_parts(start, count) }
}

/// A code that two definitions in `defs` share, or `None` when each code
/// occurs once.
///
/// A code is the [`crate::const_fnv1a`] hash of the name of its event, and
/// the names come from several crates, so two can meet in one image. The
/// decode table would then show one message for both events.
#[must_use]
pub const fn duplicate_code(defs: &[EventDef]) -> Option<u32> {
    let mut index = 0;
    while index < defs.len() {
        let mut other = index + 1;
        while other < defs.len() {
            if defs[index].code == defs[other].code {
                return Some(defs[index].code);
            }
            other += 1;
        }
        index += 1;
    }
    None
}

#[cfg(test)]
#[path = "tests/catalog.rs"]
mod tests;
