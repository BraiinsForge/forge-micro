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

//! BM1362 typed register layouts.
//!
//! Each register implements [`Register`] so the serial actor can drive
//! generic `write_register<R>` / `read_register<R>` paths that pack
//! and unpack the wire payload through the storage `u32`.
//!
//! The doc of each register gives its address and field layout, and the
//! inventory below gives its direction. Field names are kept raw where no
//! richer semantic name is established for the bits.
//!
//! # Register inventory
//!
//! 27 registers are typed today. Nine are reads (chip → host) and the
//! rest are writes (host → chip). Address order:
//!
//! | Addr | Struct | Direction |
//! |------|--------|-----------|
//! | `0x00` | [`ChipIdReg`] | read |
//! | `0x08` | [`PllParameterReg`] | write |
//! | `0x0c` | [`ChipNonceOffsetReg`] | write |
//! | `0x10` | [`HashCountingNumberReg`] | write |
//! | `0x14` | [`TicketMaskReg`] | write |
//! | `0x18` | [`MiscCtrlReg`] | write |
//! | `0x28` | [`BaudRateReg`] | write |
//! | `0x2c` | [`UartRelayReg`] | write |
//! | `0x3c` | [`CoreControlReg`] | write |
//! | `0x40` | [`CoreRegisterValueReg`] | read |
//! | `0x44` | [`ExternalTemperatureSensorReg`] | read |
//! | `0x4c` | [`NonceErrorCounterReg`] | read |
//! | `0x54` | [`AnalogMuxControl`] | write |
//! | `0x58` | [`IoDriverStrengthCtrlReg`] | write |
//! | `0x60` | [`Pll1ParameterReg`] | write |
//! | `0x68` | [`Pll3ParameterReg`] | write |
//! | `0x70` | [`Pll0DividerReg`] | write |
//! | `0x74` | [`Pll1DividerReg`] | write |
//! | `0x7c` | [`Pll3DividerReg`] | write |
//! | `0x88` | [`Domain0NonceCounterReg`] | read |
//! | `0x89` | [`Domain1NonceCounterReg`] | read |
//! | `0x8a` | [`Domain2NonceCounterReg`] | read |
//! | `0x8b` | [`Domain3NonceCounterReg`] | read |
//! | `0x8c` | [`TotalNonceCounterReg`] | read |
//! | `0xa4` | [`MidstateCalReg`] | write |
//! | `0xa8` | [`SoftResetControlReg`] | write |
//! | `0xb9` | [`MiscSettingsReg`] | write |
//!
//! # Shared field structures
//!
//! Several field structures repeat across multiple register addresses on
//! the BM1362.
//!
//! ## PLL parameter — repeats at four addresses
//!
//! The 8-bit `fbdiv`, 3-bit `postdiv1_minus_1`, 3-bit `postdiv2_minus_1`,
//! `refdiv`, and enable/lock bits documented for
//! `PllParameterReg` (`0x08`) repeat verbatim at:
//!
//! - `0x60` PLL1 Parameter (`Pll1ParameterReg`)
//! - `0x64` PLL2 Parameter
//! - `0x68` PLL3 Parameter (`Pll3ParameterReg`)
//!
//! PLL1 drives the UART clock on BM1366 and PLL3 on BM1370; each is a thin
//! newtype wrapping `PllParameterReg` with its own `REG_NUM`, so a bring-up
//! recipe writes them through the typed `write_register` seam.
//!
//! ## PLL divider — repeats at four addresses
//!
//! The 4×4-bit W-divider lane layout documented for `Pll0DividerReg`
//! (`0x70`) repeats at:
//!
//! - `0x74` PLL1 Divider (`Pll1DividerReg`)
//! - `0x78` PLL2 Divider
//! - `0x7c` PLL3 Divider (`Pll3DividerReg`)
//!
//! ## Ticket-mask encoding — repeats at two addresses
//!
//! The `(difficulty - 1).reverse_bits().swap_bytes()` encoding
//! documented for `TicketMaskReg` (`0x14`) repeats at `0x38`
//! (`TicketMask2`, second-stage filter).
//!
//! ## Opaque `u32` counter pattern
//!
//! Seven registers in the typed set are transparent `u32` newtypes (no
//! field decomposition):
//!
//! - `ExternalTemperatureSensorReg` (`0x44`)
//! - `NonceErrorCounterReg` (`0x4c`)
//! - `Domain0NonceCounterReg` / `Domain1NonceCounterReg` / `Domain2NonceCounterReg` / `Domain3NonceCounterReg` (`0x88..=0x8b`)
//! - `TotalNonceCounterReg` (`0x8c`)
//!
//! ## `CoreRegister` enum — single use site
//!
//! The `CoreRegister` enum (`ClockDelayCtrl=0x00`, `CoreReg2=0x02`,
//! `HashClockCtrl=0x05`, `CoreRegB=0x0b`) is a field of
//! `CoreControlReg` (`0x3c`, write). It is not used by
//! `CoreRegisterValueReg` (`0x40`, read response), whose bits 15:8 are
//! the `FOUND` byte.
//!
//! # What is intentionally NOT typed
//!
//! These addresses exist in the BM1362 register map but are not currently
//! exposed in our typed register set. Most are write-only configuration
//! applied once at bring-up, or read-only counters not needed yet:
//!
//! - `0x04` `HashRate` / `Time1sCounter`
//! - `0x1c` `I2CControl` — family docs exist; not used by the current board
//! - `0x20` `OrderedClockEnable` — not written by the BM1366/BM1370 bring-up
//! - `0x38` `TicketMask2` — second-stage share filter; layout shared with
//!   `TicketMaskReg`
//! - `0x48` `ErrorFlag` — opaque error status register
//! - `0x5c` `TimeOut` — chip-internal work-timeout
//! - `0x64` PLL2 Parameter / `0x78` PLL2 Divider — layout shared with
//!   `PllParameterReg` / `Pll0DividerReg`; no instance constant defined
//!   (PLL2 is not used for the hash or UART clock)
//! - `0x80` / `0x84` `ClockOrderControl0` / `ClockOrderControl1`
//!
//! The PLL1 / PLL3 parameter and divider instances (`0x60` / `0x68` /
//! `0x74` / `0x7c`) are typed: `Pll1ParameterReg` / `Pll3ParameterReg` wrap
//! `PllParameterReg` and `Pll1DividerReg` / `Pll3DividerReg` wrap
//! `Pll0DividerReg`, each with its own `REG_NUM`.
//!
//! Adding any of these is a mechanical port of the relevant register
//! layout.
//!
//! # PLL frequency solve
//!
//! [`PllParameterReg::from_freq`] solves the forward divider directly from the
//! target frequency rather than scanning, with the reference divider pinned
//! to 2 and the post-divider pair chosen within range. The hash-counting
//! number is derived from the same target. `frequency_range` bounds the
//! solve per chip; the upper bound is a uniform 1000 MHz local
//! tuning-policy envelope, not a chip limit.

