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

use super::*;

#[test]
fn frequency_from_mhz_saturates_above_u32_max_khz() {
    // Inputs above u32::MAX / 1000 would overflow the kHz scalar.
    // saturating_mul caps at u32::MAX rather than wrapping, so a
    // corrupted input cannot present as a plausibly low clock.
    let max_mhz = u32::MAX / 1000;
    assert_eq!(Frequency::from_mhz(max_mhz).khz(), max_mhz * 1000);
    assert_eq!(Frequency::from_mhz(max_mhz + 1).khz(), u32::MAX);
    assert_eq!(Frequency::from_mhz(u32::MAX).khz(), u32::MAX);
}

// Four chips of 514 cores draw 40 W at 40 J/TH at 486.38 MHz. A zero
// core count, or a value past its scalar, gives none.
#[test]
fn frequency_try_from_power_and_efficiency_spreads_the_hashrate_over_the_cores() {
    for (mw, mj_per_th, cores, expected) in [
        (40_000, 40_000, 4 * 514, Some(486_381)),
        (40_000, 40_000, 0, None),
        (u32::MAX, 1, 1, None),
    ] {
        let frequency = Frequency::try_from_power_and_efficiency(
            Power::from_mw(mw),
            Efficiency::from_mj_per_th(core::num::NonZeroU32::new(mj_per_th).expect("nonzero")),
            cores,
        );
        assert_eq!(frequency.map(Frequency::khz), expected);
    }
}

// Four chips of 514 cores give 1 TH/s at 486.381 MHz. A zero core
// count, or a value past its scalar, gives none.
#[test]
fn frequency_try_from_hashrate_spreads_the_hashrate_over_the_cores() {
    for (hps, cores, expected) in [
        (1_000_000_000_000, 4 * 514, Some(486_381)),
        (1_000_000_000_000, 0, None),
        (u64::MAX, 1, None),
    ] {
        let frequency = Frequency::try_from_hashrate(Hashrate::from_hps(hps), cores);
        assert_eq!(frequency.map(Frequency::khz), expected);
    }
}

#[test]
fn frequency_range_reports_its_inclusive_bounds() {
    let range = FrequencyRange::new(Frequency::from_mhz(50), Frequency::from_mhz(1000));
    assert_eq!(range.min(), Frequency::from_mhz(50));
    assert_eq!(range.max(), Frequency::from_mhz(1000));
}

#[test]
fn frequency_snap_down_floors_to_step_grid() {
    let step = Frequency::from_khz(6_250);
    for (input, expected) in [(0, 0), (6_249, 0), (550_000, 550_000), (551_000, 550_000)] {
        assert_eq!(Frequency::from_khz(input).snap_down(step).khz(), expected);
    }
}

#[test]
fn frequency_step_toward_moves_without_overshoot() {
    for (current, target, step, expected) in [
        (100, 200, 25, 125),
        (200, 100, 25, 175),
        (100, 110, 25, 110),
        (110, 100, 25, 100),
        (100, 100, 25, 100),
        (10, 0, 25, 0),
        (u32::MAX - 10, u32::MAX, 25, u32::MAX),
    ] {
        assert_eq!(
            Frequency::from_khz(current)
                .step_toward(Frequency::from_khz(target), Frequency::from_khz(step))
                .khz(),
            expected,
        );
    }
}

#[test]
#[should_panic(expected = "BUG: frequency step must be nonzero")]
fn frequency_snap_down_rejects_zero() {
    let _ = Frequency::from_khz(100).snap_down(Frequency::from_khz(0));
}

#[test]
#[should_panic(expected = "BUG: frequency step must be nonzero")]
fn frequency_step_toward_rejects_zero() {
    let _ = Frequency::from_khz(100).step_toward(Frequency::from_khz(200), Frequency::from_khz(0));
}

#[test]
fn a_temperature_displays_in_degrees() {
    extern crate std;
    use std::string::ToString;
    let shown = |millicelsius| Temperature::from_millicelsius(millicelsius).to_string();
    assert_eq!(shown(95_125), "95.125");
    assert_eq!(shown(5), "0.005");
    assert_eq!(shown(-1_500), "-1.500");
    assert_eq!(shown(-500), "-0.500");
}

