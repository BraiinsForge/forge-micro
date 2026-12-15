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

//! Unit tests for [`super::Accumulator`] and [`super::TempStats`].

use ubos_core::units::Temperature;

use super::{Accumulator, TempStats};
use crate::Statistic;

#[test]
fn an_accumulator_answers_the_coolest_the_mean_and_the_hottest_reading() {
    let sensors = Accumulator::from(Temperature::from_millicelsius(50_000))
        .include(Temperature::from_millicelsius(56_000));
    let chain = TempStats {
        min: Temperature::from_millicelsius(51_000),
        max: Temperature::from_millicelsius(53_000),
        mean: Temperature::from_millicelsius(52_000),
    };

    assert_eq!(
        sensors.include(chain).stats(),
        TempStats {
            min: Temperature::from_millicelsius(50_000),
            max: Temperature::from_millicelsius(56_000),
            mean: Temperature::from_millicelsius(52_666),
        }
    );
}

#[test]
fn a_chain_counts_once_and_gives_its_coolest_die() {
    let chain = |min, mean, max| TempStats {
        min: Temperature::from_celsius(min),
        max: Temperature::from_celsius(max),
        mean: Temperature::from_celsius(mean),
    };

    assert_eq!(
        Accumulator::from(chain(48, 60, 70))
            .include(chain(52, 64, 66))
            .stats(),
        chain(48, 62, 70)
    );
}

#[test]
fn a_statistic_names_the_hottest_or_the_mean_reading() {
    let stats = TempStats {
        min: Temperature::from_millicelsius(60_000),
        max: Temperature::from_millicelsius(72_000),
        mean: Temperature::from_millicelsius(65_000),
    };

    assert_eq!(stats.temp(Statistic::Max), stats.max);
    assert_eq!(stats.temp(Statistic::Mean), stats.mean);
}
