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

//! Unit tests for the cells, the layout and the fills of the dashboard.

use std::string::{String, ToString};
use std::vec::Vec;

use embassy_time::Duration;
use ubos_core::units::{FanPwm, FanRpm, Hashrate, Power, Temperature, Voltage};
use ubos_psu::PsuReading;

use super::*;

const KNOWN: Snapshot = Snapshot {
    hashrate: Hashrate::from_hps(123_450_000_000_000),
    temperature: Some(Temperature::from_celsius(65)),
    target: Some(Temperature::from_celsius(70)),
    fan_rpm: Some(FanRpm::from_rpm(4_200)),
    fan_pwm: Some(FanPwm::from_percent(55)),
    psu: Some(PsuReading {
        wall_power: Some(Power::from_mw(1_250_000)),
        rail_power: Some(Power::from_mw(1_200_999)),
        output_voltage_set: Voltage::from_mv(12_000),
        output_voltage_measured: Voltage::from_mv(11_985),
        timestamp_ms: 0,
        sensor_fault: false,
    }),
    uptime: Duration::from_secs(3 * SECS_PER_DAY + 4 * SECS_PER_HOUR + 5 * SECS_PER_MINUTE + 6),
    state: Some(MiningState::Running),
    ipv4: Some(core::net::Ipv4Addr::new(10, 0, 0, 7)),
    unix_secs: Some(45_296),
};

const UNKNOWN: Snapshot = Snapshot {
    hashrate: Hashrate::from_hps(0),
    temperature: None,
    target: None,
    fan_rpm: None,
    fan_pwm: None,
    psu: None,
    uptime: Duration::from_secs(0),
    state: None,
    ipv4: None,
    unix_secs: None,
};

fn texts(snapshot: &Snapshot) -> [Option<String>; 8] {
    CELLS.map(|(_, read)| {
        let mut buffer = [0; TEXT_BYTES];
        read(snapshot, &mut buffer).map(ToString::to_string)
    })
}

fn uptime_of(secs: u64) -> String {
    let mut buffer = [0; TEXT_BYTES];
    uptime(&mut buffer, secs)
        .expect("the uptime fits the buffer")
        .to_string()
}

/// The area of the label line and of the value line of each cell.
fn lines() -> Vec<Rectangle> {
    cells()
        .flat_map(|cell| {
            [
                (label_offset(), LABEL_FONT.height()),
                (value_offset(), VALUE_FONT.height()),
            ]
            .map(|(offset, height)| Rectangle::new(cell + offset, Size::new(LINE_WIDTH, height)))
        })
        .collect()
}

/// A screen that no fill has reached, a `None` for each pixel.
fn blank() -> Vec<Option<Rgb888>> {
    std::vec![None; (SIZE.width * SIZE.height) as usize]
}

fn paint(
    screen: &mut [Option<Rgb888>],
    fills: impl Iterator<Item = (Rectangle, impl Iterator<Item = Rgb888>)>,
) {
    for (area, colors) in fills {
        let colors: Vec<_> = colors.collect();
        assert_eq!(colors.len(), area.points().count());
        for (point, color) in area.points().zip(colors) {
            assert!(SCREEN.contains(point));
            let index = point.y.cast_unsigned() * SIZE.width + point.x.cast_unsigned();
            screen[index as usize] = Some(color);
        }
    }
}

fn pixel(screen: &[Option<Rgb888>], point: Point) -> Option<Rgb888> {
    screen[(point.y.cast_unsigned() * SIZE.width + point.x.cast_unsigned()) as usize]
}

fn has_ink(screen: &[Option<Rgb888>], area: Rectangle) -> bool {
    area.points()
        .any(|point| pixel(screen, point).is_some_and(|color| color != BACKGROUND_COLOR))
}

#[test]
fn a_power_the_supply_does_not_measure_shows_a_dash() {
    let psu = KNOWN.psu.expect("the known snapshot carries a reading");
    let snapshot = Snapshot {
        psu: Some(PsuReading {
            wall_power: None,
            ..psu
        }),
        ..KNOWN
    };
    assert_eq!(texts(&snapshot)[2].as_deref(), Some("- / 1200 W"));
}

