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

//! Every machine has a stop threshold for exactly the kinds of reading its
//! sensor table takes, so the thermal loop judges each reading against a
//! threshold of its own kind.

use ubos_temperature::SensorDescriptor;
use ubos_thermal::TempSource;

use super::*;
use crate::control_board::CONTROL_BOARD_FORGE_AXE;
use crate::forge_axe::FORGE_AXE_PSU;

/// What each channel of `sensor` measures.
fn sources(sensor: &SensorDescriptor) -> [Option<TempSource>; 5] {
    match *sensor {
        SensorDescriptor::Lm75a(part) => [Some(part.local()), None, None, None, None],
        SensorDescriptor::Tmp102(part) => [Some(part.local()), None, None, None, None],
        SensorDescriptor::Tmp461(part) => {
            [Some(part.local()), Some(part.remote()), None, None, None]
        }
        SensorDescriptor::Tmp464(part) => {
            let [first, second, third, fourth] = part.remote();
            [Some(part.local()), first, second, third, fourth]
        }
    }
}

/// Whether `machine` has a threshold for a kind exactly when one of its
/// sensors reads that kind, and names a cooling setpoint, only for a kind
/// it has a threshold for, so its default target follows a kind it reads.
fn kinds_match_sensors<Psu: Copy>(machine: &MachineDescriptor<Psu>) -> bool {
    let reads =
        |kind: fn(TempSource) -> bool| machine.sensors().flat_map(sources).flatten().any(kind);
    let defaults = machine.hashboard.defaults;
    let dangerous = defaults.dangerous;
    dangerous.chip.is_some() == reads(|source| matches!(source, TempSource::Chip { .. }))
        && dangerous.hashboard.is_some()
            == reads(|source| matches!(source, TempSource::Hashboard { .. }))
        && dangerous.temp(defaults.cooling_target.source).is_some()
}

#[test]
fn every_machine_has_a_threshold_for_each_kind_it_reads() {
    assert!(kinds_match_sensors(&MINIMINER_RP2040));
    assert!(kinds_match_sensors(&MINIMINER_RP2350));
    assert!(kinds_match_sensors(&MINIMINER_BMM_ADAPTER));
    assert!(kinds_match_sensors(&MINIMINER_ESP32S3));
    assert!(kinds_match_sensors(&HASHNODE));
    assert!(kinds_match_sensors(&MachineDescriptor::forge_axe(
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
