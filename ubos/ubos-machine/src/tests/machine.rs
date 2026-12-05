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
use crate::forge_axe::FORGE_AXE_PSU;

/// Whether `machine` has a threshold for the kind that its cooling
/// setpoint names.
fn target_has_a_threshold<Psu: Copy>(machine: &MachineDescriptor<Psu>) -> bool {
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
        FORGE_AXE_PSU,
    )));
}

/// Whether `machine` has a threshold for each kind that one of its
/// sensors reads. The build checks the sensors of the hashboard alone,
/// and this covers the sensors of the PSU too.
fn reads_have_thresholds<Psu: Copy>(machine: &MachineDescriptor<Psu>) -> bool {
    let dangerous = machine.hashboard.defaults.dangerous;
    machine
        .sensors()
        .flat_map(SensorDescriptor::sources)
        .flatten()
        .filter_map(|source| source.kind())
        .all(|kind| dangerous.temp(kind).is_some())
}

#[test]
fn every_machine_has_a_threshold_for_each_kind_it_reads() {
    assert!(reads_have_thresholds(&MINIMINER_RP2040));
    assert!(reads_have_thresholds(&MINIMINER_RP2350));
    assert!(reads_have_thresholds(&MINIMINER_BMM_ADAPTER));
    assert!(reads_have_thresholds(&MINIMINER_ESP32S3));
    assert!(reads_have_thresholds(&HASHNODE));
    assert!(reads_have_thresholds(&MachineDescriptor::forge_axe(
        CONTROL_BOARD_FORGE_AXE,
        crate::FORGE_AXE_HASHBOARD,
        FORGE_AXE_PSU,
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
        FORGE_AXE_PSU,
    );
    assert!(gains_are_negative(forge_axe.cooling_pid));
}
