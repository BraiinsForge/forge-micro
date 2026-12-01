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

//! The tuner set of a machine that serves both kinds of tuning: which
//! policy each kind selects, and what a policy answers for the kind it
//! does not serve.

use core::num::NonZeroU32;

use embassy_time::Instant;
use ubos_config::{FrequencyVoltageTarget, Tuning};
use ubos_core::units::{Efficiency, Hashrate, Power};
use ubos_machine::BMM101_HASHBOARD;
use ubos_tuner::{ChainReadings, Plan, Readings, Tuner};

use super::fixed::FixedTuner;
use super::power_ramp::PowerRampTuner;
use super::{MachineTuner, PowerTarget, Tuners};

/// A fixed target at the point the chain boots at, so no ramp is owed.
fn fixed_at_safe_boot() -> Tuning {
    Tuning::Fixed(FrequencyVoltageTarget {
        frequency: BMM101_HASHBOARD.chip.frequency_range.min(),
        voltage: BMM101_HASHBOARD.max_rail_voltage(),
    })
}

fn power_config() -> ubos_config::PowerTarget {
    ubos_config::PowerTarget {
        input_power: Power::from_mw(40_000),
        efficiency: Efficiency::from_mj_per_th(NonZeroU32::new(40_000).expect("nonzero")),
    }
}

/// One present chain at safe boot, before the first PSU sample.
fn safe_boot() -> Readings<1> {
    Readings {
        now: Instant::from_millis(0),
        voltage: BMM101_HASHBOARD.max_rail_voltage(),
        psu: None,
        dangerous_chip_temp: None,
        chains: [Some(ChainReadings {
            chips: u16::from(BMM101_HASHBOARD.num_chips),
            frequency: BMM101_HASHBOARD.chip.frequency_range.min(),
            hottest: None,
            hashrate: Hashrate::default(),
        })],
    }
}

fn commands_nothing(plan: &Plan<1>) -> bool {
    plan.rail.is_none() && plan.frequencies == [None]
}

#[test]
fn power_target_copies_both_fields_of_the_config() {
    let config = power_config();
    let target = PowerTarget::from(config);
    assert_eq!(target.input_power, config.input_power);
    assert_eq!(target.efficiency, config.efficiency);
}

#[test]
fn set_selects_the_policy_of_each_tuning() {
    let fixed = <Tuners as MachineTuner<1>>::select(&fixed_at_safe_boot(), &BMM101_HASHBOARD);
    assert!(matches!(fixed, Some(Tuners::Fixed(_))));
    let power =
        <Tuners as MachineTuner<1>>::select(&Tuning::Power(power_config()), &BMM101_HASHBOARD);
    assert!(matches!(power, Some(Tuners::PowerRamp(_))));
}

#[test]
fn set_steps_the_policy_it_selected() {
    let readings = safe_boot();

    // A target above the safe boot point, so the plan carries a command
    // that a policy which declined the tuning would lack.
    let target = FrequencyVoltageTarget {
        frequency: BMM101_HASHBOARD.chip.frequency_range.max(),
        voltage: BMM101_HASHBOARD.max_rail_voltage(),
    };
    let tuning = Tuning::Fixed(target);
    let mut set = <Tuners as MachineTuner<1>>::select(&tuning, &BMM101_HASHBOARD)
        .expect("fixed tuning selects a policy");
    let mut alone = FixedTuner::new(&BMM101_HASHBOARD);
    let plan = set.step(&tuning, &readings, &());
    assert!(!commands_nothing(&plan));
    assert_eq!(plan, Tuner::step(&mut alone, target.into(), &readings, &()));

    let tuning = Tuning::Power(power_config());
    let mut set = <Tuners as MachineTuner<1>>::select(&tuning, &BMM101_HASHBOARD)
        .expect("power tuning selects a policy");
    let mut alone = PowerRampTuner::new(&BMM101_HASHBOARD);
    assert_eq!(
        set.step(&tuning, &readings, &()),
        Tuner::step(&mut alone, power_config().into(), &readings, &()),
    );
}

#[test]
fn each_policy_declines_the_other_tuning() {
    let readings = safe_boot();
    let fixed = fixed_at_safe_boot();
    let power = Tuning::Power(power_config());

    assert!(<FixedTuner as MachineTuner<1>>::select(&power, &BMM101_HASHBOARD).is_none());
    assert!(<PowerRampTuner as MachineTuner<1>>::select(&fixed, &BMM101_HASHBOARD).is_none());

    let mut tuner = FixedTuner::new(&BMM101_HASHBOARD);
    let plan = MachineTuner::<1>::step(&mut tuner, &power, &readings, &());
    assert!(commands_nothing(&plan));

    let mut tuner = PowerRampTuner::new(&BMM101_HASHBOARD);
    let plan = MachineTuner::<1>::step(&mut tuner, &fixed, &readings, &());
    assert!(commands_nothing(&plan));
}
