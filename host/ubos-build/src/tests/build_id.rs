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

//! Tests of the directives that stamp a build id.

use super::directives;

// The commit is 12 characters and the stamp is 12 digits, and the id
// is built from the two with the dirty marker between them.
#[test]
fn parts_and_id_agree() {
    let [commit, stamp, id] = directives("0123456789ab", true, "261127101500");
    assert_eq!(commit, "cargo:rustc-env=BUILD_COMMIT=0123456789ab");
    assert_eq!(stamp, "cargo:rustc-env=BUILD_STAMP=261127101500");
    assert_eq!(
        id,
        "cargo:rustc-env=BUILD_ID=0123456789ab-dirty-261127101500"
    );
    let [_, _, clean] = directives("0123456789ab", false, "261127101500");
    assert_eq!(clean, "cargo:rustc-env=BUILD_ID=0123456789ab-261127101500");
}
