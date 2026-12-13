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

use ubos_config::{Config, CoolingConfig};

use super::*;
use ubos_config::TunerInfo;

#[test]
fn bmm101_max_rail_voltage_clamps_to_psu_ceiling() {
    // Chip stack 4 * 422 mV = 1688 mV exceeds the BMM101_HASHBOARD PSU's
    // configured upper bound 1675 mV; max_rail_voltage clamps to the
    // PSU ceiling so PsuDriver::set_voltage never returns Error::OutOfRange
    // when the tuner anchors the open-core rail at this value.
    assert_eq!(BMM101_HASHBOARD.max_rail_voltage(), Voltage::from_mv(1675));
}

// The stack of the chips is above the limit on both boards, so the rail
// ceiling is the limit of the supply.
#[test]
fn bfmx4_max_rail_voltage_clamps_to_psu_ceiling() {
    assert_eq!(BFMX4_HASHBOARD.max_rail_voltage(), Voltage::from_mv(4800));
}

#[test]
fn forge_axe_max_rail_voltage_clamps_to_psu_ceiling() {
    assert_eq!(
        FORGE_AXE_HASHBOARD.max_rail_voltage(),
        Voltage::from_mv(1200)
    );
}

/// The tuners of the boards that carry the BMM101.
const TUNERS: &[TunerInfo] = &[
    TunerInfo::Fixed { name: "Fixed" },
    TunerInfo::Power {
        name: "PowerRamp",
        reads_efficiency: true,
    },
];

/// The bounds of a BMM101 machine with both tuners.
static BMM101_BOUNDS: MiningBounds = crate::MINIMINER_RP2350.bounds(TUNERS);

/// The values a BMM101 hands to a new config are the ones the board has
/// always started on.
#[test]
fn bmm101_defaults_hold_its_start_values() {
    assert_eq!(
        BMM101_HASHBOARD.defaults,
        HashboardDefaults {
            frequency: Frequency::from_mhz(525),
            voltage: Voltage::from_mv(1400),
            efficiency: Efficiency::from_mj_per_th(NonZeroU32::new(40_000).expect("nonzero")),
            dangerous: TemperatureDescriptor {
                chip: None,
                hashboard: Some(Temperature::from_celsius(83)),
            },
            cooling_target: ControlTarget {
                source: Source::Hashboard,
                statistic: Statistic::Max,
                temp: Temperature::from_celsius(60),
            },
            min_fan_pwm: FanPwm::from_percent(20),
        }
    );
}

/// The values the hashnode hashboard hands to a new config are the ones
/// the board has always started on.
#[test]
fn bfmx4_defaults_hold_its_start_values() {
    assert_eq!(
        BFMX4_HASHBOARD.defaults,
        HashboardDefaults {
            frequency: Frequency::from_mhz(600),
            voltage: Voltage::from_mv(4550),
            efficiency: Efficiency::from_mj_per_th(NonZeroU32::new(15_000).expect("nonzero")),
            dangerous: TemperatureDescriptor {
                chip: Some(Temperature::from_celsius(110)),
                hashboard: Some(Temperature::from_celsius(75)),
            },
            cooling_target: ControlTarget {
                source: Source::Hashboard,
                statistic: Statistic::Max,
                temp: Temperature::from_celsius(47),
            },
            min_fan_pwm: FanPwm::from_percent(20),
        }
    );
}

/// The mining metadata names the chip and the board, and carries the
/// defaults of the board.
#[test]
fn mining_info_reads_the_identity_and_the_defaults() {
    let info = BMM101_HASHBOARD.mining_info(&BMM101_BOUNDS, DefaultTuning::Fixed);
    assert_eq!(info.asic_model, "BM1362");
    assert_eq!(info.device_model, "miniminer");
    assert_eq!(info.swarm_color, "blue");
    assert_eq!(info.asic_count, 4);
    assert_eq!(info.default_frequency, Frequency::from_mhz(525));
    assert_eq!(info.default_voltage, Voltage::from_mv(1400));
    assert_eq!(
        info.default_efficiency,
        Efficiency::from_mj_per_th(NonZeroU32::new(40_000).expect("nonzero"))
    );
    assert_eq!(info.default_tuning, DefaultTuning::Fixed);
}

