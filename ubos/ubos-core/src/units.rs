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

//! Typed units for the quantities that cross module boundaries in the
//! miner: frequency, voltage, power, current, efficiency, temperature,
//! fan PWM, fan RPM, shares, hashes, difficulty, and hashrate. Each
//! newtype wraps the canonical scalar already used in the codebase (kHz,
//! mV, mW, mA, mJ/TH, millicelsius, percent, RPM, difficulty-1 shares,
//! hashes, difficulty, H/s) so the refactor is mechanical: bare integers
//! at signatures become typed values, conversions stay inside the driver
//! that owns the wire encoding. The newtypes are `#[repr(transparent)]`
//! over their inner scalar, so atomic storage and FFI layouts are
//! unaffected.

use core::fmt;
use core::num::NonZeroU32;

#[cfg(test)]
#[path = "tests/units.rs"]
mod tests;

/// Clock frequency in kilohertz. The internal scalar is kHz so a
/// 6.25 MHz PLL step survives the type without truncation; consumers
/// that operate at MHz granularity use [`Self::mhz`], and the
/// chip-programming path uses [`Self::khz`] to keep the PLL
/// calculator exact.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "A frequency in kHz.")
)]
pub struct Frequency(u32);

/// The schema of the integer a [`Frequency`] serializes as, so a record that
/// holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Frequency {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u32 as postcard_schema::Schema>::SCHEMA;
}

/// The clock in kHz at which one core, one hash per cycle, hashes 1 TH/s.
const CORE_KHZ_PER_TERAHASH: u64 = 1_000_000_000;

/// Hertz in one kilohertz.
const HZ_PER_KHZ: u64 = 1000;

impl Frequency {
    /// Construct from whole megahertz. A value past the range gives the largest
    /// frequency.
    #[must_use]
    pub const fn from_mhz(mhz: u32) -> Self {
        Self(mhz.saturating_mul(1000))
    }

    /// Construct from kilohertz, the unit of the stored value.
    #[must_use]
    pub const fn from_khz(khz: u32) -> Self {
        Self(khz)
    }

    /// The clock at which `cores` cores, one hash per core per cycle, draw
    /// `power` at `efficiency`. `None` when `cores` is zero, or when the
    /// clock does not fit a `u32` in kHz.
    #[must_use]
    pub fn try_from_power_and_efficiency(
        power: Power,
        efficiency: Efficiency,
        cores: u64,
    ) -> Option<Self> {
        // `mW / (mJ/TH)` is the hashrate in TH/s, shared by every core.
        let khz = (u64::from(power.mw()) * CORE_KHZ_PER_TERAHASH)
            .checked_div(u64::from(efficiency.mj_per_th()).saturating_mul(cores))?;
        u32::try_from(khz).ok().map(Self::from_khz)
    }

    /// The clock at which `cores` cores, one hash per core per cycle,
    /// give `hashrate`, truncated. `None` when `cores` is zero, or when
    /// the clock does not fit a `u32` in kHz.
    #[must_use]
    pub fn try_from_hashrate(hashrate: Hashrate, cores: u64) -> Option<Self> {
        // The hashes per second of one core are its clock in hertz.
        let khz = hashrate
            .hps()
            .checked_div(cores.saturating_mul(HZ_PER_KHZ))?;
        u32::try_from(khz).ok().map(Self::from_khz)
    }

    /// Whole megahertz, truncated.
    #[must_use]
    pub const fn mhz(self) -> u32 {
        self.0 / 1000
    }

    /// Kilohertz, with no loss.
    #[must_use]
    pub const fn khz(self) -> u32 {
        self.0
    }

    /// Hertz. A value past `u32::MAX` gives `u32::MAX`.
    #[must_use]
    pub const fn hz(self) -> u32 {
        self.0.saturating_mul(1000)
    }

