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

//! User-facing event log for ubos firmware.
//!
//! Provides a fixed-capacity RAM ring of encoded event records, readable
//! over HTTP without a probe attached. This is a separate mechanism from
//! `defmt`/RTT developer logging: RTT requires a probe and is lost on
//! every reset; the event ring is read over HTTP and survives warm resets
//! on boards that place the backing buffer in retained RAM.
//!
//! # Design rationale
//!
//! "Logs" and "events" are kept strictly separate. Logs are the
//! `defmt`/`ubos-logging` developer facade: volatile, probe-only,
//! high-rate tracing. Events are curated user-facing state transitions
//! with per-event severity declared in the catalog, never chosen at the
//! call site, and a high-rate trace such as every ramp hop stays on RTT
//! and never enters the ring. An `events::` call also emits a paired RTT
//! line, and a subsystem keeping an additional manual `defmt` line beside
//! it for richer detail or a different severity is deliberate, not
//! redundant.
//!
//! The ring never touches flash. On dual-core boards a blocking flash
//! write must hand-shake the mining core to a stop, and under load that
//! handshake has been measured to stall past the hardware watchdog
//! ceiling, so any flash write on a running miner risks a watchdog
//! reset. The cost is durability across a true power-off; retained RAM
//! recovers the resets that matter most: watchdog, software reset, and
//! crash-then-watchdog.
//!
//! The HTTP endpoint polls rather than streams. Server-Sent Events and
//! `WebSockets` each hold a connection open per listener, and the API
//! server runs only two workers, so one open Events tab on SSE would pin
//! a worker for its entire lifetime. Incremental polling via
//! `?since=<seq>` delivers only new events with no held connection and
//! no worker pinned.
//!
//! Records are encoded, not text, in the same spirit as `defmt`: the
//! record stores [`const_fnv1a`]'s stable code plus raw little-endian
//! args, and the browser formats them against the catalog served from
//! device rodata. The scheme is first-party rather than a defmt capture
//! because reusing defmt would mean owning a version-pinned browser port
//! of `defmt-decoder` covering defmt's whole format language; the
//! first-party format is instead positional `{}` over six integer widths,
//! five units and the cause of [`cause!`].
//!
//! Every record carries one `ts: u32` from the injected wall clock:
//! seconds since boot before NTP sync, Unix-epoch seconds after. The
//! magnitude discriminates the two, so there is no synced flag and no
//! backfill. `seq` carries the total order; `ts` is display-only.
//!
//! A reader that needs a wall time for an uptime `ts` takes it from two
//! events. `boot` of `ubos-firmware` is the first record of each boot, so
//! it splits the ring into boots. `ntp_synced` of `ubos-net` carries the
//! Unix time of the boot, and the reader adds it to each uptime `ts` of
//! the same boot. A boot with no `ntp_synced` has no wall time.
//!
//! A task that follows the ring holds a [`Reader`]. The reader keeps the
//! `seq` that the task is past, and its wait ends when [`record`] writes
//! a record. [`Reader::of_this_boot`] starts past the records that a
//! warm reset kept, because the ring knows where this boot began. The
//! HTTP route reads with [`snapshot_after`] and the cursor that the
//! request of a client carries. [`Reader::WAITERS`] tasks can wait at
//! once. The one task that waits is the telemetry reporter of a
//! product, which the internal repository holds.
//!
//! The ring counts the records of each severity since boot. It pushes
//! each new count as the series `events_recorded`, and [`recorded`] reads
//! one. A ring that survived a warm reset holds records of the boot
//! before, and the counts leave them out.
//!
//! A cause records why an event fired, as one `u8` that numbers a word.
//! The catalog serves the words, so the browser shows the word and a
//! record keeps its 24 bytes. The words of a cause only grow at the end,
//! because a record written by older firmware stores the number.
//!
//! No crate lists the events of another. The macro puts each definition in
//! the link section `ubos_events`, and [`catalog`] reads the section of the
//! image, so the catalog of a board holds the events of every crate that
//! the board links. Two events of one name fail the link of the image,
//! and `ubos-firmware` records at each boot two names that share a code.
//!
//! # Usage
//!
//! Declare events in a subsystem crate with the [`events!`] macro:
//!
//! ```rust
//! ubos_events::events! {
//!     fan_speed_limited(percent: u8) warn  = "The fan speed is limited to {} %",
//!     sensor_lost()                  error = "The temperature sensor does not answer",
//! }
//! events::fan_speed_limited(60);
//! events::sensor_lost();
//! ```
//!
//! A name follows the scheme in `docs/EVENTS.md`. The code of an event is
//! a hash of its name, so a rename changes the code.
//!
//! An argument that is a cause names a type that [`cause!`] declared:
//!
//! ```rust
//! ubos_events::cause! {
//!     pub enum OtaCause { Verify = "verify", Image = "image", Hardware = "hardware" }
//! }
//! ubos_events::events! {
//!     ota_failed(cause: OtaCause) error = "Update failed: {}",
//! }
//! # fn main() {
//! events::ota_failed(OtaCause::Verify);
//! # }
//! ```
//!
//! Firmware owns the backing [`RetainedRing`] and initialises the ring once at
//! boot. Retained RAM, a `.uninit` section on cortex-m or RTC fast RAM on
//! esp32s3, lets the ring survive a warm reset:
//!
//! ```rust
//! # fn wall_clock_secs() -> u64 { 0 }
//! static mut BACKING: ubos_events::RetainedRing<128> = ubos_events::RetainedRing::new();
//! // Safety: called once at boot before any task is spawned.
//! ubos_events::init(unsafe { &mut *core::ptr::addr_of_mut!(BACKING) }, wall_clock_secs);
//! ```
//!
//! # HTTP routes
//!
//! `ubos-api` serves the ring on two routes. Both need a login, like every
//! other route under `/api/`, and a request with no login gets `401`.
//!
//! | Method | Path                         | Description                                  |
//! |--------|------------------------------|----------------------------------------------|
//! | GET    | `/api/system/events`         | The records of the ring, oldest first        |
//! | GET    | `/api/system/events/catalog` | The table that turns a record into a message |
//!
//! `GET /api/system/events` answers `{"events":[...]}`. The query
//! `?since=<seq>` returns only the records with a larger `seq`, so a client
//! that keeps the highest `seq` it has seen reads only the new records. If
//! the ring has overwritten records after `since`, the answer starts at the
//! oldest record that is left, and the jump in `seq` shows the gap. A `since`
//! that is not a number counts as 0.
//!
//! Each entry of `events` is one [`EventRecord`] with these keys:
//!
//! | Key    | Meaning                                                               |
//! |--------|-----------------------------------------------------------------------|
//! | `seq`  | The position of the record. It grows by one for each record.          |
//! | `ts`   | Seconds since boot before the first NTP sync, Unix seconds after it.  |
//! | `sev`  | `"info"`, `"warn"` or `"error"`.                                      |
//! | `code` | The code of the event. The catalog entry with this code describes it. |
//! | `args` | The values of the event as 22 lower-case hex digits, 11 bytes.        |
//!
//! `GET /api/system/events/catalog` answers an array with one [`EventDef`]
//! for each event that the firmware can record. An entry has `code`, `sev`,
//! `fmt` and `args`. The text `fmt` has one `{}` for each entry of `args`, in order.
//! Each entry of `args` is one [`ArgWidth`], and it gives the width of one
//! value in the `args` of a record:
//!
//! | Entry of `args`   | Bytes | How a client shows the value                   |
//! |-------------------|-------|------------------------------------------------|
//! | `"u8"`, `"i8"`    | 1     | An integer.                                    |
//! | `"u16"`, `"i16"`  | 2     | An integer.                                    |
//! | `"u32"`, `"i32"`  | 4     | An integer.                                    |
//! | `"temperature"`   | 4     | Signed millidegrees Celsius, shown in degrees. |
//! | `"frequency"`     | 4     | kHz, shown in MHz.                             |
//! | `"voltage"`       | 4     | mV, shown in volts.                            |
//! | `"power"`         | 4     | mW, shown in watts.                            |
//! | `"efficiency"`    | 4     | mJ/TH, shown in J/TH.                          |
//! | `{"cause":[...]}` | 1     | The word at the index that the byte gives.     |
//!
//! The words of a cause are in the order of their numbers. A client shows
//! the number when the list has no word at that index. The catalog of one
//! board can hold more entries than the catalog of another, because a board
//! adds its own entries. A record whose code is not in the catalog has no
//! message, and a client shows its code.
//!
//! # The `events_recorded` series
//!
//! `events_recorded` is the number of records that the event ring wrote
//! since boot, one series for each value `info`, `warn` and `error` of
//! the label `severity`. A ring that survived a warm reset holds records
//! of the boot before, and the counts leave them out, so the sum of the
//! three series is no match for the `seq` of a record.
//!
//! The ring pushes the count of a severity at each record of that
//! severity, as a constant. A record before the install of the store
//! pushes nothing. The next record of that severity carries the full
//! count, so it repairs that gap and a dropped push the same way, and a
//! severity with no record after the install has no series.
//!
//! The push comes after the ring releases its lock. Two cores that
//! record at the same time can then push their counts in the wrong
//! order, and the next record of that severity repairs that too. The
//! three series keep three slots of the series map for the whole run.

#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(all(feature = "test-util", target_os = "none"))]
compile_error!("`test-util` makes test helpers public. Do not enable it for a bare-metal target.");

mod catalog;
mod cause;
mod counts;
mod macros;
mod reader;
mod record;
mod ring;
#[cfg(feature = "test-util")]
pub mod test_util;

pub use catalog::{
    ArgWidth, EventDef, MAX_CAUSE_JSON, MAX_FMT_LEN, catalog, cause_json_len, duplicate_code,
};
pub use cause::{Cause, words_valid};
pub use reader::Reader;
pub use record::{Arg, EventRecord, Severity, const_fnv1a};
pub use ring::{RetainedHeader, RetainedRing, init, latest_seq, record, recorded, snapshot_after};
pub use ubos_logging;