#[test]
fn each_cell_shows_its_known_value() {
    assert_eq!(
        texts(&KNOWN).map(|text| text.expect("a known value")),
        [
            "123.45 TH/s",
            "65 °C / 70 °C",
            "1250 W / 1200 W",
            "12.00 V / 11.98 V",
            "4200 RPM / 55 %",
            "3d 4h 5m",
            "Running",
            "10.0.0.7",
        ]
    );
}

#[test]
fn a_cell_with_an_unknown_value_shows_none() {
    assert_eq!(
        texts(&UNKNOWN),
        [
            Some("0.00 TH/s".to_string()),
            None,
            None,
            None,
            None,
            Some("0m 0s".to_string()),
            None,
            None,
        ]
    );
}

#[test]
fn the_temperature_shows_no_target_while_the_fan_control_follows_none() {
    let snapshot = Snapshot {
        target: None,
        ..KNOWN
    };

    assert_eq!(texts(&snapshot)[1].as_deref(), Some("65 °C / -"));
}

#[test]
fn the_fan_cell_needs_both_the_speed_and_the_duty() {
    let snapshot = Snapshot {
        fan_pwm: None,
        ..KNOWN
    };

    assert_eq!(texts(&snapshot)[4], None);
}

#[test]
fn every_state_of_the_miner_has_a_text() {
    let states = [
        MiningState::WaitingForPool,
        MiningState::Starting,
        MiningState::Running,
        MiningState::Stopped,
        MiningState::NoTemperature,
        MiningState::ChainFailed,
    ];

    assert_eq!(
        states.map(status),
        [
            "Waiting for pool",
            "Starting",
            "Running",
            "Stopped",
            "No temperature",
            "Chain failed",
        ]
    );
}

#[test]
fn the_uptime_drops_its_smallest_unit_as_it_grows() {
    assert_eq!(uptime_of(0), "0m 0s");
    assert_eq!(uptime_of(SECS_PER_HOUR - 1), "59m 59s");
    assert_eq!(uptime_of(SECS_PER_HOUR), "1h 0m");
    assert_eq!(uptime_of(SECS_PER_DAY - 1), "23h 59m");
    assert_eq!(uptime_of(SECS_PER_DAY), "1d 0h 0m");
}

#[test]
fn hundredths_show_two_decimals() {
    assert_eq!(Hundredths(0).to_string(), "0.00");
    assert_eq!(Hundredths(5).to_string(), "0.05");
    assert_eq!(Hundredths(100).to_string(), "1.00");
    assert_eq!(Hundredths(12_345).to_string(), "123.45");
}

#[test]
fn the_cells_cover_the_screen_with_no_overlap() {
    let cells: Vec<_> = cells().map(|cell| Rectangle::new(cell, CELL)).collect();

    assert_eq!(cells.len(), CELLS.len());
    for point in SCREEN.points() {
        assert_eq!(
            cells.iter().filter(|cell| cell.contains(point)).count(),
            1,
            "{point:?}"
        );
    }
}

#[test]
fn a_frame_draws_each_label_and_each_value_and_nothing_else() {
    for snapshot in [KNOWN, UNKNOWN] {
        let mut screen = blank();
        paint(&mut screen, Dashboard.backdrop());
        paint(&mut screen, Dashboard.frame(&snapshot));
        let lines = lines();

        for line in &lines {
            assert!(has_ink(&screen, *line), "{line:?}");
        }
        for point in SCREEN.points() {
            let in_a_line = lines.iter().any(|line| line.contains(point));
            let color = pixel(&screen, point).expect("the backdrop covers the screen");
            assert!(in_a_line || color == BACKGROUND_COLOR, "{point:?}");
        }
    }
}

#[test]
fn the_backdrop_replaces_the_boot_frame() {
    let (mut screen, mut backdrop) = (blank(), blank());
    paint(&mut screen, Dashboard.boot());
    assert!(has_ink(&screen, SCREEN));
    paint(&mut screen, Dashboard.backdrop());
    paint(&mut backdrop, Dashboard.backdrop());

    assert_eq!(screen, backdrop);
}

#[test]
fn a_value_covers_the_longer_value_before_it() {
    let (mut screen, mut unknown) = (blank(), blank());
    paint(&mut screen, values(&KNOWN));
    paint(&mut screen, values(&UNKNOWN));
    paint(&mut unknown, values(&UNKNOWN));

    assert_eq!(screen, unknown);
}