    /// The sum, or the largest frequency when it does not fit.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    /// `self` less `other`, or zero when `other` is larger: a frequency is
    /// never negative.
    #[must_use]
    pub const fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }

    /// Round down to a multiple of `step` so the frequency fits a discrete clock grid.
    ///
    /// # Panics
    ///
    /// Panics when `step` is zero.
    #[must_use]
    pub fn snap_down(self, step: Self) -> Self {
        assert!(step.0 != 0, "BUG: frequency step must be nonzero");
        Self(self.0 / step.0 * step.0)
    }

    /// Move toward `target` by at most `step`, without crossing the target.
    ///
    /// The comparison runs in integer kHz, so the walk converges even
    /// when `target` came from float rounding inside the V^2 * f math.
    /// A float comparison would tail-loop on the last fraction of a step.
    ///
    /// # Panics
    ///
    /// Panics when `step` is zero.
    #[must_use]
    pub fn step_toward(self, target: Self, step: Self) -> Self {
        use core::cmp::Ordering;

        assert!(step.0 != 0, "BUG: frequency step must be nonzero");
        match self.cmp(&target) {
            Ordering::Less => Self(self.0.saturating_add(step.0).min(target.0)),
            Ordering::Greater => Self(self.0.saturating_sub(step.0).max(target.0)),
            Ordering::Equal => self,
        }
    }

    /// Converts to megahertz as `f64`, keeping the fraction that
    /// [`Self::mhz`] drops.
    #[must_use]
    pub fn as_mhz(self) -> f64 {
        f64::from(self.0) / 1000.0
    }

    /// Construct from fractional megahertz, for a model that solves in
    /// them, rounded to the nearest kilohertz. A negative or not-a-number
    /// value gives zero, and one past the range gives the largest value.
    // A float to integer cast saturates, which is the behaviour stated above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    #[must_use]
    pub fn from_mhz_f64(mhz: f64) -> Self {
        Self((mhz * 1000.0 + 0.5) as u32)
    }
}

/// Inclusive operating-frequency envelope. A tuner ramps inside this
/// range and register calculators reject targets outside it.
#[derive(Clone, Copy)]
pub struct FrequencyRange {
    min: Frequency,
    max: Frequency,
}

impl FrequencyRange {
    /// A range from `min` to `max`, both inclusive. The caller keeps `min` at
    /// or below `max`.
    #[must_use]
    pub const fn new(min: Frequency, max: Frequency) -> Self {
        Self { min, max }
    }

    /// The lowest frequency of the range, inclusive.
    #[must_use]
    pub const fn min(self) -> Frequency {
        self.min
    }

    /// The highest frequency of the range, inclusive.
    #[must_use]
    pub const fn max(self) -> Frequency {
        self.max
    }
}

/// Voltage in millivolts. Used for ASIC core voltage targets and PSU
/// DAC encoding. Negative values are not representable; the rails the
/// miner controls are all single-ended positive supplies.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(inline, description = "A voltage in mV."))]
pub struct Voltage(u32);

/// The schema of the integer a [`Voltage`] serializes as, so a record that
/// holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Voltage {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u32 as postcard_schema::Schema>::SCHEMA;
}

impl Voltage {
    /// Construct from millivolts, the unit of the stored value.
    #[must_use]
    pub const fn from_mv(mv: u32) -> Self {
        Self(mv)
    }

    /// Millivolts, with no loss.
    #[must_use]
    pub const fn mv(self) -> u32 {
        self.0
    }

    /// Volts as `f64`, with the fraction.
    #[must_use]
    pub fn as_volts(self) -> f64 {
        f64::from(self.0) / 1000.0
    }
}

/// Electrical power in milliwatts. PSU-side sensors report this value,
/// and measured-power control loops use it as a target and feedback.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(inline, description = "A power in mW."))]
pub struct Power(u32);

/// The schema of the integer a [`Power`] serializes as, so a record that
/// holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Power {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u32 as postcard_schema::Schema>::SCHEMA;
}

impl Power {
    /// No power, the start value of a sum.
    pub const ZERO: Self = Self(0);

    /// Milliwatts in one watt.
    const MW_PER_W: u32 = 1000;

    /// Construct from milliwatts, the unit of the stored value.
    #[must_use]
    pub const fn from_mw(mw: u32) -> Self {
        Self(mw)
    }

    /// Milliwatts, with no loss.
    #[must_use]
    pub const fn mw(self) -> u32 {
        self.0
    }

    /// Whole watts, for a field that holds no fraction. The part below
    /// one watt is dropped.
    #[must_use]
    pub const fn watts(self) -> u32 {
        self.0 / Self::MW_PER_W
    }

