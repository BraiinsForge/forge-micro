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

#[test]
fn parse_valid_response() {
    let mut packet = [0u8; 48];
    // NTP seconds for 2025-01-01 00:00:00 UTC = 3_944_764_800.
    let ntp_secs: u32 = 3_944_764_800;
    packet[40..44].copy_from_slice(&ntp_secs.to_be_bytes());
    let unix = parse_timestamp_secs(&packet);
    assert_eq!(unix, Some(u64::from(ntp_secs) - NTP_TO_UNIX_OFFSET));
}

#[test]
fn parse_short_response() {
    assert_eq!(parse_timestamp_secs(&[0u8; 47]), None);
}

#[test]
fn parse_empty_response() {
    assert_eq!(parse_timestamp_secs(&[]), None);
}

#[test]
fn parse_ntp_seconds_before_unix_epoch() {
    let mut packet = [0u8; 48];
    let ntp_secs: u32 = 1_000_000;
    packet[40..44].copy_from_slice(&ntp_secs.to_be_bytes());
    assert_eq!(parse_timestamp_secs(&packet), None);
}

#[test]
fn the_first_sync_of_a_boot_is_news() {
    assert!(sync_is_news(None, 1_700_000_000));
}

#[test]
fn a_sync_within_the_jump_limit_is_no_news() {
    assert!(!sync_is_news(
        Some(1_700_000_000),
        1_700_000_000 + OFFSET_JUMP_SECS
    ));
    assert!(!sync_is_news(
        Some(1_700_000_000),
        1_700_000_000 - OFFSET_JUMP_SECS
    ));
}

#[test]
fn a_jump_of_the_clock_is_news_in_both_directions() {
    assert!(sync_is_news(
        Some(1_700_000_000),
        1_700_000_000 + OFFSET_JUMP_SECS + 1
    ));
    assert!(sync_is_news(
        Some(1_700_000_000),
        1_700_000_000 - OFFSET_JUMP_SECS - 1
    ));
}

#[test]
fn format_midnight() {
    assert_eq!(format_utc_time(0).as_str(), "00:00:00 UTC");
}

#[test]
fn format_end_of_day() {
    assert_eq!(format_utc_time(86_399).as_str(), "23:59:59 UTC");
}

#[test]
fn format_midday() {
    // 45_045 seconds is 12:30:45.
    assert_eq!(format_utc_time(45_045).as_str(), "12:30:45 UTC");
}

#[test]
fn format_wraps_past_midnight() {
    // One full day + 3661 seconds = 01:01:01.
    assert_eq!(
        format_utc_time(SECONDS_PER_DAY + 3661).as_str(),
        "01:01:01 UTC"
    );
}
