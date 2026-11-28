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

fn celsius(value: f64) -> Temperature {
    Temperature::from_celsius_f64(value)
}

#[test]
fn a_table_keeps_the_last_die_of_each_chip_and_when_one_answered() {
    let now = Instant::from_secs(1);
    let table = ChipTable::new();
    assert_eq!(table.last_answer(), None, "nothing has answered yet");

    table.record(ChipAddress::One(0), celsius(41.5), now);
    table.record(ChipAddress::One(1), celsius(38.0), now);
    let dies = table.temperature_summary().expect("two chips reported");
    assert_eq!(dies.chips.get(), 2);
    assert_eq!(dies.mean.millicelsius(), 39_750);
    assert_eq!(dies.lowest.millicelsius(), 38_000);
    assert_eq!(dies.highest.millicelsius(), 41_500);
    assert_eq!(table.last_answer(), Some(now));

    // A new die of a chip replaces its last one.
    let later = Instant::from_secs(2);
    table.record(ChipAddress::One(1), celsius(44.0), later);
    assert_eq!(
        table
            .temperature_summary()
            .map(|dies| dies.highest.millicelsius()),
        Some(44_000)
    );
    assert_eq!(table.last_answer(), Some(later));
}

#[test]
fn all_is_the_lone_chip_of_a_chain_of_one() {
    let table = ChipTable::new();
    table.record(ChipAddress::All, celsius(50.0), Instant::from_secs(1));
    let dies = table.temperature_summary().expect("the lone chip reported");
    assert_eq!(dies.chips.get(), 1);
    assert_eq!(dies.highest, Temperature::from_celsius_f64(50.0));
}