// The serial actor compares this pointer with the one of its driver.
#[test]
fn each_hashboard_names_the_chip_it_carries() {
    for (board, chip) in [
        (&BMM101_HASHBOARD, Chip::Bm1362),
        (&BFMX4_HASHBOARD, Chip::Bm1370),
        (&FORGE_AXE_HASHBOARD, Chip::Bm1370),
    ] {
        assert!(core::ptr::eq(board.chip, chip.chip_descriptor()));
    }
}

#[test]
fn thermal_info_serves_the_kinds_that_each_hashboard_reads() {
    let kinds = |board: &HashboardDescriptor| {
        let bounds = board.thermal_info().bounds;
        (
            bounds.dangerous_hashboard_temp.is_some(),
            bounds.dangerous_chip_temp.is_some(),
        )
    };
    assert_eq!(kinds(&BMM101_HASHBOARD), (true, false));
    assert_eq!(kinds(&BFMX4_HASHBOARD), (true, true));
    assert_eq!(kinds(&FORGE_AXE_HASHBOARD), (true, true));
}

#[test]
fn each_hashboard_reads_the_kinds_that_its_sensors_give() {
    let kinds =
        |board: &HashboardDescriptor| (board.hashboard_temp_present(), board.chip_temp_present());
    assert_eq!(kinds(&BMM101_HASHBOARD), (true, false));
    assert_eq!(kinds(&BFMX4_HASHBOARD), (true, true));
    assert_eq!(kinds(&FORGE_AXE_HASHBOARD), (true, true));
}

#[test]
fn a_chip_that_reads_its_die_gives_a_chip_temperature_without_a_sensor() {
    static CHIP: ChipDescriptor = ChipDescriptor {
        reads_die_temp: true,
        ..*Chip::Bm1362.chip_descriptor()
    };
    let board = HashboardDescriptor {
        chip: &CHIP,
        temp: &[],
        ..BMM101_HASHBOARD
    };
    assert!(board.chip_temp_present());
    assert!(!board.hashboard_temp_present());
}

#[test]
#[should_panic(expected = "a default dangerous hashboard temperature exactly when")]
fn a_hashboard_reading_with_no_default_hashboard_limit_panics() {
    let board = HashboardDescriptor {
        defaults: HashboardDefaults {
            dangerous: TemperatureDescriptor {
                chip: None,
                hashboard: None,
            },
            ..BMM101_HASHBOARD.defaults
        },
        ..BMM101_HASHBOARD
    };
    let _ = board.thermal_info();
}

#[test]
#[should_panic(expected = "a default dangerous hashboard temperature exactly when")]
fn a_default_hashboard_limit_with_no_hashboard_reading_panics() {
    let board = HashboardDescriptor {
        temp: &[],
        ..BMM101_HASHBOARD
    };
    let _ = board.thermal_info();
}

#[test]
#[should_panic(expected = "a default dangerous chip temperature exactly when")]
fn a_chip_reading_with_no_default_chip_limit_panics() {
    let board = HashboardDescriptor {
        defaults: HashboardDefaults {
            dangerous: TemperatureDescriptor {
                chip: None,
                ..BFMX4_HASHBOARD.defaults.dangerous
            },
            ..BFMX4_HASHBOARD.defaults
        },
        ..BFMX4_HASHBOARD
    };
    let _ = board.thermal_info();
}

#[test]
#[should_panic(expected = "a default dangerous chip temperature exactly when")]
fn a_default_chip_limit_with_no_chip_reading_panics() {
    let board = HashboardDescriptor {
        defaults: HashboardDefaults {
            dangerous: TemperatureDescriptor {
                chip: Some(Temperature::from_celsius(105)),
                ..BMM101_HASHBOARD.defaults.dangerous
            },
            ..BMM101_HASHBOARD.defaults
        },
        ..BMM101_HASHBOARD
    };
    let _ = board.thermal_info();
}

/// A stored config that fails a check takes the values of the board, so
/// those values pass the checks themselves.
#[test]
fn the_factory_config_of_each_board_passes_its_thermal_and_target_checks() {
    for board in [&BMM101_HASHBOARD, &BFMX4_HASHBOARD, &FORGE_AXE_HASHBOARD] {
        let config = Config::for_board(&board.defaults, DefaultTuning::Fixed);
        let bounds = board.thermal_info().bounds;
        assert_eq!(config.thermal.validate(&bounds), Ok(()));
        assert_eq!(
            CoolingConfig::validate_target(config.cooling.target, &config.thermal, &bounds),
            Ok(())
        );
    }
}