#[test]
fn a_fractional_temperature_rounds_to_the_nearest_millicelsius() {
    let millicelsius = |celsius| Temperature::from_celsius_f64(celsius).millicelsius();
    assert_eq!(millicelsius(41.5), 41_500);
    assert_eq!(millicelsius(41.4996), 41_500);
    assert_eq!(millicelsius(41.4994), 41_499);
    assert_eq!(millicelsius(-1.4996), -1_500);
}

#[test]
fn current_is_built_from_amps_and_milliamps() {
    assert_eq!(Current::from_amps(3).ma(), 3000);
    assert_eq!(Current::from_ma(1500).ma(), 1500);
    assert_eq!(Current::from_amps(u32::MAX).ma(), u32::MAX);
}

#[test]
fn a_fractional_conductance_rounds_to_the_nearest_thousandth() {
    assert_eq!(
        ThermalConductance::from_watts_per_celsius_f64(72.4996),
        ThermalConductance::from_mw_per_celsius(72_500)
    );
    assert_eq!(
        ThermalConductance::from_watts_per_celsius_f64(-1.0),
        ThermalConductance::from_mw_per_celsius(0)
    );
    assert_eq!(
        ThermalConductance::from_watts_per_celsius_f64(f64::NAN),
        ThermalConductance::from_mw_per_celsius(0)
    );
    assert_eq!(
        ThermalConductance::from_watts_per_celsius_f64(1.0e12),
        ThermalConductance::from_mw_per_celsius(u32::MAX)
    );
}

#[test]
fn power_converts_to_watts() {
    assert!((Power::from_mw(2500).as_watts() - 2.5).abs() < 1e-9);
}

#[test]
fn power_reads_whole_watts_and_drops_the_rest() {
    assert_eq!(Power::from_mw(6_000_000).watts(), 6000);
    assert_eq!(Power::from_mw(2999).watts(), 2);
    assert_eq!(Power::ZERO.watts(), 0);
}

#[test]
fn a_fractional_power_rounds_to_the_nearest_milliwatt() {
    assert_eq!(Power::from_watts_f64(2.5004), Power::from_mw(2_500));
    assert_eq!(Power::from_watts_f64(2.5006), Power::from_mw(2_501));
    assert_eq!(Power::from_watts_f64(-3.0), Power::from_mw(0));
    assert_eq!(Power::from_watts_f64(f64::NAN), Power::from_mw(0));
    assert_eq!(Power::from_watts_f64(1.0e12), Power::from_mw(u32::MAX));
}

#[test]
fn a_fractional_frequency_rounds_to_the_nearest_kilohertz() {
    assert_eq!(
        Frequency::from_mhz_f64(100.0004),
        Frequency::from_khz(100_000)
    );
    assert_eq!(
        Frequency::from_mhz_f64(100.0006),
        Frequency::from_khz(100_001)
    );
    assert_eq!(Frequency::from_mhz_f64(-5.0), Frequency::from_khz(0));
    assert_eq!(Frequency::from_mhz_f64(f64::NAN), Frequency::from_khz(0));
    assert_eq!(
        Frequency::from_mhz_f64(1.0e12),
        Frequency::from_khz(u32::MAX)
    );
}

#[test]
fn powers_add_without_wrapping() {
    assert_eq!(
        Power::from_mw(1_500).saturating_add(Power::from_mw(2_000)),
        Power::from_mw(3_500)
    );
    assert_eq!(
        Power::from_mw(u32::MAX).saturating_add(Power::from_mw(1)),
        Power::from_mw(u32::MAX)
    );
}

#[test]
fn powers_subtract_down_to_zero() {
    assert_eq!(
        Power::from_mw(3_500).saturating_sub(Power::from_mw(2_000)),
        Power::from_mw(1_500)
    );
    assert_eq!(
        Power::from_mw(2_000).saturating_sub(Power::from_mw(3_500)),
        Power::from_mw(0)
    );
}

#[test]
fn frequencies_add_without_wrapping() {
    assert_eq!(
        Frequency::from_khz(400_000).saturating_add(Frequency::from_khz(60_000)),
        Frequency::from_khz(460_000)
    );
    assert_eq!(
        Frequency::from_khz(u32::MAX).saturating_add(Frequency::from_khz(1)),
        Frequency::from_khz(u32::MAX)
    );
}

#[test]
fn frequencies_subtract_down_to_zero() {
    assert_eq!(
        Frequency::from_khz(460_000).saturating_sub(Frequency::from_khz(60_000)),
        Frequency::from_khz(400_000)
    );
    assert_eq!(
        Frequency::from_khz(60_000).saturating_sub(Frequency::from_khz(460_000)),
        Frequency::from_khz(0)
    );
}

