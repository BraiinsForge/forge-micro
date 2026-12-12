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

//! Bitmain `BM13xx` chip family: wire framing, register layouts, and the
//! per-chip bring-up recipe.
//!
//! Everything here is specific to the Bitmain register protocol —
//! `0x55 0xAA` framed commands, CRC5 control frames, CRC16 work frames,
//! and the register model the crate-private `chip::ChipProtocol` recipe
//! drives over the register-shaped `chip::ChipBus`. The vendor-neutral
//! seam these plug into lives in [`crate::chain`]; the `Bm13xxDriver`
//! adapter presents this family as a [`crate::chain::ChipDriver`].
//!
//! # The family at the seam
//!
//! This module implements `ChipDriver` for the Bitmain family:
//!
//! | | `bm13xx` |
//! |---|---|
//! | Framing | `0x55 0xAA` preamble, CRC5 cmd / CRC16 work |
//! | Work | full header, 88-byte work frame |
//! | Solutions | pushed 11-byte frames |
//! | Freq→PLL | `PllParameterReg` calc |
//! | Fast baud | chip 3.125 M, host 3.0 M (BM1370: 520 k) |
//!
//! A vendor whose framing, work model, or solution delivery differs
//! implements the same `ChipDriver` in its own crate — the seam's
//! `result_mode`, `boot_uart_rate`, and `work_slots` carry the varying
//! facts, and each driver's `configure` applies its own fast-baud switch
//! internally, so the actor drives every family through the one contract.
//!
//! # Per-chip facts
//!
//! | Chip | `chip_id` | cores | max chip mV | frequency range | work-id variants |
//! |------|-----------|-------|-------------|-----------------|------------------|
//! | BM1362 | `0x1362` | 514 | 422 | 50–1000 MHz | 8 |
//! | BM1366 | `0x1366` | 894 | 1382 | 50–1000 MHz | 8 |
//! | BM1370 | `0x1370` | 2040 | 1250 | 250–1000 MHz | 16 |
//!
//! The frequency-range upper bound is a uniform 1000 MHz local
//! tuning-policy envelope for all three chips, not a chip-spec maximum; the
//! chip has no hard limit there. All three share the 6.25 MHz frequency
//! step. The `max chip mV` values are per-chip safety/tuning policy, not
//! chip-spec maxima.
//!
//! The **work-id variant count** is explained under [Work dispatch](#work-dispatch-and-version-rolling).
//!
//! # The register-level seam
//!
//! Inside this module the Bitmain
//! recipe keeps its own register-level internal seam, which the vendor
//! driver bridges onto `Transport`:
//!
//! - **`ChipBus`** (bm13xx-internal) — the register I/O surface the recipe
//!   drives: `write_register_raw` / `read_register` / `send_command` /
//!   `delay_ms`, plus a provided typed `write_register<R>`. Register writes
//!   and commands are fire-and-forget, only reads can fail (returning an
//!   empty responder list).
//! - **`ChipProtocol`** (bm13xx-internal) — the per-chip bring-up recipe as
//!   plain imperative async steps. The steps are **default methods** keyed
//!   on `descriptor()`, because the recipe is identical across chip models
//!   at the level the driver models; a chip overrides only a step where it
//!   genuinely diverges.
//!
//! # Policy stays in the consumer
//!
//! The recipe does no policy.
//! The miner applies PSU voltage, starts work, and executes tuner plans.
//! The tuner calculates the V²·f ramp without hardware access.
//! The host-side UART baud
//! switch lives in the driver: `configure` issues it through `Transport`
//! right after the chip-side `enable_fast_uart`.
//!
//! # Testability
//!
//! Recipes are exercised against a mock `ChipBus` that records every
//! call (`MockBus` in the `ubos-asic` tests). Tests assert the op sequence —
//! version rolling precedes the first read, baud is the last register
//! write, per-domain relay lands on the right chips, the gap count matches
//! the formula — with no hardware.
//!
//! # Bring-up sequence
//!
//! `Bm13xxDriver` runs the `ChipProtocol` steps in order across
//! `reset_and_enumerate` and `configure`. Each step and the registers it
//! writes, with the layouts in [`registers`]:
//!
//! 1. **`reset_chain`** — soft-reset to quiescent
//!    (`SoftResetControlReg`, `0xA8`), misc-control bring-up config
//!    (`MiscCtrlReg`, `0x18`), then enable hardware version rolling
//!    (`MidstateCalReg`, `0xA4`) last; it switches responses to the
//!    11-byte form every later read expects, and is still written before
//!    the first read in `enumerate_chips`. Finally three broadcast
//!    `ChainInactive` commands with settle delays so a single lost frame
//!    is tolerated.
//! 2. **`enumerate_chips`** — assign addresses up the chain (stride 1: a
//!    chip address equals its chain index), then broadcast-read
//!    `ChipIdReg` (`0x00`) and count the responders whose `chip_id` matches
//!    the descriptor.
//! 3. **`initialize_domains`** — broadcast `AnalogMuxControl` disable
//!    (`0x54`) and the default IO drive strengths (`IoDriverStrengthCtrlReg`,
//!    `0x58`). When `chips_per_domain > 1`, additionally program, per
//!    domain, a boosted clock-out drive strength on the domain's last chip
//!    and the UART relay (`UartRelayReg`, `0x2C`) on its first and last
//!    chips. Single-chip-per-domain chains (such as `BMM101_HASHBOARD` or
//!    `BFMX4_HASHBOARD`) need no relay and emit none.
//! 4. **`initialize_cores`** — broadcast core-control configuration
//!    (`CoreControlReg`, `0x3C`) and the clock-delay value, then per chip a
//!    core-domain soft reset, misc-control, and the three core-control
//!    values. Ends by calling `write_misc_settings`.
//! 5. **`write_misc_settings`** — a no-op by default. **BM1370** overrides
//!    it to write the `MiscSettings` register (`0xB9`, value `0x0000_4480`)
//!    twice, so a single lost frame still leaves it programmed.
//! 6. **`split_nonce_space`** — program each chip a disjoint nonce offset
//!    (`ChipNonceOffsetReg`, `0x0C`) by dividing the 16-bit offset space
//!    into `num_chips` equal slices.
//! 7. **`enable_fast_uart`** — program the chip side of the fast-UART switch
//!    (`BaudRateReg`, `0x28`). The fast UART is crystal-clocked, so it needs
//!    no PLL first. `configure` switches the host UART to match immediately
//!    afterwards.
//! 8. **`set_hash_freq`** — program the derived hash-counting number
//!    (`set_hcn`) and the hash-clock PLL (`set_pll`, `PllParameterReg`,
//!    `0x08`) together, as the frequency ramp pairs them on the fast UART.
//!    `set_pll` brackets the PLL write with a divider fence and a duplicate
//!    write to cover a write that arrives garbled because the PLL shifted
//!    mid-reception. Bring-up does not use the combined form: the fast UART
//!    is crystal-clocked, so bring-up programs the PLL alone at the
//!    range-minimum safe-boot baseline before the baud switch and the
//!    counting number after it, then the ramp walks frequency up from there.
//!
//! `configure` runs `initialize_domains`, `initialize_cores`,
//! `split_nonce_space` and `set_pll` in that order, then
//! `post_pll_rearm`, which re-arms the cores of a chip that latches its
//! core clock against the running hash clock, then a broadcast
//! `TicketMaskReg` write at the bring-up difficulty, then
//! `enable_fast_uart`, the baud switch of the host, and `set_hcn`.
//!
//! ## UART relay gap count
//!
//! For multi-chip-per-domain chains, the relay inserts inter-byte spacing
//! that scales with how far a domain sits from the chain head:
//!
//! ```text
//! gap_cnt = chips_per_domain * (num_voltage_domains - domain_index) + 14
//! ```
//!
//! written into `UartRelayReg` with both relay-enable bits set. The `+ 14`
//! is a base addend so the relay always inserts a minimum spacing.
//!
//! # Per-chip differences
//!
//! At the level the driver models, the bring-up recipe is shared. The
//! divergences:
//!
//! - **BM1362** — the baseline. `BMM101_HASHBOARD` is one chip per domain, so
//!   no UART relay is emitted; the bring-up is the plain shared recipe.
//! - **BM1366** — identical recipe; a multi-domain board exercises the
//!   relay / boundary-drive path in `initialize_domains`.
//! - **BM1370** — adds the `0xB9` `MiscSettings` write after core
//!   configuration (via the `write_misc_settings` override) and uses 16
//!   work-id variants instead of 8.
//!
//! `0xB9` is modeled as an opaque register written as a fixed constant; its
//! field semantics are uncharacterized and no field names are invented.
//!
//! # Work dispatch and version rolling
//!
//! Hardware version rolling is always on: `reset_chain` enables the full
//! `0xFFFF` mask, the work frame sends a single header (`multiversion = 1`),
//! and each `HwSolution` carries a `version_idx` that maps to the BIP320
//! version bits (28:13) for the local hash check.
//!
//! Every chip driver honors [`crate::chain::WorkJob::version_mask`]. On a
//! machine with more than one hashboard, the consumer splits the pool's
//! granted mask across chains before it builds a job: [`crate::chain::partition_version_mask`]
//! reserves the top bits of the grant to encode each chain's index as fixed
//! bits and gives every chain the same lower bits to roll, so sibling chains
//! never hash identical headers. The chip's driver reprograms
//! `MidstateCalReg`'s `version_rolled_bitmask` only when a job narrows the
//! mask it already has broadcast, so a machine with one hashboard, which
//! keeps the full grant, causes no extra register traffic. Reconstruction in
//! [`crate::chain::rolled_version`] merges only under the mask the chain actually rolled, so
//! it stays exact under a partial mask whichever way a chip echoes its
//! bits back: a chip of that kind returns only the rolled index, a chip that
//! hashes from version slots returns the whole field including the chain's
//! fixed bits, and both reconstruct the same header version.
//!
//! The chip distributes version-rolling work into a fixed number of
//! streams and tags each returned solution with a variant index in the low
//! bits of the echoed `work_id`. That count — the **work-id variant
//! count** — is 8 for BM1362/BM1366 and 16 for BM1370, carried as
//! `midstate_count` on the `BmDescriptor` statics in the crate-internal
//! `ubos_asic::bm13xx::chip`. The host:
//!
//! - dispatches work-ids in strides of that count, so the chip's variant
//!   tags do not collide with the next job's base, and
//! - recovers the originating job for a returned solution by dividing its
//!   work-id by that count.
//!
//! A wrong count misattributes solutions to the wrong job, so it is read
//! from the descriptor at runtime. The work registry is a fixed array sized
//! for the smallest count (`256 / 8 = 32` slots); a chip with a larger
//! count uses fewer slots.
//!
//! Solutions are verified in place in the actor's `process_solution`:
//! [`crate::chain::solution_hash`] rebuilds the 80-byte header with the rolled
//! version and double-SHA256s it, and the result is checked against the
//! target before submission. Nonce-space division across chips is uniform —
//! the explicit per-chip offset of `split_nonce_space`, the same on all
//! three models.

pub(crate) mod baud;
pub(crate) mod chip;
pub(crate) mod driver;
pub(crate) mod framing;
pub mod registers;

pub use chip::Chip;
pub use driver::Bm13xxDriver;
