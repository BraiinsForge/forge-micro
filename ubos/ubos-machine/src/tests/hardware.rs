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

use crate::hardware::{Hashboard, Identity, Text};

#[test]
fn single_hashboard_holds_one_slot_for_the_one_chain() {
    let serial: Text = "SERIAL0".try_into().expect("BUG: fits in Text");
    assert_eq!(
        Identity::single_hashboard(Some(serial.clone()))
            .hashboards
            .as_slice(),
        &[Some(Hashboard {
            serial,
            geometry: None,
            eeprom: heapless::Vec::new(),
        })]
    );
    assert_eq!(
        Identity::single_hashboard(None).hashboards.as_slice(),
        &[None]
    );
}