// A unit with no reading is zero, which the API reports where a source
// has not published yet.
#[test]
fn default_units_are_zero() {
    assert_eq!(Frequency::default().khz(), 0);
    assert_eq!(Voltage::default().mv(), 0);
    assert_eq!(Power::default().mw(), 0);
    assert_eq!(Current::default().ma(), 0);
    assert_eq!(FanPwm::default(), FanPwm::ZERO);
    assert_eq!(FanRpm::default().rpm(), 0);
}

// A unit shown in thousandths of a larger unit writes three decimals of
// it, so a 6.25 MHz step and a millivolt both survive the log line.
#[test]
fn a_scaled_unit_displays_with_three_decimals() {
    extern crate std;
    use std::string::ToString;
    assert_eq!(Frequency::from_khz(487_500).to_string(), "487.500");
    assert_eq!(Frequency::from_khz(0).to_string(), "0.000");
    assert_eq!(Voltage::from_mv(1_405).to_string(), "1.405");
    assert_eq!(Power::from_mw(44_000).to_string(), "44.000");
    assert_eq!(Power::from_mw(u32::MAX).to_string(), "4294967.295");
    assert_eq!(Current::from_ma(25_500).to_string(), "25.500");
    assert_eq!(Current::from_ma(7).to_string(), "0.007");
    assert_eq!(
        ThermalConductance::from_mw_per_celsius(72_500).to_string(),
        "72.500"
    );
    let efficiency =
        Efficiency::from_mj_per_th(core::num::NonZeroU32::new(40_001).expect("nonzero"));
    assert_eq!(efficiency.to_string(), "40.001");
}

#[test]
fn shares_and_difficulty_keep_their_inner_value() {
    assert_eq!(Shares::new(4_096).get(), 4_096);
    assert_eq!(Shares::default().get(), 0);
    assert_eq!(Difficulty::new(256).get(), 256);
    assert_eq!(Difficulty::default().get(), 0);
}

#[test]
fn shares_add_without_wrapping() {
    assert_eq!(
        Shares::new(3).saturating_add(Shares::new(4)),
        Shares::new(7)
    );
    assert_eq!(
        Shares::new(u64::MAX).saturating_add(Shares::new(1)),
        Shares::new(u64::MAX)
    );
}

#[test]
fn hashes_add_without_wrapping() {
    assert_eq!(Hashes::default().get(), 0);
    assert_eq!(
        Hashes::new(3).saturating_add(Hashes::new(4)),
        Hashes::new(7)
    );
    assert_eq!(
        Hashes::new(u64::MAX).saturating_add(Hashes::new(1)),
        Hashes::new(u64::MAX)
    );
}

// A value past 2^32 shows that the whole `u64` crosses, not a narrower
// integer.
#[test]
fn shares_and_difficulty_serialize_as_their_integer() {
    const PAST_U32: u64 = 1 << 40;
    const PAST_U32_TEXT: &str = "1099511627776";
    let shares = Shares::new(PAST_U32);
    assert_eq!(
        serde_json::to_string(&shares).expect("serializes"),
        PAST_U32_TEXT
    );
    assert_eq!(
        serde_json::from_str::<Shares>(PAST_U32_TEXT).expect("deserializes"),
        shares
    );
    let difficulty = Difficulty::new(PAST_U32);
    assert_eq!(
        serde_json::to_string(&difficulty).expect("serializes"),
        PAST_U32_TEXT
    );
    assert_eq!(
        serde_json::from_str::<Difficulty>(PAST_U32_TEXT).expect("deserializes"),
        difficulty
    );
}

#[test]
fn a_hashrate_keeps_its_inner_value() {
    assert_eq!(Hashrate::from_hps(450_000_000_000).hps(), 450_000_000_000);
    assert_eq!(Hashrate::default().hps(), 0);
}

#[test]
fn hashrates_add_without_wrapping() {
    assert_eq!(
        Hashrate::from_hps(3).saturating_add(Hashrate::from_hps(4)),
        Hashrate::from_hps(7)
    );
    assert_eq!(
        Hashrate::from_hps(u64::MAX).saturating_add(Hashrate::from_hps(1)),
        Hashrate::from_hps(u64::MAX)
    );
}

