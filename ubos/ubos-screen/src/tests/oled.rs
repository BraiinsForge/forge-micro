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

//! Unit tests for [`super::Oled`].

use std::string::ToString;

use embassy_time::Duration;
use ubos_core::units::{FanPwm, FanRpm, Hashrate};

use super::*;

const KNOWN: Snapshot = Snapshot {
    hashrate: Hashrate::from_hps(123_450_000_000_000),
    temperature: None,
    target: None,
    fan_rpm: Some(FanRpm::from_rpm(4_200)),
    fan_pwm: Some(FanPwm::from_percent(55)),
    psu: None,
    uptime: Duration::from_secs(0),
    state: None,
    ipv4: Some(core::net::Ipv4Addr::new(10, 0, 0, 7)),
    unix_secs: Some(45_296),
};

const SCREEN: Rectangle = Rectangle::new(Point::zero(), SIZE);

/// The framebuffer of a panel, a `bool` for each pixel in row order.
#[derive(Debug, PartialEq)]
struct Panel([bool; (SIZE.width * SIZE.height) as usize]);

impl Panel {
    fn blank() -> Self {
        Self([false; (SIZE.width * SIZE.height) as usize])
    }

    fn showing(snapshot: &Snapshot) -> Self {
        let mut panel = Self::blank();
        panel.paint(Oled.frame(snapshot));
        panel
    }

    /// A panel with `lines` as its lines of text, top to bottom.
    fn with_lines(lines: [&str; 4]) -> Self {
        let mut panel = Self::blank();
        for (top, text) in (0..).step_by(FONT.height() as usize).zip(lines) {
            panel.paint(font::line(
                Point::new(0, top),
                SIZE.width,
                &FONT,
                text,
                |coverage| BinaryColor::from(coverage >= LIT),
            ));
        }
        panel
    }

    fn paint(
        &mut self,
        fills: impl Iterator<Item = (Rectangle, impl Iterator<Item = BinaryColor>)>,
    ) {
        for (area, colors) in fills {
            let colors: std::vec::Vec<_> = colors.collect();
            assert_eq!(colors.len(), area.points().count());
            for (point, color) in area.points().zip(colors) {
                assert!(SCREEN.contains(point));
                self.0[index(point)] = color.is_on();
            }
        }
    }
}

fn index(point: Point) -> usize {
    (point.y.cast_unsigned() * SIZE.width + point.x.cast_unsigned()) as usize
}

#[test]
fn a_logo_lights_the_pixel_of_each_set_bit() {
    let mut logo = [0; size_of::<Logo>()];
    logo[0] = 0b1000_0000;
    logo[size_of::<Logo>() - 1] = 0b0000_0001;
    let mut lit = Panel::blank();
    lit.0[0] = true;
    lit.0[(SIZE.width * SIZE.height - 1) as usize] = true;

    let pixels: std::vec::Vec<_> = pixels(&logo).map(BinaryColor::is_on).collect();

    assert_eq!(pixels, lit.0);
}

#[test]
fn a_frame_shows_the_address_the_time_the_fan_and_the_hashrate() {
    let hashrate = KNOWN.hashrate.to_string();

    assert_eq!(
        Panel::showing(&KNOWN),
        Panel::with_lines(["10.0.0.7", "12:34:56 UTC", "55% 4200 RPM", &hashrate])
    );
}

#[test]
fn a_frame_says_what_the_network_has_not_given_yet() {
    let snapshot = Snapshot {
        ipv4: None,
        unix_secs: None,
        ..KNOWN
    };
    let hashrate = KNOWN.hashrate.to_string();

    assert_eq!(
        Panel::showing(&snapshot),
        Panel::with_lines(["no ip", "no sync", "55% 4200 RPM", &hashrate])
    );
}

#[test]
fn a_board_without_a_fan_leaves_the_fan_line_blank() {
    let snapshot = Snapshot {
        fan_pwm: None,
        fan_rpm: None,
        ..KNOWN
    };
    let hashrate = KNOWN.hashrate.to_string();

    assert_eq!(
        Panel::showing(&snapshot),
        Panel::with_lines(["10.0.0.7", "12:34:56 UTC", "", &hashrate])
    );
}

#[test]
fn a_frame_replaces_the_boot_frame_and_the_frame_before_it() {
    let snapshot = Snapshot {
        ipv4: None,
        ..KNOWN
    };
    let mut panel = Panel::blank();
    panel.paint(Oled.boot());
    panel.paint(Oled.backdrop());
    panel.paint(Oled.frame(&KNOWN));

    assert_eq!(panel, Panel::showing(&KNOWN));

    panel.paint(Oled.frame(&snapshot));

    assert_eq!(panel, Panel::showing(&snapshot));
}

#[test]
fn a_line_has_lit_pixels_and_keeps_them_off_its_edges() {
    let panel = Panel::with_lines(["gjpy", "", "", "(|)"]);
    let lit = |x: u32, y: u32| panel.0[(y * SIZE.width + x) as usize];

    assert!((0..SIZE.width).any(|x| (0..SIZE.height).any(|y| lit(x, y))));
    for edge in [
        0,
        FONT.height() - 1,
        SIZE.height - FONT.height(),
        SIZE.height - 1,
    ] {
        assert!((0..SIZE.width).all(|x| !lit(x, edge)), "row {edge}");
    }
}

#[test]
fn the_boot_frame_keeps_the_logo_of_the_brand_off_the_edges_of_the_screen() {
    let mut panel = Panel::blank();
    panel.paint(Oled.boot());
    let lit = |point: Point| panel.0[index(point)];
    let inside = SCREEN.offset(-1);

    assert!(SCREEN.points().any(lit));
    assert!(
        SCREEN
            .points()
            .filter(|point| !inside.contains(*point))
            .all(|point| !lit(point))
    );
}
