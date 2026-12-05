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

//! Tests of the thermal info that a machine serves.

extern crate std;

use super::*;

const HASHBOARD: Option<Temperature> = Some(Temperature::from_celsius(83));
const CHIP: Option<Temperature> = Some(Temperature::from_celsius(105));

fn info(hashboard: Option<Temperature>, chip: Option<Temperature>) -> ThermalInfo {
    thermal_info(&TemperatureDescriptor { chip, hashboard })
}

fn info_of(
    hashboard: Option<RangeInclusive<Temperature>>,
    chip: Option<RangeInclusive<Temperature>>,
) -> ThermalInfo {
    ThermalInfo {
        bounds: ThermalBounds {
            dangerous_hashboard_temp: hashboard,
            dangerous_chip_temp: chip,
            cooldown_temp: COOLDOWN_TEMP,
        },
    }
}

#[test]
fn the_info_serves_a_dangerous_range_only_for_a_kind_that_the_machine_reads() {
    assert_eq!(info(None, CHIP), info_of(None, Some(DANGEROUS_CHIP_TEMP)));
    assert_eq!(
        info(HASHBOARD, None),
        info_of(Some(DANGEROUS_HASHBOARD_TEMP), None)
    );
    assert_eq!(
        info(HASHBOARD, CHIP),
        info_of(Some(DANGEROUS_HASHBOARD_TEMP), Some(DANGEROUS_CHIP_TEMP))
    );
}

#[test]
fn a_kind_that_the_machine_does_not_read_is_null_in_the_json() {
    let json = serde_json::to_string(&info(None, CHIP)).expect("the info serializes");
    assert_eq!(
        json,
        r#"{"bounds":{"dangerousHashboardTemp":null,"dangerousChipTemp":{"start":50000,"end":115000},"cooldownTemp":{"start":20000,"end":90000}}}"#
    );
}