    /// The sum, or the largest power when it does not fit.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    /// `self` less `other`, or zero when `other` is larger: a power is
    /// never negative.
    #[must_use]
    pub const fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }

    /// The gap between `self` and `other`, whichever is larger.
    #[must_use]
    pub const fn abs_diff(self, other: Self) -> Self {
        Self(self.0.abs_diff(other.0))
    }

    /// `self` moved `share` of the way to `target`, from either side: a
    /// `share` of 0.25 covers a quarter of the gap. It is one step of a
    /// running average, and one step of a ramp toward a target.
    ///
    /// A power has no sign, so the gap is itself a power, and the side
    /// `target` is on decides whether the share of it is added or
    /// subtracted. A `share` that is negative or not a number moves
    /// nothing, and a `share` above 1 passes `target`.
    #[must_use]
    pub fn moved_toward(self, target: Self, share: f64) -> Self {
        let step = self.abs_diff(target) * share;
        if target >= self {
            self.saturating_add(step)
        } else {
            self.saturating_sub(step)
        }
    }

    /// Convert to watts as `f64`, for a caller that computes in watts
    /// rather than in integer milliwatts.
    #[must_use]
    pub fn as_watts(self) -> f64 {
        f64::from(self.0) / f64::from(Self::MW_PER_W)
    }

    /// Construct from fractional watts, for a model that computes in
    /// them, rounded to the nearest milliwatt. A negative or not-a-number
    /// value gives zero, and one past the range gives the largest value.
    #[must_use]
    pub fn from_watts_f64(watts: f64) -> Self {
        Self::from_milliwatts_f64(watts * f64::from(Self::MW_PER_W))
    }

    /// Fractional milliwatts rounded to the nearest whole one, with a
    /// half rounded up. It is the one place a float becomes a power, so
    /// every conversion and every product rounds and saturates alike.
    // A float to integer cast saturates, and it gives zero for a value
    // that is not a number.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn from_milliwatts_f64(milliwatts: f64) -> Self {
        Self((milliwatts + 0.5) as u32)
    }
}

/// A power times a ratio, rounded to the nearest milliwatt. A negative or
/// not-a-number ratio gives zero, and a product past the range gives the
/// largest value.
///
/// The product is taken in milliwatts, the unit the power is stored in,
/// so the only rounding is the one that ends it.
impl core::ops::Mul<f64> for Power {
    type Output = Self;

    fn mul(self, ratio: f64) -> Self {
        Self::from_milliwatts_f64(f64::from(self.0) * ratio)
    }
}

/// A thermal conductance in milliwatts for each degree Celsius: the heat
/// that a path carries for each degree across it. The cooling loop
/// reports the conductance from the heatsink to the air in it.
#[repr(transparent)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ThermalConductance(u32);

impl ThermalConductance {
    /// Construct from milliwatts for each degree Celsius, the unit of the
    /// stored value.
    #[must_use]
    pub const fn from_mw_per_celsius(mw_per_celsius: u32) -> Self {
        Self(mw_per_celsius)
    }

    /// Milliwatts for each degree Celsius, with no loss.
    #[must_use]
    pub const fn mw_per_celsius(self) -> u32 {
        self.0
    }

    /// Construct from fractional watts for each degree, for a model that
    /// computes in them, rounded to the nearest thousandth. A negative or
    /// not-a-number value gives zero, and one past the range gives the
    /// largest value.
    // A float to integer cast saturates, which is the behaviour stated above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    #[must_use]
    pub fn from_watts_per_celsius_f64(watts_per_celsius: f64) -> Self {
        Self((watts_per_celsius * 1000.0 + 0.5) as u32)
    }
}

/// Electrical current in milliamps. PSU and shunt sensors report it, and
/// a driver programs its limits with it.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(inline, description = "A current in mA."))]
pub struct Current(u32);

/// The schema of the integer a [`Current`] serializes as, so a record that
/// holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Current {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u32 as postcard_schema::Schema>::SCHEMA;
}

impl Current {
    /// Construct from milliamps, the unit of the stored value.
    #[must_use]
    pub const fn from_ma(ma: u32) -> Self {
        Self(ma)
    }

