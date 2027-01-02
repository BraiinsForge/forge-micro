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
fn a_protocol_names_the_scheme_of_its_url() {
    assert_eq!(ProtocolKind::Sv1 { password: None }.scheme(), "stratum+tcp");
    assert_eq!(
        ProtocolKind::Sv2 { pool_pubkey: None }.scheme(),
        "stratum2+tcp"
    );
}

fn sv1_entry() -> PoolEntry {
    PoolEntry {
        host: heapless::String::try_from("pool.example.com").expect("a host that fits"),
        port: 3333,
        user: heapless::String::try_from("worker").expect("a user that fits"),
        protocol: ProtocolKind::Sv1 { password: None },
        weight: 1,
    }
}

#[test]
fn a_new_weight_keeps_the_session() {
    let entry = sv1_entry();
    let heavier = PoolEntry {
        weight: 2,
        ..entry.clone()
    };

    assert!(entry.same_session(&entry.clone()));
    assert!(entry.same_session(&heavier));
}

#[test]
fn a_change_to_the_connection_ends_the_session() {
    let entry = sv1_entry();
    let changed = [
        PoolEntry {
            host: heapless::String::try_from("other.example.com").expect("a host that fits"),
            ..entry.clone()
        },
        PoolEntry {
            port: 3334,
            ..entry.clone()
        },
        PoolEntry {
            user: heapless::String::try_from("other").expect("a user that fits"),
            ..entry.clone()
        },
        PoolEntry {
            protocol: ProtocolKind::Sv1 {
                password: Some(heapless::String::try_from("x").expect("a password that fits")),
            },
            ..entry.clone()
        },
        PoolEntry {
            protocol: ProtocolKind::Sv2 { pool_pubkey: None },
            ..entry.clone()
        },
    ];

    for other in &changed {
        assert!(!entry.same_session(other), "{other:?}");
    }
}