#[test]
fn a_hashrate_scales_from_megahashes_and_terahashes() {
    assert_eq!(
        Hashrate::from_mhs(180_000),
        Hashrate::from_hps(180_000_000_000)
    );
    assert_eq!(Hashrate::from_mhs(u64::MAX), Hashrate::from_hps(u64::MAX));
    assert_eq!(
        Hashrate::checked_from_ths(170),
        Some(Hashrate::from_hps(170_000_000_000_000))
    );
    assert_eq!(Hashrate::checked_from_ths(u64::MAX), None);
}

#[test]
fn hashrate_reads_whole_terahashes_and_drops_the_rest() {
    assert_eq!(Hashrate::from_hps(221_000_000_000_000).ths(), 221);
    assert_eq!(Hashrate::from_hps(1_999_999_999_999).ths(), 1);
    assert_eq!(Hashrate::from_hps(0).ths(), 0);
}

#[test]
fn a_hashrate_multiplies_without_wrapping() {
    assert_eq!(
        Hashrate::from_hps(3).saturating_mul(2),
        Hashrate::from_hps(6)
    );
    assert_eq!(
        Hashrate::from_hps(u64::MAX).saturating_mul(2),
        Hashrate::from_hps(u64::MAX)
    );
}

#[test]
fn a_hashrate_serializes_as_its_integer() {
    const PAST_U32_TEXT: &str = "450000000000";
    let hashrate = Hashrate::from_hps(450_000_000_000);
    assert_eq!(
        serde_json::to_string(&hashrate).expect("serializes"),
        PAST_U32_TEXT
    );
    assert_eq!(
        serde_json::from_str::<Hashrate>(PAST_U32_TEXT).expect("deserializes"),
        hashrate
    );
}

// The text changes unit at 1 GH/s, and the second decimal is truncated.
#[test]
fn a_hashrate_displays_in_hashes_or_gigahashes() {
    extern crate std;
    use std::string::ToString;
    let shown = |hps| Hashrate::from_hps(hps).to_string();
    assert_eq!(shown(0), "0 H/s");
    assert_eq!(shown(999_999_999), "999999999 H/s");
    assert_eq!(shown(1_000_000_000), "1.00 GH/s");
    assert_eq!(shown(1_509_999_999), "1.50 GH/s");
    assert_eq!(shown(450_070_000_000), "450.07 GH/s");
}

#[test]
fn a_power_scales_by_a_ratio_and_stops_at_its_bounds() {
    assert_eq!(Power::from_mw(1_000) * 0.25, Power::from_mw(250));
    assert_eq!(Power::from_mw(10) * 0.26, Power::from_mw(3));
    // An exact half rounds up, at any size of the power.
    assert_eq!(Power::from_mw(10) * 0.25, Power::from_mw(3));
    assert_eq!(Power::from_mw(1_005) * 0.5, Power::from_mw(503));
    assert_eq!(Power::from_mw(1_000) * -1.0, Power::ZERO);
    assert_eq!(Power::from_mw(1_000) * f64::NAN, Power::ZERO);
    assert_eq!(Power::from_mw(u32::MAX) * 2.0, Power::from_mw(u32::MAX));
}

#[test]
fn the_gap_of_two_powers_has_no_sign() {
    assert_eq!(
        Power::from_mw(7).abs_diff(Power::from_mw(3)),
        Power::from_mw(4)
    );
    assert_eq!(
        Power::from_mw(3).abs_diff(Power::from_mw(7)),
        Power::from_mw(4)
    );
}

#[test]
fn a_power_moves_a_share_of_the_way_to_another() {
    let (lower_power, higher_power) = (Power::from_mw(1_000), Power::from_mw(2_000));
    assert_eq!(
        lower_power.moved_toward(higher_power, 0.25),
        Power::from_mw(1_250)
    );
    assert_eq!(
        higher_power.moved_toward(lower_power, 0.25),
        Power::from_mw(1_750)
    );
    assert_eq!(lower_power.moved_toward(higher_power, 1.0), higher_power);
    assert_eq!(lower_power.moved_toward(higher_power, 0.0), lower_power);
    assert_eq!(higher_power.moved_toward(lower_power, -0.5), higher_power);
    assert_eq!(
        higher_power.moved_toward(lower_power, f64::NAN),
        higher_power
    );
    assert_eq!(
        lower_power.moved_toward(higher_power, 1.5),
        Power::from_mw(2_500)
    );
}