    /// Construct from whole amps, for a value stated in amps, such as a
    /// supply's rated limit.
    #[must_use]
    pub const fn from_amps(amps: u32) -> Self {
        Self(amps.saturating_mul(1000))
    }

    /// Milliamps, with no loss.
    #[must_use]
    pub const fn ma(self) -> u32 {
        self.0
    }
}

/// Energy per hash in millijoules per terahash, against the theoretical
/// hashrate of one hash per core per clock cycle.
///
/// It serializes as its integer mJ/TH, and a stored zero does not
/// deserialize.
#[repr(transparent)]
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "An efficiency in mJ/TH, never zero.")
)]
pub struct Efficiency(NonZeroU32);

/// The schema of the integer an [`Efficiency`] serializes as, so a record
/// that holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Efficiency {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <NonZeroU32 as postcard_schema::Schema>::SCHEMA;
}

impl Efficiency {
    /// Construct from millijoules for each terahash, which is never zero.
    #[must_use]
    pub const fn from_mj_per_th(mj_per_th: NonZeroU32) -> Self {
        Self(mj_per_th)
    }

    /// Millijoules for each terahash, never zero.
    #[must_use]
    pub const fn mj_per_th(self) -> u32 {
        self.0.get()
    }
}

/// Writes a unit that is held in thousandths of the unit it is shown in,
/// as those units with three decimals, for the log line and the event
/// log. The division runs in integers, so a log line pulls in no software
/// floating point.
macro_rules! show_in_thousandths {
    ($unit:ty, |$value:ident| $thousandths:expr) => {
        impl fmt::Display for $unit {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let $value = self;
                let thousandths: u32 = $thousandths;
                write!(f, "{}.{:03}", thousandths / 1000, thousandths % 1000)
            }
        }

        #[cfg(feature = "defmt")]
        impl defmt::Format for $unit {
            fn format(&self, f: defmt::Formatter<'_>) {
                let $value = self;
                let thousandths: u32 = $thousandths;
                defmt::write!(
                    f,
                    "{=u32}.{=u32:03}",
                    thousandths / 1000,
                    thousandths % 1000
                );
            }
        }
    };
}

// Megahertz, volts, watts, amps, and joules per terahash.
show_in_thousandths!(Frequency, |frequency| frequency.khz());
show_in_thousandths!(Voltage, |voltage| voltage.mv());
show_in_thousandths!(Power, |power| power.mw());
show_in_thousandths!(Current, |current| current.ma());
show_in_thousandths!(Efficiency, |efficiency| efficiency.mj_per_th());
show_in_thousandths!(ThermalConductance, |value| value.mw_per_celsius());

/// Temperature in millicelsius, and the one type that firmware holds and
/// compares a temperature in. A raw number appears only where a value
/// leaves the firmware: [`millicelsius`](Self::millicelsius) for the
/// event log, [`celsius_i32`](Self::celsius_i32) for the API, and
/// [`celsius_f64`](Self::celsius_f64) for the heat balance in
/// `ubos-cooling`, which computes in degrees Celsius.
///
/// It serializes as its integer millicelsius, so a config that holds it
/// stores and exchanges the same number the type holds.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    postcard_schema::Schema,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "A temperature in millidegrees Celsius.")
)]
pub struct Temperature(i32);

/// Degrees Celsius with three decimals, computed in integers so that a log
/// line pulls in no software floating point.
impl fmt::Display for Temperature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:03}", magnitude / 1000, magnitude % 1000)
    }
}

/// Degrees Celsius, as [`Display`](fmt::Display) writes them.
#[cfg(feature = "defmt")]
impl defmt::Format for Temperature {
    fn format(&self, f: defmt::Formatter<'_>) {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        defmt::write!(
            f,
            "{=str}{=u32}.{=u32:03}",
            sign,
            magnitude / 1000,
            magnitude % 1000
        );
    }
}

impl Temperature {
    /// Construct from millidegrees Celsius, the unit of the stored value.
    #[must_use]
    pub const fn from_millicelsius(millicelsius: i32) -> Self {
        Self(millicelsius)
    }

