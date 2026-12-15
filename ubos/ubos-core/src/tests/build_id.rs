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
fn an_image_that_nothing_stamped_reports_the_fixed_text() {
    assert_eq!(build_id().as_str(), UNSTAMPED);
}

#[test]
fn the_text_ends_at_the_first_nul() {
    assert_eq!(
        text(&padded("2026.12.rc.1.261210143015.9b41c07")),
        "2026.12.rc.1.261210143015.9b41c07"
    );
}

#[test]
fn a_text_as_long_as_the_symbol_needs_no_nul() {
    let symbol = [b'v'; BUILD_ID_LEN];

    assert_eq!(text(&symbol).len(), BUILD_ID_LEN);
}

#[test]
fn bytes_that_are_not_text_report_the_invalid_text() {
    let mut symbol = padded(UNSTAMPED);
    symbol[0] = 0xff;

    assert_eq!(text(&symbol), INVALID);
}

#[test]
fn a_build_after_a_tag_splits_into_its_parts() {
    let id = BuildId::new("2026.12.rc.1.261210143015.9b41c07");

    assert_eq!(id.release(), "2026.12.rc.1");
    assert_eq!(id.built(), Some("261210143015"));
    assert_eq!(id.commit(), Some("9b41c07"));
}

#[test]
fn a_build_after_a_dev_tag_keeps_the_dev_tag_as_its_release() {
    let id = BuildId::new("2027.01.dev.1.261218090000.0f3c2d1");

    assert_eq!(id.release(), "2027.01.dev.1");
    assert_eq!(id.built(), Some("261218090000"));
    assert_eq!(id.commit(), Some("0f3c2d1"));
}

#[test]
fn the_dirty_marker_stays_with_the_commit() {
    let id = BuildId::new("2026.12.1.261218090000.0f3c2d1.dirty");

    assert_eq!(id.release(), "2026.12.1");
    assert_eq!(id.built(), Some("261218090000"));
    assert_eq!(id.commit(), Some("0f3c2d1.dirty"));
}

#[test]
fn a_release_tag_is_the_release_alone() {
    let id = BuildId::new("2026.12");

    assert_eq!(id.release(), "2026.12");
    assert_eq!(id.built(), None);
    assert_eq!(id.commit(), None);
}

#[test]
fn an_id_of_another_form_stands_whole_in_the_release() {
    let id = BuildId::new(UNSTAMPED);

    assert_eq!(id.release(), UNSTAMPED);
    assert_eq!(id.built(), None);
    assert_eq!(id.commit(), None);
}

#[test]
fn the_whole_id_is_the_text_of_the_symbol() {
    let id = "2026.12.rc.1.261210143015.9b41c07.dirty";

    assert_eq!(BuildId::new(id).as_str(), id);
}
