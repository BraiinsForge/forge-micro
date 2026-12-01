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
use rusty_fork::rusty_fork_test;

rusty_fork_test! {
    #[test]
    fn a_lost_address_leaves_the_published_state() {
        let (publisher, net) = Handle::take();
        publisher.set_mac([2, 0, 0, 0, 0, 1]);
        publisher.set_ipv4(Ipv4Address::new(192, 168, 1, 20));

        publisher.clear_ipv4();

        assert_eq!(
            net.current(),
            Some(NetState {
                ipv4: None,
                mac: Some([2, 0, 0, 0, 0, 1]),
                ntp_offset: None,
            })
        );
    }

    #[test]
    fn a_clear_with_no_address_publishes_nothing() {
        let (publisher, net) = Handle::take();

        publisher.clear_ipv4();

        assert_eq!(net.current(), None);
    }
}
