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

//! Tests for the cause argument: its words, its number in a record and
//! its place in the catalog.

use crate::{Arg, ArgWidth, Cause};

crate::cause! {
    enum Reason { Verify = "verify", Image = "image", Hardware = "hardware" }
}

#[allow(dead_code)]
mod emitter {
    use super::Reason;

    crate::events! {
        update_failed(reason: Reason, step: u8) error = "Update failed: {} at {}",
    }
}

#[test]
fn a_cause_numbers_its_words_in_declaration_order() {
    assert_eq!(Reason::WORDS, ["verify", "image", "hardware"]);
    assert_eq!(Reason::Verify.code(), 0);
    assert_eq!(Reason::Hardware.code(), 2);
    assert_eq!(Reason::Image.word(), "image");
}

#[test]
fn the_catalog_serves_the_words_of_a_cause() {
    let def = crate::catalog()
        .iter()
        .find(|def| def.fmt == "Update failed: {} at {}")
        .expect("BUG: the catalog holds the event of `emitter`");
    assert_eq!(def.args, [ArgWidth::Cause(Reason::WORDS), ArgWidth::U8]);
}

#[test]
fn the_record_stores_a_cause_as_one_byte() {
    assert_eq!(crate::__arg_value!(Reason, Reason::Image), Arg::U8(1));
}

#[test]
fn the_words_count_against_the_catalog_budget() {
    assert_eq!(crate::cause_json_len(&[ArgWidth::U8]), 0);
    // The frame, then each word with two quotes and a comma.
    assert_eq!(
        crate::cause_json_len(&[ArgWidth::Cause(&["ab", "c"])]),
        12 + 5 + 4
    );
}

#[test]
fn words_with_an_escape_or_no_text_are_refused() {
    assert!(crate::words_valid(&["a", "b_2"]));
    assert!(!crate::words_valid(&[]));
    assert!(!crate::words_valid(&[""]));
    assert!(!crate::words_valid(&["a\"b"]));
    assert!(!crate::words_valid(&["Upper"]));
}