use bitfield_struct::bitfield;
use ubos_core::units::{Frequency, FrequencyRange};

#[cfg(test)]
#[path = "tests/registers.rs"]
mod tests;

/// Identifies a chip register by its protocol-level address and pins
/// its wire payload to a big-endian 4-byte payload.
pub trait Register: Sized {
    /// Register address as the chip sees it on the wire.
    const REG_NUM: u8;
    /// Decode the wire payload (MSB-first on the bus) into the typed
    /// register value.
    fn from_be_bytes(bytes: [u8; 4]) -> Self;
    /// Encode the typed register value into the wire payload (MSB-first
    /// on the bus).
    fn to_be_bytes(&self) -> [u8; 4];
}

/// Chip identity register (`0x00`).
///
/// Read-only; the chip reports its model identifier, hash-core count,
/// and the on-chain address assigned during enumeration.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..8 | `address` | On-chain address assigned during enumeration |
/// | 8..16 | `core_num` | Number of hashing cores reported by the chip |
/// | 16..32 | `chip_id` | Model identifier (`0x1362` for BM1362) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ChipIdReg {
    /// On-chain address assigned by the host during enumeration.
    pub address: u8,
    /// Number of hashing cores reported by the chip.
    pub core_num: u8,
    /// Model identifier. `0x1362` for BM1362.
    pub chip_id: u16,
}

impl Register for ChipIdReg {
    const REG_NUM: u8 = 0x00;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// PLL0 parameter register (`0x08`).
///
/// Programs the integer-N PLL that derives the hash clock from the
/// 25 MHz crystal, with the reference divider pinned to 2:
/// `freq_mhz = 25 * fbdiv / 2 / ((postdiv1_minus_1 + 1) * (postdiv2_minus_1 + 1))`.
///
/// The same layout repeats at addresses `0x60`, `0x64`, `0x68` for
/// PLL1 / PLL2 / PLL3. Bits 15:8 are the reference divider; the BM1362
/// calculator pins that field to [`PLL_REFDIV_VALUE`].
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..3 | `postdiv2_minus_1` | Post-divider 2 stored value (`actual_pd2 - 1`) |
/// | 4..7 | `postdiv1_minus_1` | Post-divider 1 stored value (`actual_pd1 - 1`) |
/// | 8..16 | `refdiv` | Reference divider, pinned to `0x02` (see `PLL_REFDIV_VALUE`) |
/// | 16..24 | `fbdiv` | Forward divider; VCO output is `25 MHz * fbdiv / 2` |
/// | 28 | `vco_high` | VCO high-frequency band select (set at/above `PLL_VCO_HIGH_THRESHOLD_HZ`, 2400 MHz) |
/// | 30 | `pll_en` | PLL enable bit |
/// | 31 | `locked` | PLL lock-detector output, read-only |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PllParameterReg {
    /// Post-divider 2, encoded as `actual_pd2 - 1` in three bits.
    /// Valid stored range `0..=5`; actual divisor is `stored + 1`.
    #[bits(3)]
    pub postdiv2_minus_1: u8,
    #[bits(1)]
    __: u8,
    /// Post-divider 1, encoded as `actual_pd1 - 1` in three bits.
    /// Valid stored range `1..=6`; actual divisor is `stored + 1`.
    #[bits(3)]
    pub postdiv1_minus_1: u8,
    #[bits(1)]
    __: u8,
    /// Reference divider at bits 15:8; the BM1362 frequency calculator
    /// pins this to [`PLL_REFDIV_VALUE`].
    pub refdiv: u8,
    /// Forward divider; the VCO output is `25 MHz * fbdiv / 2`.
    pub fbdiv: u8,
    #[bits(4)]
    __: u8,
    /// VCO high-frequency band select (bit 28). [`Self::from_freq`]
    /// sets it when the VCO runs at or above
    /// [`PLL_VCO_HIGH_THRESHOLD_HZ`], derived from the chosen FBDIV.
    pub vco_high: bool,
    #[bits(1)]
    __: u8,
    /// PLL enable bit. Always `true` for an active hash clock.
    pub pll_en: bool,
    /// PLL lock-detector output. Read-only; host writes ignore this bit.
    pub locked: bool,
}

