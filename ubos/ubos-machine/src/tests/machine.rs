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

//! Every machine names a cooling setpoint of a kind that it has a stop
//! threshold for, so its default target follows a kind that it reads.

use super::*;
use crate::control_board::CONTROL_BOARD_FORGE_AXE;
use ubos_psu::FAPS0001_PSU;

/// Whether `machine` has a threshold for the kind that its cooling
/// setpoint names.
fn target_has_a_threshold<B>(machine: &MachineDescriptor<B>) -> bool {
    let defaults = machine.hashboard.defaults;
    defaults
        .dangerous
        .temp(defaults.cooling_target.source)
        .is_some()
}

#[test]
fn every_machine_has_a_threshold_for_the_kind_its_fan_follows() {
    assert!(target_has_a_threshold(&MINIMINER_RP2040));
    assert!(target_has_a_threshold(&MINIMINER_RP2350));
    assert!(target_has_a_threshold(&MINIMINER_BMM_ADAPTER));
    assert!(target_has_a_threshold(&MINIMINER_ESP32S3));
    assert!(target_has_a_threshold(&HASHNODE));
    assert!(target_has_a_threshold(&MachineDescriptor::forge_axe(
        CONTROL_BOARD_FORGE_AXE,
        crate::FORGE_AXE_HASHBOARD,
        FAPS0001_PSU,
    )));
}

/// Whether each gain of `tuning` raises the duty of a hotter machine.
fn gains_are_negative(tuning: PidTuning) -> bool {
    tuning.proportional < 0 && tuning.integral < 0 && tuning.derivative < 0
}

#[test]
fn every_machine_has_three_negative_gains() {
    assert!(gains_are_negative(MINIMINER_RP2040.cooling_pid));
    assert!(gains_are_negative(MINIMINER_RP2350.cooling_pid));
    assert!(gains_are_negative(MINIMINER_BMM_ADAPTER.cooling_pid));
    assert!(gains_are_negative(MINIMINER_ESP32S3.cooling_pid));
    assert!(gains_are_negative(HASHNODE.cooling_pid));
    let forge_axe = MachineDescriptor::forge_axe(
        CONTROL_BOARD_FORGE_AXE,
        crate::FORGE_AXE_HASHBOARD,
        FAPS0001_PSU,
    );
    assert!(gains_are_negative(forge_axe.cooling_pid));
}

#[test]
fn the_bounds_hold_the_power_of_the_psu_when_a_tuner_reads_it() {
    const TUNERS: &[TunerInfo] = &[
        TunerInfo::Fixed { name: "Fixed" },
        TunerInfo::Power {
            name: "PowerRamp",
            reads_efficiency: true,
        },
    ];
    let power = BMM_PSU
        .input_power
        .expect("BUG: the miniminer supply has a measured input power");
    assert_eq!(
        MINIMINER_RP2350.bounds(TUNERS).input_power,
        Some(power.start..=power.last)
    );
}

// A range with no tuner to read it makes `ubos_config::bounds` panic.
#[test]
fn the_bounds_of_a_machine_with_no_power_tuner_hold_no_power() {
    const FIXED: &[TunerInfo] = &[TunerInfo::Fixed { name: "Fixed" }];
    let bounds = HASHNODE.bounds(FIXED);
    assert_eq!(bounds.input_power, None);
    assert_eq!(bounds.tuners, FIXED);
}

#[test]
fn the_bounds_hold_the_frequency_range_of_the_chip() {
    const FIXED: &[TunerInfo] = &[TunerInfo::Fixed { name: "Fixed" }];
    assert_eq!(
        MINIMINER_RP2350.bounds(FIXED).frequency,
        Frequency::from_mhz(50)..=Frequency::from_mhz(1000)
    );
}

#[test]
fn the_voltage_of_a_config_runs_from_the_floor_of_the_psu_to_the_rail_ceiling() {
    const FIXED: &[TunerInfo] = &[TunerInfo::Fixed { name: "Fixed" }];
    let forge_axe = MachineDescriptor::forge_axe(
        CONTROL_BOARD_FORGE_AXE,
        crate::FORGE_AXE_HASHBOARD,
        FAPS0001_PSU,
    );
    assert_eq!(
        forge_axe.voltage_range(),
        Voltage::from_mv(250)..=Voltage::from_mv(1200)
    );
    assert_eq!(
        HASHNODE.voltage_range(),
        Voltage::from_mv(400)..=Voltage::from_mv(4800)
    );
    assert_eq!(
        MINIMINER_RP2350.voltage_range(),
        BMM_PSU.voltage.start..=Voltage::from_mv(1675)
    );
    assert_eq!(forge_axe.bounds(FIXED).voltage, forge_axe.voltage_range());
}
