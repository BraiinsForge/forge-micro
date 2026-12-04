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

//! The EMC2302-1 conversions: the vendor's own example, the valid
//! count limit, a stopped fan, the ranges and the duty range. The bus
//! tests script each transfer of the driver and each failure of one.

use std::vec;
use std::vec::Vec;

use embassy_futures::block_on;
use embedded_hal_async::i2c::ErrorKind;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

use super::*;

/// Fan Configuration 1 at power-on, with RNG at its `01` setting.
const CONFIG_POWER_ON: u8 = 0x2B;
/// The power-on configuration with RNG set to `00`.
const CONFIG_RPM_MIN_500: u8 = 0x0B;
/// The power-on configuration with RNG set to `11`.
const CONFIG_RPM_MIN_4000: u8 = 0x6B;
/// A TACH Reading of 1296 counts, high byte first.
const TACH_1296: [u8; 2] = [0x28, 0x80];
/// What 1296 counts read at the multipliers 1, 2 and 8.
const RPM_1296_M1: u32 = 3034;
const RPM_1296_M2: u32 = 6068;
const RPM_1296_M8: u32 = 24272;

/// The transfers that set one channel's range from its power-on value.
fn set_range_transfers(channel: &Channel, written: u8) -> [Transaction; 2] {
    [
        Transaction::write_read(ADDRESS, vec![channel.config], vec![CONFIG_POWER_ON]),
        Transaction::write(ADDRESS, vec![channel.config, written]),
    ]
}

/// One TACH read of 1296 counts on `channel`.
fn tach_transfer(channel: &Channel) -> Transaction {
    Transaction::write_read(ADDRESS, vec![channel.tach], TACH_1296.to_vec())
}

/// Build the fan and the tach over `transfers` and hand back the bus, so
/// the test can check that every transfer ran.
fn build(range: Range, transfers: &[Transaction]) -> (Fan<Mock>, Tach<Mock>, Mock) {
    let bus = Mock::new(transfers);
    let (fan, tach) = block_on(new_with_range(range, || bus.clone()));
    (fan, tach, bus)
}

#[test]
fn setup_writes_the_range_and_the_tach_reads_at_it() {
    let [a, b] = &CHANNELS;
    let mut transfers = Vec::new();
    transfers.extend(set_range_transfers(a, CONFIG_RPM_MIN_500));
    transfers.extend(set_range_transfers(b, CONFIG_RPM_MIN_500));
    transfers.extend([tach_transfer(a), tach_transfer(b)]);
    let (_fan, mut tach, mut bus) = build(Range::RpmMin500, &transfers);

    let rpms = block_on(tach.read_rpms());

    assert_eq!(rpms.map(FanRpm::rpm), [RPM_1296_M1; FANS]);
    bus.done();
}

#[test]
fn failed_config_read_keeps_the_power_on_range() {
    let [a, b] = &CHANNELS;
    let mut transfers = vec![
        Transaction::write_read(ADDRESS, vec![a.config], vec![0]).with_error(ErrorKind::Other),
    ];
    transfers.extend(set_range_transfers(b, CONFIG_RPM_MIN_500));
    transfers.extend([tach_transfer(a), tach_transfer(b)]);
    let (_fan, mut tach, mut bus) = build(Range::RpmMin500, &transfers);

    let rpms = block_on(tach.read_rpms());

    assert_eq!(rpms.map(FanRpm::rpm), [RPM_1296_M2, RPM_1296_M1]);
    bus.done();
}

#[test]
fn failed_config_write_keeps_the_range_read_back() {
    let [a, b] = &CHANNELS;
    let mut transfers = vec![
        Transaction::write_read(ADDRESS, vec![a.config], vec![CONFIG_RPM_MIN_4000]),
        Transaction::write(ADDRESS, vec![a.config, CONFIG_RPM_MIN_500])
            .with_error(ErrorKind::Other),
    ];
    transfers.extend(set_range_transfers(b, CONFIG_RPM_MIN_500));
    transfers.extend([tach_transfer(a), tach_transfer(b)]);
    let (_fan, mut tach, mut bus) = build(Range::RpmMin500, &transfers);

    let rpms = block_on(tach.read_rpms());

    assert_eq!(rpms.map(FanRpm::rpm), [RPM_1296_M8, RPM_1296_M1]);
    bus.done();
}

#[test]
fn failed_tach_read_reports_a_stopped_fan() {
    let [a, b] = &CHANNELS;
    let mut transfers = Vec::new();
    transfers.extend(set_range_transfers(a, CONFIG_RPM_MIN_500));
    transfers.extend(set_range_transfers(b, CONFIG_RPM_MIN_500));
    transfers.extend([
        Transaction::write_read(ADDRESS, vec![a.tach], vec![0, 0]).with_error(ErrorKind::Other),
        tach_transfer(b),
    ]);
    let (_fan, mut tach, mut bus) = build(Range::RpmMin500, &transfers);

    let rpms = block_on(tach.read_rpms());

    assert_eq!(rpms.map(FanRpm::rpm), [0, RPM_1296_M1]);
    bus.done();
}