impl Register for PllParameterReg {
    const REG_NUM: u8 = 0x08;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// PLL reference-divider value written by the BM1362 frequency calculator.
pub const PLL_REFDIV_VALUE: u8 = 0x02;

/// VCO frequency at or above which [`PllParameterReg::vco_high`] is
/// set. This 2400 MHz value is the band-select edge the calculator
/// keys on.
pub const PLL_VCO_HIGH_THRESHOLD_HZ: u64 = 2_400_000_000;

/// PLL1 parameter register (`0x60`). PLL1 drives the UART clock on
/// BM1366; the payload is the [`PllParameterReg`] layout written to
/// this instance address.
pub struct Pll1ParameterReg(pub PllParameterReg);

impl Register for Pll1ParameterReg {
    const REG_NUM: u8 = 0x60;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self(PllParameterReg::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

/// PLL3 parameter register (`0x68`). PLL3 drives the UART clock on
/// BM1370; the payload is the [`PllParameterReg`] layout written to
/// this instance address.
pub struct Pll3ParameterReg(pub PllParameterReg);

impl Register for Pll3ParameterReg {
    const REG_NUM: u8 = 0x68;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self(PllParameterReg::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

/// Per-chip nonce-offset register (`0x0c`).
///
/// Splits the 32-bit nonce space across the chain so each chip
/// searches a disjoint sub-range. With [`Self::cnov`] set, the chip
/// derives its initial nonce from [`Self::offset`]; cleared, it falls
/// back to its on-chain address. The exact offset-to-nonce mapping is
/// chip-internal and not modeled here.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..16 | `offset` | Per-chip nonce offset |
/// | 31 | `cnov` | Chip-nonce-offset valid |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ChipNonceOffsetReg {
    /// Per-chip nonce offset selected as the chip's initial nonce when
    /// [`Self::cnov`] is set.
    pub offset: u16,
    #[bits(15)]
    __: u16,
    /// Chip-nonce-offset valid. `true` selects the offset-derived
    /// initial nonce; `false` reverts to the address-derived default.
    pub cnov: bool,
}

impl ChipNonceOffsetReg {
    /// Builds the register with [`Self::cnov`] set and the given
    /// 16-bit per-chip offset.
    #[must_use]
    pub const fn from_offset(offset: u16) -> Self {
        Self::new().with_cnov(true).with_offset(offset)
    }
}

impl Register for ChipNonceOffsetReg {
    const REG_NUM: u8 = 0x0c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Hash-counting-number register (`0x10`).
///
/// Opaque 32-bit hash-counting-number payload. The local calculator
/// derives the payload inversely from target hash-clock frequency via
/// [`Self::from_freq`].
///
/// The general local form is `hcn ∝ 1 / freq`. The reference corpus in
/// `tests/registers.rs` validates every 25 MHz step in 50..=500 MHz
/// against the formula of [`Self::from_freq`].
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `hcn` | Hash-counting number |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct HashCountingNumberReg {
    /// Hash-counting number; opaque 32-bit value.
    pub hcn: u32,
}

impl HashCountingNumberReg {
    /// Returns the hash-counting-number for `target`, or `None` outside
    /// the passed `range`. The value scales inversely with the
    /// target clock:
    ///
    /// `hcn = HCN_NUMERATOR_KHZ / freq_khz`
    ///
    /// with [`HCN_NUMERATOR_KHZ`] = `5 * 2^24 * 1000` and integer
    /// (floor) division performed in `u64` since the numerator
    /// exceeds `u32::MAX`.
    #[must_use]
    pub const fn from_freq(target: Frequency, range: FrequencyRange) -> Option<Self> {
        let target_khz = target.khz();
        if target_khz < range.min().khz() || target_khz > range.max().khz() {
            return None;
        }
        // The division result is bounded by
        // HCN_NUMERATOR_KHZ / range.min().khz() = 83_886_080_000 / 50_000
        // = 1_677_721, well inside u32. The truncation cannot lose
        // bits within the calculator's safe range.
        #[allow(clippy::cast_possible_truncation)]
        let hcn = (HCN_NUMERATOR_KHZ / target_khz as u64) as u32;
        Some(Self::new().with_hcn(hcn))
    }
}

impl Register for HashCountingNumberReg {
    const REG_NUM: u8 = 0x10;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Numerator of the local hash-counting-number formula in kHz units,
/// equal to `5 * 2^24 * 1000 = 83_886_080_000`. The HCN scales
/// inversely with hash-clock frequency; this exact `5 * 2^24` per-MHz
/// numerator is a local derivation. The factor of 1000 scales the
/// per-MHz form to kHz so the formula preserves precision for 6.25 MHz
/// PLL steps (kHz integer math avoids the truncation a floor-MHz
/// divisor would impose).
pub const HCN_NUMERATOR_KHZ: u64 = (5u64 << 24) * 1000;

/// Ticket-mask register (`0x14`).
///
/// Configures the chip-side share filter: the chip only returns a
/// nonce when its hash matches the mask, cutting the host's response
/// load by the configured factor. The wire encoding is
/// `(difficulty - 1).reverse_bits().swap_bytes()`. Difficulty must
/// be a power of two so the mask is contiguous high bits. The same
/// encoding repeats at address `0x38` for the second-stage filter.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `ticket_mask` | Raw mask payload (opaque) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TicketMaskReg {
    /// Raw mask payload as the chip sees it. Use [`Self::from_difficulty`]
    /// to derive the encoded value from a power-of-two share difficulty.
    pub ticket_mask: u32,
}

impl TicketMaskReg {
    /// Builds the register from a chip-side share difficulty. Returns
    /// `None` for zero or non-power-of-two values; the chip's mask is
    /// a contiguous-high-bits pattern so only powers of two map cleanly.
    #[must_use]
    pub const fn from_difficulty(difficulty: u32) -> Option<Self> {
        if difficulty == 0 || !difficulty.is_power_of_two() {
            return None;
        }
        Some(Self::new().with_ticket_mask((difficulty - 1).reverse_bits().swap_bytes()))
    }
}

impl Register for TicketMaskReg {
    const REG_NUM: u8 = 0x14;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Misc control register (`0x18`).
///
/// Carries baud-rate divisor, pin-function selectors, and other
/// chip-level mode bits. [`MISC_CTRL_DEFAULT_BRINGUP`] captures the
/// bring-up value the chip is programmed with.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..4 | `unknown_bits_3_0` | Opaque |
/// | 4..6 | `tfs` | TFS pin function selector |
/// | 6 | `reserved_bit_6` | Reserved |
/// | 7 | `unknown_bit_7` | Opaque |
/// | 8..13 | `baud_div` | Baud divisor (low-speed UART path) |
/// | 13 | `unknown_bit_13` | Opaque |
/// | 14 | `rfs` | RFS pin function selector |
/// | 15 | `unknown_bit_15` | Opaque |
/// | 16 | `unknown_bit_16` | Opaque (V2 groups bits 19:16 as raw `B19_16`) |
/// | 17..22 | `unknown_bits_21_17` | Opaque |
/// | 22 | `unknown_bit_22` | Opaque |
/// | 23..28 | `unknown_bits_27_23` | Opaque |
/// | 28..32 | `unknown_bits_31_28` | Opaque |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct MiscCtrlReg {
    #[bits(4)]
    pub unknown_bits_3_0: u8,
    /// TFS pin function selector.
    #[bits(2)]
    pub tfs: u8,
    pub reserved_bit_6: bool,
    pub unknown_bit_7: bool,
    /// Baud-rate divisor; max 26, encodes `OSC/8/baud - 1` at 25 MHz
    /// oscillator. Only consulted on the low-speed UART path.
    #[bits(5)]
    pub baud_div: u8,
    pub unknown_bit_13: bool,
    /// RFS pin function selector.
    #[bits(1)]
    pub rfs: u8,
    pub unknown_bit_15: bool,
    /// The V2 register layout groups bits 19:16 as a raw `B19_16` field.
    pub unknown_bit_16: bool,
    #[bits(5)]
    pub unknown_bits_21_17: u8,
    pub unknown_bit_22: bool,
    #[bits(5)]
    pub unknown_bits_27_23: u8,
    #[bits(4)]
    pub unknown_bits_31_28: u8,
}

impl MiscCtrlReg {
    /// Baseline value the chip is programmed with during bring-up,
    /// before the host raises the line rate. Encodes to
    /// [`MISC_CTRL_DEFAULT_BRINGUP`].
    #[must_use]
    pub const fn default_bringup_config() -> Self {
        Self::from_bits(MISC_CTRL_DEFAULT_BRINGUP)
    }
}

impl Register for MiscCtrlReg {
    const REG_NUM: u8 = 0x18;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// `MiscCtrlReg` baseline value written to every chip during bring-up
/// before the line-rate switch.
pub const MISC_CTRL_DEFAULT_BRINGUP: u32 = 0xb000_c100;

/// Fast-UART configuration register (`0x28`).
///
/// Programs the baud-rate divisor (`bt8d`, see [`Self::bt8d`] for the
/// formula) and clock-source selector bits for the high-speed UART
/// path. Bits without a known field name are preserved as raw groups.
/// [`BAUDRATE_FAST_3MBAUD`] captures the current fast-path preset.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..4 | `raw_bits_3_0` | Raw preserved bits |
/// | 4 | `raw_bit_4` | Raw preserved bit |
/// | 5..7 | `raw_bits_6_5` | Raw preserved bits |
/// | 7 | `raw_bit_7` | Raw preserved bit |
/// | 8..16 | `bt8d` | Baud-tick-8 divider |
/// | 16 | `raw_bit_16` | Raw preserved bit |
/// | 17 | `raw_bit_17` | Raw preserved bit |
/// | 18..20 | `raw_bits_19_18` | Raw preserved bits |
/// | 20..24 | `pll1_div4` | PLL1 divider field |
/// | 24..26 | `raw_bits_25_24` | Raw preserved bits |
/// | 26 | `bclk_sel` | Baud clock source (`BCK_SEL`) |
/// | 27 | `raw_bit_27` | Raw preserved bit |
/// | 28 | `b28` | Raw bit B28 |
/// | 29 | `raw_bit_29` | Raw preserved bit |
/// | 30 | `raw_bit_30` | Raw preserved bit |
/// | 31 | `raw_bit_31` | Raw preserved bit |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct BaudRateReg {
    #[bits(4)]
    pub raw_bits_3_0: u8,
    pub raw_bit_4: bool,
    #[bits(2)]
    pub raw_bits_6_5: u8,
    pub raw_bit_7: bool,
    /// Baud-tick-8 divider. Encodes line rate as
    /// `baud = uart_clk / ((bt8d + 1) * 8)`.
    pub bt8d: u8,
    pub raw_bit_16: bool,
    pub raw_bit_17: bool,
    #[bits(2)]
    pub raw_bits_19_18: u8,
    /// PLL1 divider field at bits 23:20.
    #[bits(4)]
    pub pll1_div4: u8,
    #[bits(2)]
    pub raw_bits_25_24: u8,
    /// UART baud clock source (`BCK_SEL`).
    #[bits(1)]
    pub bclk_sel: u8,
    pub raw_bit_27: bool,
    pub b28: bool,
    pub raw_bit_29: bool,
    pub raw_bit_30: bool,
    pub raw_bit_31: bool,
}

impl BaudRateReg {
    /// Fast-UART preset used by the current bring-up path. Encodes
    /// byte-exact to [`BAUDRATE_FAST_3MBAUD`]; load this register and
    /// then switch the host serial controller to match.
    #[must_use]
    pub const fn fast_3mbaud() -> Self {
        Self::from_bits(BAUDRATE_FAST_3MBAUD)
    }
}

impl Register for BaudRateReg {
    const REG_NUM: u8 = 0x28;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// `BaudRateReg` value used when switching to the fast UART. With
/// `bt8d=0` and the crystal clock source (`bclk_sel=0`), the chip's
/// actual line rate is `25 MHz / 8 = 3.125 Mbaud`. The host UART is
/// programmed to a nominal 3 Mbaud, which the chip tolerates.
pub const BAUDRATE_FAST_3MBAUD: u32 = 0x1130_0000;

/// UART relay register (`0x2c`).
///
/// Configures per-domain UART relaying for multi-chip chains. When a
/// chain spans more than one domain boundary, the host programs the
/// first and last chip of each domain: `co_rel_en` enables relaying of
/// the command-out signal and `ro_rel_en` enables relaying of the
/// response-out signal. `gap_cnt` sets the inter-byte gap count the
/// relay inserts when forwarding the UART signal across the domain
/// boundary. Single-chip deployments leave this register unprogrammed.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0 | `co_rel_en` | Command-out relay enable |
/// | 1 | `ro_rel_en` | Response-out relay enable |
/// | 2..16 | `unknown_bits_15_2` | Opaque |
/// | 16..32 | `gap_cnt` | Inter-byte gap count inserted across the boundary |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct UartRelayReg {
    /// Command-out relay enable. Set on the domain boundary chips to
    /// forward the command-out signal across the boundary.
    pub co_rel_en: bool,
    /// Response-out relay enable. Set on the domain boundary chips to
    /// forward the response-out signal across the boundary.
    pub ro_rel_en: bool,
    #[bits(14)]
    pub unknown_bits_15_2: u16,
    /// Inter-byte gap count inserted by the relay when forwarding the
    /// UART signal across a chain domain boundary.
    pub gap_cnt: u16,
}

impl UartRelayReg {
    /// Builds a relay configuration with both command-out and
    /// response-out relay enabled and the given inter-byte gap count.
    /// Use this to program the boundary chips of each chain domain.
    #[must_use]
    pub const fn relays_enabled(gap_cnt: u16) -> Self {
        Self::new()
            .with_co_rel_en(true)
            .with_ro_rel_en(true)
            .with_gap_cnt(gap_cnt)
    }
}

impl Register for UartRelayReg {
    const REG_NUM: u8 = 0x2c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Per-core register addresses used by `CoreControlReg::reg_addr`.
/// Only the IDs the firmware programs are typed; values the chip
/// reports back outside that set decode as `Unknown(value)` so the
/// 5-bit payload survives a read-response round trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CoreRegister {
    /// Core register `0x00`, the clock delay of each core.
    ClockDelayCtrl,
    /// Core register `0x02`, which bring-up writes with a fixed value.
    CoreReg2,
    /// Core register `0x05`, the hash clock of each core.
    HashClockCtrl,
    /// Core register `0x0b`, which the BM1370 bring-up clears to zero.
    CoreRegB,
    /// An address with no name here, kept in the low 5 bits.
    Unknown(u8),
}

impl CoreRegister {
    const fn into_bits(self) -> u8 {
        match self {
            Self::ClockDelayCtrl => 0x00,
            Self::CoreReg2 => 0x02,
            Self::HashClockCtrl => 0x05,
            Self::CoreRegB => 0x0b,
            Self::Unknown(v) => v & 0x1f,
        }
    }
    const fn from_bits(value: u8) -> Self {
        match value {
            0x00 => Self::ClockDelayCtrl,
            0x02 => Self::CoreReg2,
            0x05 => Self::HashClockCtrl,
            0x0b => Self::CoreRegB,
            v => Self::Unknown(v),
        }
    }
}

/// Per-core register access (`0x3c`).
///
/// Drives the chip's per-core register file: each write enqueues a
/// read or write of a [`CoreRegister`] inside one or more cores.
/// Read responses are returned on the next chip-to-host frame via
/// [`CoreRegisterValueReg`] at address `0x40`.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..8 | `reg_wdata` | Data byte (writes) / ignored (reads) |
/// | 8..13 | `reg_addr` | Target per-core register (`CoreRegister` enum) |
/// | 13 | `reserved_bit_13` | Reserved |
/// | 14 | `unknown_bit_14` | Opaque |
/// | 15 | `reg_wr` | Direction: `true` writes, `false` reads |
/// | 16..24 | `core_id` | Origin core ID |
/// | 24..31 | `unknown_bits_30_24` | Opaque |
/// | 31 | `do_cmd` | High command bit (`DO_CMD`) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoreControlReg {
    /// Data byte. For writes, this lands in the selected core
    /// register; for reads, ignored.
    pub reg_wdata: u8,
    /// Target per-core register.
    #[bits(5)]
    pub reg_addr: CoreRegister,
    pub reserved_bit_13: bool,
    pub unknown_bit_14: bool,
    /// Direction. `true` writes [`Self::reg_wdata`] into the selected
    /// register; `false` triggers a read.
    pub reg_wr: bool,
    /// Origin core ID for ranged or single-core operations.
    pub core_id: u8,
    #[bits(7)]
    pub unknown_bits_30_24: u8,
    /// High command bit (`DO_CMD`).
    pub do_cmd: bool,
}

impl CoreControlReg {
    /// Builds a broadcast write of `data` into the named per-core
    /// register across every core.
    #[must_use]
    pub const fn for_core_write(reg_addr: CoreRegister, data: u8) -> Self {
        Self::new()
            .with_do_cmd(true)
            .with_reg_wr(true)
            .with_reg_addr(reg_addr)
            .with_reg_wdata(data)
    }

    /// Default `HashClockCtrl` (0x05) write issued during post-PLL
    /// bring-up. Encodes byte-exact to
    /// [`CORE_CONTROL_DEFAULT_HASH_CLOCK`].
    #[must_use]
    pub const fn default_hash_clock_config() -> Self {
        Self::for_core_write(CoreRegister::HashClockCtrl, 0x40)
    }

    /// Default `ClockDelayCtrl` (0x00) write issued during post-PLL
    /// bring-up. Encodes byte-exact to
    /// [`CORE_CONTROL_DEFAULT_CLOCK_DELAY`].
    #[must_use]
    pub const fn default_clock_delay_config() -> Self {
        Self::for_core_write(CoreRegister::ClockDelayCtrl, 0x08)
    }

    /// Default `CoreReg2` (0x02) write issued during post-PLL
    /// bring-up. Encodes byte-exact to
    /// [`CORE_CONTROL_DEFAULT_CORE_REG2`].
    #[must_use]
    pub const fn default_core_reg2_config() -> Self {
        Self::for_core_write(CoreRegister::CoreReg2, 0xAA)
    }
}

/// `CoreControlReg` wire payload for the default `HashClockCtrl`
/// write — broadcast, write, value 0x40.
pub const CORE_CONTROL_DEFAULT_HASH_CLOCK: u32 = 0x8000_8540;

/// `CoreControlReg` wire payload for the default `ClockDelayCtrl`
/// write — broadcast, write, value 0x08.
pub const CORE_CONTROL_DEFAULT_CLOCK_DELAY: u32 = 0x8000_8008;

/// `CoreControlReg` wire payload for the default `CoreReg2`
/// write — broadcast, write, value 0xAA.
pub const CORE_CONTROL_DEFAULT_CORE_REG2: u32 = 0x8000_82AA;

impl Register for CoreControlReg {
    const REG_NUM: u8 = 0x3c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Per-core register response (`0x40`).
///
/// Read-back path for [`CoreControlReg`] read operations. Bits 15:8
/// are the `FOUND` byte; keep that byte raw rather than inferring a
/// returned core-register ID.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..8 | `core_reg_value` | Per-core register value |
/// | 8..16 | `found` | `FOUND` byte |
/// | 16..24 | `core_id` | Originating core ID |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoreRegisterValueReg {
    /// Per-core register value reported by the chip.
    pub core_reg_value: u8,
    /// `FOUND` byte at bits 15:8.
    pub found: u8,
    /// Originating core ID.
    pub core_id: u8,
    #[bits(8)]
    __: u8,
}

impl Register for CoreRegisterValueReg {
    const REG_NUM: u8 = 0x40;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// External temperature-sensor read register (`0x44`).
///
/// Reports on-die and external temperature-diode ADC results. The
/// register is exposed as an opaque 32-bit value.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `value` | Opaque ADC payload |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ExternalTemperatureSensorReg {
    /// Opaque ADC payload.
    pub value: u32,
}

impl Register for ExternalTemperatureSensorReg {
    const REG_NUM: u8 = 0x44;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Nonce-error counter register (`0x4c`).
///
/// Cumulative count of nonce errors detected by the chip. Read by
/// the host to monitor chip error rate.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `count` | Cumulative nonce-error count |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NonceErrorCounterReg {
    /// Cumulative nonce-error count.
    pub count: u32,
}

impl Register for NonceErrorCounterReg {
    const REG_NUM: u8 = 0x4c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Analog mux control (`0x54`).
///
/// Selects which on-die diode or supply rail the analog mux exposes
/// for temperature / voltage measurement. The corresponding ADC
/// result is read from [`ExternalTemperatureSensorReg`] at address
/// `0x44`.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `ana_mux_sel` | Mux selector code |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct AnalogMuxControl {
    /// Mux selector code; `0x03` shuts the mux off.
    pub ana_mux_sel: u32,
}

impl AnalogMuxControl {
    /// Mux-disabled setting written during pre-PLL bring-up. Shuts
    /// off the on-die temperature / voltage mux; encodes byte-exact
    /// to [`ANALOG_MUX_DISABLED`].
    #[must_use]
    pub const fn disabled() -> Self {
        Self::from_bits(ANALOG_MUX_DISABLED)
    }
}

impl Register for AnalogMuxControl {
    const REG_NUM: u8 = 0x54;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Mux-selector value that shuts off the on-die temperature /
/// voltage mux.
pub const ANALOG_MUX_DISABLED: u32 = 0x0000_0003;

/// I/O driver-strength control (`0x58`).
///
/// 4-bit drive-strength field per output pin (response, clock, reset,
/// busy, command), plus return-driver enables and RF drive strength.
/// [`IO_DRIVER_STRENGTH_DEFAULT`] captures the BM1362 default: every
/// low drive strength `0x1`, high fields zero.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..4 | `co_ds` | Command / TX output drive strength |
/// | 4..8 | `bo_ds` | Busy output drive strength |
/// | 8..12 | `nrsto_ds` | Reset output drive strength |
/// | 12..16 | `clko_ds` | Clock output drive strength |
/// | 16..20 | `ro_ds` | Response / RX output drive strength |
/// | 20 | `d0rs_en` | Domain-0 return-driver enable |
/// | 21 | `d1rs_en` | Domain-1 return-driver enable |
/// | 22 | `d2rs_en` | Domain-2 return-driver enable |
/// | 23 | `d3rs_en` | Domain-3 return-driver enable |
/// | 24..28 | `rf_ds` | RF output drive strength |
/// | 28..32 | `reserved_high` | Reserved |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct IoDriverStrengthCtrlReg {
    /// Command / TX output pin drive strength.
    #[bits(4)]
    pub co_ds: u8,
    /// Busy output pin drive strength.
    #[bits(4)]
    pub bo_ds: u8,
    /// Reset output pin drive strength.
    #[bits(4)]
    pub nrsto_ds: u8,
    /// Clock output (`RX_OUT`) pin drive strength.
    #[bits(4)]
    pub clko_ds: u8,
    /// Response / RX output pin drive strength.
    #[bits(4)]
    pub ro_ds: u8,
    /// Domain-0 return-driver enable.
    pub d0rs_en: bool,
    /// Domain-1 return-driver enable.
    pub d1rs_en: bool,
    /// Domain-2 return-driver enable.
    pub d2rs_en: bool,
    /// Domain-3 return-driver enable.
    pub d3rs_en: bool,
    /// RF output drive strength.
    #[bits(4)]
    pub rf_ds: u8,
    /// Reserved bits 31:28; BM1362 preset leaves zero.
    #[bits(4)]
    pub reserved_high: u8,
}

impl IoDriverStrengthCtrlReg {
    /// Default pre-PLL drive-strength preset: every drive strength
    /// set to `0x1`, reserved bits zero. Encodes byte-exact to
    /// [`IO_DRIVER_STRENGTH_DEFAULT`].
    #[must_use]
    pub const fn default_drive_strengths() -> Self {
        Self::new()
            .with_co_ds(1)
            .with_bo_ds(1)
            .with_nrsto_ds(1)
            .with_clko_ds(1)
            .with_ro_ds(1)
    }

    /// Drive-strength preset for a chain domain-boundary chip: identical
    /// to [`Self::default_drive_strengths`] except `clko_ds` is raised to
    /// `0xF` to boost the clock-out driver across the domain gap. Encodes
    /// byte-exact to [`IO_DRIVER_STRENGTH_DOMAIN_BOUNDARY`].
    #[must_use]
    pub const fn domain_boundary() -> Self {
        Self::new()
            .with_co_ds(1)
            .with_bo_ds(1)
            .with_nrsto_ds(1)
            .with_clko_ds(0xF)
            .with_ro_ds(1)
    }
}

impl Register for IoDriverStrengthCtrlReg {
    const REG_NUM: u8 = 0x58;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Default I/O driver-strength preset for the BM1362. Encodes
/// [`IoDriverStrengthCtrlReg::default_drive_strengths`].
pub const IO_DRIVER_STRENGTH_DEFAULT: u32 = 0x0001_1111;

/// Domain-boundary I/O driver-strength preset. Identical to
/// [`IO_DRIVER_STRENGTH_DEFAULT`] except `clko_ds` is `0xF` (clock-out
/// drive boost for chips that sit on a chain domain boundary). Encodes
/// [`IoDriverStrengthCtrlReg::domain_boundary`].
pub const IO_DRIVER_STRENGTH_DOMAIN_BOUNDARY: u32 = 0x0001_F111;

/// PLL0 divider register (`0x70`).
///
/// Programs the four 4-bit `W` divider bytes that feed PLL0. The
/// same layout repeats at addresses `0x74`, `0x78`, `0x7c` for
/// PLL1 / PLL2 / PLL3 dividers. The chip's effective divisor for
/// each lane is `byte + 1`; on BM1362 only the low byte is
/// programmed and the upper three bytes are written zero.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..8 | `wdiv` | PLL0 lane-0 W divider (applied as `wdiv + 1`) |
/// | 8..16 | `unknown_bits_15_8` | Lane-1 divider (not used by BM1362) |
/// | 16..24 | `unknown_bits_23_16` | Lane-2 divider (not used by BM1362) |
/// | 24..32 | `unknown_bits_31_24` | Lane-3 divider (not used by BM1362) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Pll0DividerReg {
    /// PLL0 lane-0 W divider, applied as `wdiv + 1`.
    pub wdiv: u8,
    /// Lane-1 W divider; BM1362 preset leaves zero.
    pub unknown_bits_15_8: u8,
    /// Lane-2 W divider; BM1362 preset leaves zero.
    pub unknown_bits_23_16: u8,
    /// Lane-3 W divider; BM1362 preset leaves zero.
    pub unknown_bits_31_24: u8,
}

impl Pll0DividerReg {
    /// All-zero payload: lane-0 divisor of 1, every other lane idle.
    /// The bring-up path pairs this with each PLL parameter write to
    /// fence the divider before and after the PLL update.
    #[must_use]
    pub const fn zeroed() -> Self {
        Self::from_bits(PLL0_DIVIDER_RESET)
    }
}

impl Register for Pll0DividerReg {
    const REG_NUM: u8 = 0x70;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// PLL0 divider value written before each PLL parameter update; all
/// bits zero (lane-0 divisor of 1, no extra divide).
pub const PLL0_DIVIDER_RESET: u32 = 0x0000_0000;

/// PLL1 divider register (`0x74`). Pairs with [`Pll1ParameterReg`] for
/// the BM1366 UART clock; the payload is the [`Pll0DividerReg`] layout
/// written to this instance address.
pub struct Pll1DividerReg(pub Pll0DividerReg);

impl Register for Pll1DividerReg {
    const REG_NUM: u8 = 0x74;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self(Pll0DividerReg::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

/// PLL3 divider register (`0x7c`). Pairs with [`Pll3ParameterReg`] for
/// the BM1370 UART clock; the payload is the [`Pll0DividerReg`] layout
/// written to this instance address.
pub struct Pll3DividerReg(pub Pll0DividerReg);

impl Register for Pll3DividerReg {
    const REG_NUM: u8 = 0x7c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self(Pll0DividerReg::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

/// Per-domain nonce / share counter for power domain 0 (`0x88`).
///
/// Cumulative count of returned nonces from cores in domain 0. Read
/// by the host to monitor per-domain throughput. The same layout
/// repeats at addresses `0x89`, `0x8a`, `0x8b` for domains 1, 2, 3.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `count` | Cumulative nonce count for the domain |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Domain0NonceCounterReg {
    /// Cumulative nonce count for domain 0.
    pub count: u32,
}

impl Register for Domain0NonceCounterReg {
    const REG_NUM: u8 = 0x88;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Per-domain nonce / share counter for power domain 1 (`0x89`).
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Domain1NonceCounterReg {
    /// Cumulative nonce count for domain 1.
    pub count: u32,
}

impl Register for Domain1NonceCounterReg {
    const REG_NUM: u8 = 0x89;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Per-domain nonce / share counter for power domain 2 (`0x8a`).
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Domain2NonceCounterReg {
    /// Cumulative nonce count for domain 2.
    pub count: u32,
}

impl Register for Domain2NonceCounterReg {
    const REG_NUM: u8 = 0x8a;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Per-domain nonce / share counter for power domain 3 (`0x8b`).
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Domain3NonceCounterReg {
    /// Cumulative nonce count for domain 3.
    pub count: u32,
}

impl Register for Domain3NonceCounterReg {
    const REG_NUM: u8 = 0x8b;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// BM1366-family total nonce / share counter (`0x8c`).
///
/// Cumulative count of returned nonces across all four power domains.
/// This address carries a different meaning in other `BM13xx` family
/// layouts, so keep the semantics tied to the BM1366/BM1362 path.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `count` | Cumulative aggregate nonce count |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TotalNonceCounterReg {
    /// Cumulative aggregate nonce count.
    pub count: u32,
}

impl Register for TotalNonceCounterReg {
    const REG_NUM: u8 = 0x8c;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Midstate calibration register (`0xa4`).
///
/// Configures version rolling: which version-field bits the chip may
/// toggle, plus the `EN` and `EN2` enable bits.
/// [`MIDSTATE_CAL_BRINGUP_BASELINE`] captures the production preset.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..16 | `version_rolled_bitmask` | Per-bit version-rolling mask |
/// | 16..28 | `reserved_mid` | Reserved (BM1362 preset leaves zero) |
/// | 28 | `en2` | Second enable bit (`EN2`) |
/// | 29 | `unknown_bit_29` | Opaque |
/// | 30 | `unknown_bit_30` | Opaque |
/// | 31 | `en` | Primary enable bit (`EN`) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct MidstateCalReg {
    /// Rolled version-field bitmask. Each set bit names a version-bit
    /// the chip may toggle while generating midstates.
    pub version_rolled_bitmask: u16,
    /// Reserved bits 27:16; BM1362 preset leaves zero.
    #[bits(12)]
    pub reserved_mid: u16,
    /// Second enable bit (`EN2`) at position 28.
    pub en2: bool,
    pub unknown_bit_29: bool,
    pub unknown_bit_30: bool,
    /// Primary enable bit (`EN`) at position 31.
    pub en: bool,
}

impl MidstateCalReg {
    /// Production midstate configuration: `EN` and `EN2` set, full
    /// 16-bit version-rolled bitmask.
    /// Encodes to [`MIDSTATE_CAL_BRINGUP_BASELINE`].
    #[must_use]
    pub const fn factory_default() -> Self {
        Self::new()
            .with_en(true)
            .with_en2(true)
            .with_version_rolled_bitmask(0xFFFF)
    }
}

impl Register for MidstateCalReg {
    const REG_NUM: u8 = 0xa4;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// `MidstateCalReg` production value. Encodes
/// [`MidstateCalReg::factory_default`] byte-exact.
pub const MIDSTATE_CAL_BRINGUP_BASELINE: u32 = 0x9000_FFFF;

/// Soft-reset selector nibble (low 4 bits of
/// [`SoftResetControlReg`]). Each bit nominally selects one of the
/// four reset domains, plus the all / none combinations; the chip's
/// exact per-domain semantics are not verified here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DomainSelect {
    /// No selector bit is set, the idle state of the register.
    None = 0x0,
    /// Selector bit 0.
    Domain0 = 0x1,
    /// Selector bit 1, the one that bring-up pulses on each chip.
    Domain1 = 0x2,
    /// Selector bit 2.
    Domain2 = 0x4,
    /// Selector bit 3.
    Domain3 = 0x8,
    /// All four selector bits.
    All = 0xF,
}

impl DomainSelect {
    const fn into_bits(self) -> u8 {
        self as u8
    }
}

/// Soft-reset control (`0xa8`).
///
/// Carries the raw reset selector fields. The register is treated as
/// opaque raw nibbles plus raw bits `B8` and `B10`; no per-core or
/// per-domain reset semantics are asserted here.
/// [`SOFT_RESET_QUIESCENT`] is the idle value; [`SOFT_RESET_SRST_B1`]
/// sets bit 1 of the low selector nibble.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..4 | `b3_0` | Raw low selector nibble |
/// | 4..8 | `b7_4` | Raw selector nibble (bits 7:4) |
/// | 8 | `b8` | Raw bit B8 |
/// | 9 | `b9` | Raw preserved bit |
/// | 10 | `b10` | Raw bit B10 |
/// | 11..16 | `reserved_mid` | Reserved |
/// | 16..24 | `b23_16` | Raw initialization byte |
/// | 24..32 | `reserved_high` | Reserved (preset leaves zero) |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SoftResetControlReg {
    /// Raw low selector nibble `B3_0`. The chip does *not* clear this
    /// automatically.
    #[bits(4)]
    pub b3_0: u8,
    /// Raw selector nibble `B7_4` at bits 7:4.
    #[bits(4)]
    pub b7_4: u8,
    /// Semantics are family-specific.
    pub b8: bool,
    pub b9: bool,
    pub b10: bool,
    /// Reserved bits 15:11.
    #[bits(5)]
    pub reserved_mid: u8,
    /// Raw initialization byte at bits 23:16.
    pub b23_16: u8,
    /// Reserved byte 31:24; BM1362 preset leaves zero.
    pub reserved_high: u8,
}

impl SoftResetControlReg {
    /// Quiescent setting: every reset bit clear, raw byte 23:16 zero.
    /// Written during pre-enumeration so the chip is in a known
    /// state before address assignment. Encodes byte-exact to
    /// [`SOFT_RESET_QUIESCENT`].
    #[must_use]
    pub const fn quiescent() -> Self {
        Self::from_bits(SOFT_RESET_QUIESCENT)
    }

    /// Pulse the slow soft-reset on the requested domain; every other
    /// field zero. Per-chip post-PLL bring-up writes this to each
    /// chip in turn to clear residual core state before work dispatch
    /// begins. Encodes byte-exact to [`SOFT_RESET_SRST_B1`] when
    /// called with [`DomainSelect::Domain1`].
    #[must_use]
    pub const fn reset_core_domain(domain: DomainSelect) -> Self {
        Self::new().with_b3_0(domain.into_bits())
    }
}

impl Register for SoftResetControlReg {
    const REG_NUM: u8 = 0xa8;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// `SoftResetControlReg` quiescent value: every reset bit clear,
/// raw byte 23:16 zero.
pub const SOFT_RESET_QUIESCENT: u32 = 0x0000_0000;

/// `SoftResetControlReg` value with bit 1 of the low selector nibble
/// set (`b3_0 = 0x2`), every other field zero. Equivalent to
/// `SoftResetControlReg::new().with_b3_0(0x2)`.
pub const SOFT_RESET_SRST_B1: u32 = 0x0000_0002;

/// Misc settings register (`0xb9`).
///
/// Opaque 32-bit register whose field semantics are not characterized.
/// The BM1370 bring-up writes a fixed constant to it; the BM1362 does
/// not require it. Exposed as a raw value so a bring-up recipe can
/// write the known constant without claiming a field layout it cannot
/// verify.
///
/// | Bits | Field | Purpose |
/// |------|-------|---------|
/// | 0..32 | `value` | Opaque misc-settings payload |
#[bitfield(u32)]
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct MiscSettingsReg {
    /// Opaque misc-settings payload.
    pub value: u32,
}

impl MiscSettingsReg {
    /// Value the BM1370 bring-up writes to this register. Encodes
    /// byte-exact to [`MISC_SETTINGS_BM1370_BRINGUP`].
    #[must_use]
    pub const fn bm1370_bringup() -> Self {
        Self::from_bits(MISC_SETTINGS_BM1370_BRINGUP)
    }
}

impl Register for MiscSettingsReg {
    const REG_NUM: u8 = 0xb9;
    fn from_be_bytes(bytes: [u8; 4]) -> Self {
        Self::from_bits(u32::from_be_bytes(bytes))
    }
    fn to_be_bytes(&self) -> [u8; 4] {
        self.into_bits().to_be_bytes()
    }
}

/// Value the BM1370 bring-up writes to [`MiscSettingsReg`].
pub const MISC_SETTINGS_BM1370_BRINGUP: u32 = 0x0000_4480;

/// Crystal frequency driving the BM1362 PLL reference input. All
/// hash-clock targets derive from this constant via the PLL divider
/// chain.
pub const BASE_CLOCK: u64 = 25_000_000;

impl PllParameterReg {
    /// REFDIV value the BM1362 PLL is programmed with; the PLL search
    /// collapses to a constant REFDIV.
    const PLL_REFDIV: u64 = 2;

    /// FBDIV register-value range for the BM1362 PLL. These bounds are
    /// local policy chosen to keep the divider chain in a usable
    /// window, not chip-recovered hard limits.
    const FBDIV_MIN: u8 = 160;
    const FBDIV_MAX: u8 = 237;

    /// POSTDIV1 stored-value range. The actual divisor applied by the
    /// chip is `stored + 1`.
    const POSTDIV1_STORED_MIN: u8 = 1;
    const POSTDIV1_STORED_MAX: u8 = 6;

    /// POSTDIV2 stored-value range. The actual divisor is `stored + 1`.
    /// The PLL search additionally constrains `POSTDIV2_stored <=
    /// POSTDIV1_stored`, enforced by the search loop bound rather than
    /// the constant itself.
    const POSTDIV2_STORED_MIN: u8 = 0;
    const POSTDIV2_STORED_MAX: u8 = 5;

    /// Hash clock in Hz produced by the divider tuple with WDIV pinned
    /// to 0:
    ///
    /// ```text
    /// freq_hz = BASE_CLOCK * FBDIV / REFDIV / (POSTDIV1+1) / (POSTDIV2+1)
    /// ```
    fn pll_freq_hz(fbdiv: u8, postdiv1_stored: u8, postdiv2_stored: u8) -> u64 {
        BASE_CLOCK * u64::from(fbdiv)
            / Self::PLL_REFDIV
            / (u64::from(postdiv1_stored) + 1)
            / (u64::from(postdiv2_stored) + 1)
    }

    /// Returns the PLL parameter register value that drives the chip
    /// closest to `target`, or `None` if `target` is outside the passed
    /// `range`.
    ///
    /// Iterates the `(POSTDIV2_stored, POSTDIV1_stored)` divider pairs
    /// and solves FBDIV directly from the PLL formula for each rather
    /// than scanning the FBDIV range: with REFDIV and both post-dividers
    /// fixed, `freq` is linear in FBDIV, so the nearest reachable clock
    /// for the pair is one of the two integer FBDIVs bracketing the
    /// ideal value. The best pair wins by sort key
    /// `(distance_to_target, POSTDIV2, FBDIV, POSTDIV1)`, so targets
    /// between grid points resolve to the nearest reachable hash clock.
    /// REFDIV is pinned to 2 and WDIV to 0. The divider bounds, the WDIV
    /// pin, and the tie-break key are local policy, not chip-recovered
    /// requirements. The chosen FBDIV also sets [`Self::vco_high`] via
    /// [`PLL_VCO_HIGH_THRESHOLD_HZ`].
    #[must_use]
    pub fn from_freq(target: Frequency, range: FrequencyRange) -> Option<Self> {
        let target_khz = target.khz();
        if !(range.min().khz()..=range.max().khz()).contains(&target_khz) {
            return None;
        }
        let goal_hz = u64::from(target_khz) * 1_000;
        let fbdiv_min = u64::from(Self::FBDIV_MIN);
        let fbdiv_max = u64::from(Self::FBDIV_MAX);

        let mut best: Option<(u64, u8, u8, u8)> = None;
        for postdiv2_stored in Self::POSTDIV2_STORED_MIN..=Self::POSTDIV2_STORED_MAX {
            let pd1_min = postdiv2_stored.max(Self::POSTDIV1_STORED_MIN);
            for postdiv1_stored in pd1_min..=Self::POSTDIV1_STORED_MAX {
                // freq = BASE * FBDIV / REFDIV / (pd1+1) / (pd2+1)
                // rearranges to FBDIV = freq * REFDIV * (pd1+1) * (pd2+1)
                // / BASE. Integer division floors the ideal value; the
                // floor and its successor bracket the nearest reachable
                // clock for this divider pair.
                let divisor_product =
                    (u64::from(postdiv1_stored) + 1) * (u64::from(postdiv2_stored) + 1);
                let ideal_fbdiv = goal_hz * Self::PLL_REFDIV * divisor_product / BASE_CLOCK;
                for bracket in [ideal_fbdiv, ideal_fbdiv + 1] {
                    // The clamp pins the candidate to the FBDIV range, so
                    // the cast to u8 cannot truncate.
                    #[allow(clippy::cast_possible_truncation)]
                    let fbdiv = bracket.clamp(fbdiv_min, fbdiv_max) as u8;
                    let freq = Self::pll_freq_hz(fbdiv, postdiv1_stored, postdiv2_stored);
                    let distance = freq.abs_diff(goal_hz);
                    let key = (distance, postdiv2_stored, fbdiv, postdiv1_stored);
                    if best.is_none_or(|current| key < current) {
                        best = Some(key);
                    }
                }
            }
        }

        best.map(|(_, postdiv2_stored, fbdiv, postdiv1_stored)| {
            let vco_hz = BASE_CLOCK * u64::from(fbdiv) / Self::PLL_REFDIV;
            Self::new()
                .with_pll_en(true)
                .with_vco_high(vco_hz >= PLL_VCO_HIGH_THRESHOLD_HZ)
                .with_fbdiv(fbdiv)
                .with_refdiv(PLL_REFDIV_VALUE)
                .with_postdiv1_minus_1(postdiv1_stored)
                .with_postdiv2_minus_1(postdiv2_stored)
        })
    }
}