    /// Construct from fractional degrees Celsius, for a driver whose
    /// conversion formula computes in them, rounded to the nearest
    /// millicelsius.
    // A temperature in degrees times a thousand is well inside i32.
    #[allow(clippy::cast_possible_truncation)]
    #[must_use]
    pub fn from_celsius_f64(celsius: f64) -> Self {
        let millicelsius = celsius * 1000.0;
        let nudge = if millicelsius < 0.0 { -0.5 } else { 0.5 };
        Self((millicelsius + nudge) as i32)
    }

    /// Construct from whole degrees Celsius. A value past the range saturates.
    #[must_use]
    pub const fn from_celsius(celsius: i32) -> Self {
        Self(celsius.saturating_mul(1000))
    }

    /// Millidegrees Celsius, with no loss.
    #[must_use]
    pub const fn millicelsius(self) -> i32 {
        self.0
    }

    /// Truncated toward zero.
    #[must_use]
    pub const fn celsius_i32(self) -> i32 {
        self.0 / 1000
    }

    /// Degrees Celsius as `f64`, with the fraction.
    #[must_use]
    pub fn celsius_f64(self) -> f64 {
        f64::from(self.0) / 1000.0
    }
}

/// Fan PWM duty cycle in percent, clamped to `0..=100`. The
/// constructor saturates rather than failing because every existing
/// producer is expected to be in range, and the clamp gives a safer
/// fallback than an `Option` that callers would unwrap.
///
/// It serializes as its integer percent. It has no `Deserialize`, so a
/// value read from outside cannot skip the clamp.
#[repr(transparent)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "A fan duty cycle in percent, 0 to 100.")
)]
pub struct FanPwm(u8);

impl FanPwm {
    /// The fan gets no drive.
    pub const ZERO: Self = Self(0);
    /// The fan gets full drive, 100 percent.
    pub const FULL: Self = Self(100);

    /// Construct from percent. A value above 100 gives 100.
    #[must_use]
    pub const fn from_percent(percent: u8) -> Self {
        let clamped = if percent > 100 { 100 } else { percent };
        Self(clamped)
    }

    /// Percent, from 0 to 100.
    #[must_use]
    pub const fn percent(self) -> u8 {
        self.0
    }
}

/// Fan tachometer reading in revolutions per minute. Read-only
/// telemetry: the tach task derives it from pulse counts and
/// publishes it, no control loop consumes it.
///
/// It serializes as its integer RPM.
#[repr(transparent)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "A fan speed in RPM.")
)]
pub struct FanRpm(u32);

impl FanRpm {
    /// Construct from revolutions per minute.
    #[must_use]
    pub const fn from_rpm(rpm: u32) -> Self {
        Self(rpm)
    }

    /// Revolutions per minute, the unit of the stored value.
    #[must_use]
    pub const fn rpm(self) -> u32 {
        self.0
    }
}

/// Mining work in difficulty-1 shares. A solution found against a target
/// of difficulty `d` counts as `d` shares, whatever filter the chip runs,
/// so a sum of shares over any mix of targets is a sum of expected hashes.
///
/// It serializes as its integer count of shares.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "Mining work in difficulty-1 shares.")
)]
pub struct Shares(u64);

/// The schema of the integer a [`Shares`] serializes as, so a record that
/// holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Shares {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u64 as postcard_schema::Schema>::SCHEMA;
}

impl Shares {
    /// Expected hashes behind one share.
    pub const HASHES_PER_SHARE: u64 = 1 << 32;

    /// Construct from a count of shares at difficulty 1.
    #[must_use]
    pub const fn new(shares: u64) -> Self {
        Self(shares)
    }

    /// The count of shares at difficulty 1.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The sum, or `u64::MAX` shares when it does not fit.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

/// Hashes a chip computed, each counted as one, whatever target it met.
/// A count of work against a target is [`Shares`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hashes(u64);

impl Hashes {
    /// Construct from a count of hashes.
    #[must_use]
    pub const fn new(hashes: u64) -> Self {
        Self(hashes)
    }

    /// The count of hashes, with no loss.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The sum, or `u64::MAX` hashes when it does not fit.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

/// Difficulty of a share target: the expected number of difficulty-1
/// shares of work behind one solution that meets the target.
///
/// It serializes as its integer difficulty.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "The difficulty of a share target.")
)]
pub struct Difficulty(u64);