#[test]
fn duty_reaches_the_second_fan_when_the_first_write_fails() {
    let [a, b] = &CHANNELS;
    let setting = duty_to_setting(FanPwm::from_percent(40));
    let mut transfers = Vec::new();
    transfers.extend(set_range_transfers(a, CONFIG_POWER_ON));
    transfers.extend(set_range_transfers(b, CONFIG_POWER_ON));
    transfers.extend([
        Transaction::write(ADDRESS, vec![a.setting, setting]).with_error(ErrorKind::Other),
        Transaction::write(ADDRESS, vec![b.setting, setting]),
    ]);
    let (mut fan, _tach, mut bus) = build(Range::POWER_ON, &transfers);

    block_on(fan.set_pwm(FanPwm::from_percent(40)));

    bus.done();
}

#[test]
fn the_fan_written_first_changes_on_each_call() {
    let [a, b] = &CHANNELS;
    let setting = duty_to_setting(FanPwm::from_percent(40));
    let write = |channel: &Channel| Transaction::write(ADDRESS, vec![channel.setting, setting]);
    let mut transfers = Vec::new();
    transfers.extend(set_range_transfers(a, CONFIG_POWER_ON));
    transfers.extend(set_range_transfers(b, CONFIG_POWER_ON));
    transfers.extend([write(a), write(b), write(b), write(a)]);
    let (mut fan, _tach, mut bus) = build(Range::POWER_ON, &transfers);

    block_on(fan.set_pwm(FanPwm::from_percent(40)));
    block_on(fan.set_pwm(FanPwm::from_percent(40)));

    bus.done();
}

// The vendor's own example: 3000 RPM is a TACH target of 1296, 51h in
// the TACH Target Register.
#[test]
fn vendor_example() {
    // 1296 is 510h; 51h is its leading two hex digits.
    assert_eq!(1296, 0x510);
    // At RNG = 00 (m = 1) the TACH Reading holds 1296 as 28h 80h.
    let reading = TachReading::new()
        .with_count(1296)
        .into_bits()
        .to_be_bytes();
    assert_eq!(reading, [0x28, 0x80]);
    // 51h in the high byte alone is 2592 counts, the power-on m = 2 count.
    let high_byte_only = TachReading::from_bits(u16::from_be_bytes([0x51, 0x00]));
    assert_eq!(high_byte_only.count(), 2 * 1296);
    // 1296 reads back 3034 RPM; 3000 RPM is 1310.72 counts.
    let count = TachReading::from_bits(u16::from_be_bytes(reading)).count();
    assert_eq!(
        FanRpm::from(RawTach {
            count,
            range: Range::RpmMin500,
        })
        .rpm(),
        3034
    );
}

#[test]
fn count_past_the_valid_maximum_reads_stopped() {
    assert_eq!(
        FanRpm::from(RawTach {
            count: TACH_COUNT_VALID_MAX,
            range: Range::RpmMin500,
        })
        .rpm(),
        501
    );
    for count in [TACH_COUNT_VALID_MAX + 1, 0x1FFF, 0] {
        assert_eq!(
            FanRpm::from(RawTach {
                count,
                range: Range::RpmMin500,
            })
            .rpm(),
            0,
            "count {count}"
        );
    }
}

// RNG 00, 01, 10 and 11 multiply the count by 1, 2, 4 and 8.
#[test]
fn range_multipliers() {
    let ranges = [
        (Range::RpmMin500, 1),
        (Range::RpmMin1000, 2),
        (Range::RpmMin2000, 4),
        (Range::RpmMin4000, 8),
    ];
    for (range, m) in ranges {
        assert_eq!(range.multiplier(), m, "{range:?}");
    }
}

// Fan Configuration 1 resets to 2Bh: UDT 011, EDG 01, the power-on
// range and ENAG off. Setting a range changes RNG only.
#[test]
fn range_in_fan_configuration_1() {
    let power_on = FanConfig1::from_bits(0x2B);
    assert_eq!(power_on.update_time(), 0b011);
    assert_eq!(power_on.edges(), 0b01);
    assert_eq!(power_on.range(), Range::POWER_ON);
    assert!(!power_on.closed_loop());
    assert_eq!(power_on.with_range(Range::RpmMin500).into_bits(), 0x0B);
    for range in [
        Range::RpmMin500,
        Range::RpmMin1000,
        Range::RpmMin2000,
        Range::RpmMin4000,
    ] {
        let config = power_on.with_range(range);
        assert_eq!(config.range(), range);
        assert_eq!(config.with_range(Range::POWER_ON), power_on, "{range:?}");
    }
}

#[test]
fn duty_scales_to_the_fan_setting() {
    assert_eq!(duty_to_setting(FanPwm::ZERO), 0);
    assert_eq!(duty_to_setting(FanPwm::from_percent(40)), 102);
    assert_eq!(duty_to_setting(FanPwm::FULL), u8::MAX);
}
