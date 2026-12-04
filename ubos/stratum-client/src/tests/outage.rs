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

//! Tests for the session end of a result and for the events that
//! `Outages` records for a slot.

use mining_protocol::{Error, SessionRejection};
use rusty_fork::rusty_fork_test;
use ubos_events::{const_fnv1a, test_util};

use super::{Outages, RECONNECT_DELAY, SESSION_REJECTED_DELAY, SessionEnd};
use crate::connector::{ConnectError, SessionError};

const UNREACHABLE: u32 = const_fnv1a("pool_unreachable");
const REJECTED: u32 = const_fnv1a("pool_rejected");

/// The number the operator reads for the first pool.
const POOL: u8 = 1;

#[test]
fn a_refusal_ends_a_session_as_rejected() {
    let refused = Error::SessionRejected(SessionRejection::AuthorizeRefused);
    let end = SessionEnd::of(&Err(SessionError::Session(refused)));
    assert_eq!(end, SessionEnd::Rejected);
    assert_eq!(end.retry_delay(), SESSION_REJECTED_DELAY);
}

#[test]
fn every_other_result_ends_a_session_as_lost() {
    for result in [
        Ok(()),
        Err(SessionError::Connect(ConnectError::Tcp)),
        Err(SessionError::Session(Error::Transport)),
    ] {
        let end = SessionEnd::of(&result);
        assert_eq!(end, SessionEnd::Lost);
        assert_eq!(end.retry_delay(), RECONNECT_DELAY);
    }
}

// Each test installs the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn a_pool_that_never_connects_records_one_event() {
        test_util::install();
        let mut outages = Outages::default();
        for _ in 0..3 {
            outages.record(POOL, &"a", SessionEnd::Lost);
        }
        assert_eq!(test_util::codes_after(0), [UNREACHABLE]);
    }

    #[test]
    fn a_refused_login_records_its_own_event() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Rejected);
        outages.record(POOL, &"a", SessionEnd::Rejected);
        assert_eq!(test_util::codes_after(0), [REJECTED]);
    }

    // The two ends ask the operator for different actions, so a pool that
    // goes dark after it refused the login is told again.
    #[test]
    fn a_change_of_the_end_records_again() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Rejected);
        outages.record(POOL, &"a", SessionEnd::Lost);
        assert_eq!(test_util::codes_after(0), [REJECTED, UNREACHABLE]);
    }

    #[test]
    fn a_new_entry_records_again() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Lost);
        outages.record(POOL, &"b", SessionEnd::Lost);
        assert_eq!(test_util::codes_after(0), [UNREACHABLE, UNREACHABLE]);
    }

    #[test]
    fn a_session_that_served_a_job_records_its_end_again() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Lost);
        outages.served();
        outages.record(POOL, &"a", SessionEnd::Lost);
        assert_eq!(test_util::codes_after(0), [UNREACHABLE, UNREACHABLE]);
    }
}