/// The schema of the integer a [`Difficulty`] serializes as, so a record
/// that holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Difficulty {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u64 as postcard_schema::Schema>::SCHEMA;
}

impl Difficulty {
    /// Construct from a difficulty, where 1 is the difficulty of one share of
    /// [`Shares`].
    #[must_use]
    pub const fn new(difficulty: u64) -> Self {
        Self(difficulty)
    }

    /// The difficulty as an integer.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Hashrate in hashes per second.
///
/// It serializes as its integer H/s.
#[repr(transparent)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(inline, description = "A hashrate in H/s.")
)]
pub struct Hashrate(u64);

/// The schema of the integer a [`Hashrate`] serializes as, so a record
/// that holds one keeps the schema hash it had when it held the integer.
impl postcard_schema::Schema for Hashrate {
    const SCHEMA: &'static postcard_schema::schema::NamedType =
        <u64 as postcard_schema::Schema>::SCHEMA;
}

impl Hashrate {
    /// The rate from which [`Display`](fmt::Display) writes gigahashes.
    const HPS_PER_GH: u64 = 1_000_000_000;
    /// One hundredth of a gigahash per second, the last digit shown.
    const HPS_PER_HUNDREDTH_GH: u64 = Self::HPS_PER_GH / 100;
    /// Hashes per second in one MH/s.
    const HPS_PER_MH: u64 = 1_000_000;
    /// Hashes per second in one TH/s.
    const HPS_PER_TH: u64 = 1_000_000_000_000;

    /// Construct from hashes per second, the unit of the stored value.
    #[must_use]
    pub const fn from_hps(hps: u64) -> Self {
        Self(hps)
    }

    /// The rate of `mhs` megahashes per second, for a table that holds
    /// its rates in MH/s.
    ///
    /// Saturates at `u64::MAX` H/s.
    #[must_use]
    pub const fn from_mhs(mhs: u64) -> Self {
        Self(mhs.saturating_mul(Self::HPS_PER_MH))
    }

    /// The rate of `ths` terahashes per second, or `None` when it does
    /// not fit a `u64` in H/s.
    #[must_use]
    pub const fn checked_from_ths(ths: u64) -> Option<Self> {
        match ths.checked_mul(Self::HPS_PER_TH) {
            Some(hps) => Some(Self(hps)),
            None => None,
        }
    }

    /// Hashes per second, with no loss.
    #[must_use]
    pub const fn hps(self) -> u64 {
        self.0
    }

    /// Whole terahashes per second, for a field that holds no fraction.
    /// The part below one TH/s is dropped.
    #[must_use]
    pub const fn ths(self) -> u64 {
        self.0 / Self::HPS_PER_TH
    }

    /// The sum, or the largest hashrate when it does not fit.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    /// The rate times `factor`, or the largest hashrate when it does not fit.
    #[must_use]
    pub const fn saturating_mul(self, factor: u64) -> Self {
        Self(self.0.saturating_mul(factor))
    }
}

/// The rate with its unit, for a screen and a log line: whole H/s below
/// 1 GH/s, and GH/s with two decimals, truncated, from there up.
impl fmt::Display for Hashrate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < Self::HPS_PER_GH {
            return write!(f, "{} H/s", self.0);
        }
        let whole = self.0 / Self::HPS_PER_GH;
        let hundredths = (self.0 % Self::HPS_PER_GH) / Self::HPS_PER_HUNDREDTH_GH;
        write!(f, "{whole}.{hundredths:02} GH/s")
    }
}

/// The rate with its unit, as [`Display`](fmt::Display) writes it.
#[cfg(feature = "defmt")]
impl defmt::Format for Hashrate {
    fn format(&self, f: defmt::Formatter<'_>) {
        if self.0 < Self::HPS_PER_GH {
            defmt::write!(f, "{=u64} H/s", self.0);
            return;
        }
        let whole = self.0 / Self::HPS_PER_GH;
        let hundredths = (self.0 % Self::HPS_PER_GH) / Self::HPS_PER_HUNDREDTH_GH;
        defmt::write!(f, "{=u64}.{=u64:02} GH/s", whole, hundredths);
    }
}
