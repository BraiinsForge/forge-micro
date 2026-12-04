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

use super::{
    LostCause, Outages, RECONNECT_DELAY, RefusalCause, SESSION_REJECTED_DELAY, SessionEnd,
};
use crate::connector::{ConnectError, SessionError};

const CONNECT_FAILED: u32 = const_fnv1a("pool_connect_failed");
const LIST_EMPTY: u32 = const_fnv1a("pool_list_empty");
const DISCONNECTED: u32 = const_fnv1a("pool_disconnected");
const REFUSED: u32 = const_fnv1a("pool_session_refused");

/// The number the operator reads for the first pool.
const POOL: u8 = 1;

#[test]
fn a_refusal_ends_a_session_as_rejected_and_waits_long() {
    let refused = Error::SessionRejected(SessionRejection::AuthorizeRefused);
    let end = SessionEnd::of(&Err(SessionError::Session(refused)));
    assert_eq!(end, SessionEnd::Rejected(RefusalCause::Authorize));
    assert_eq!(end.retry_delay(), SESSION_REJECTED_DELAY);
}

// The rejection split lives twice, in `is_rejection` and in the end of a
// result, and the retry delay of a caller follows the first.
#[test]
fn the_end_of_a_result_agrees_with_is_rejection() {
    let mut errors = std::vec![SessionError::Connect(ConnectError::Dns)];
    errors.extend(
        [
            Error::Transport,
            Error::Busy,
            Error::BufferTooSmall,
            Error::Decode,
            Error::SessionRejected(SessionRejection::SubscribeRefused),
            Error::AuthFailed,
            Error::UnknownJobId,
            Error::NotImplemented,
            Error::Adapter,
        ]
        .map(SessionError::Session),
    );
    for error in errors {
        let rejected = error.is_rejection();
        let end = SessionEnd::of(&Err(error));
        assert_eq!(matches!(end, SessionEnd::Rejected(_)), rejected, "{end:?}");
    }
}

#[test]
fn every_other_result_ends_a_session_as_lost_with_its_cause() {
    for (result, cause) in [
        (Ok(()), LostCause::Closed),
        (
            Err(SessionError::Connect(ConnectError::Dns)),
            LostCause::Dns,
        ),
        (
            Err(SessionError::Connect(ConnectError::Tcp)),
            LostCause::Connect,
        ),
        (
            Err(SessionError::Session(Error::Transport)),
            LostCause::Transport,
        ),
        (
            Err(SessionError::Session(Error::Decode)),
            LostCause::Protocol,
        ),
    ] {
        let end = SessionEnd::of(&result);
        assert_eq!(end, SessionEnd::Lost(cause));
        assert_eq!(end.retry_delay(), RECONNECT_DELAY);
    }
}

#[test]
fn a_refusal_ends_a_session_with_the_cause_of_the_refusal() {
    for (error, cause) in [
        (Error::AuthFailed, RefusalCause::PoolKey),
        (
            Error::SessionRejected(SessionRejection::SubscribeRefused),
            RefusalCause::Subscribe,
        ),
        (
            Error::SessionRejected(SessionRejection::SetupConnectionError),
            RefusalCause::SetupConnection,
        ),
        (
            Error::SessionRejected(SessionRejection::OpenMiningChannelError),
            RefusalCause::OpenChannel,
        ),
        (
            Error::SessionRejected(SessionRejection::ExtranonceTooLarge),
            RefusalCause::Extranonce,
        ),
        (
            Error::SessionRejected(SessionRejection::VersionRollingRefused),
            RefusalCause::VersionRolling,
        ),
    ] {
        let end = SessionEnd::of(&Err(SessionError::Session(error)));
        assert_eq!(end, SessionEnd::Rejected(cause));
    }
}

// Each test installs the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn a_pool_that_never_connects_records_one_event() {
        test_util::install();
        let mut outages = Outages::default();
        for _ in 0..3 {
            outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        }
        assert_eq!(test_util::codes_after(0), [CONNECT_FAILED]);
    }

    #[test]
    fn a_refused_login_records_its_own_event() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Rejected(RefusalCause::Authorize));
        outages.record(POOL, &"a", SessionEnd::Rejected(RefusalCause::Authorize));
        assert_eq!(test_util::codes_after(0), [REFUSED]);
    }

    // The operator sees which part of the login the pool refused.
    #[test]
    fn a_wrong_pool_user_records_the_cause_authorize() {
        test_util::install();
        let mut outages = Outages::default();
        let refused = Error::SessionRejected(SessionRejection::AuthorizeRefused);
        let end = SessionEnd::of(&Err(SessionError::Session(refused)));
        outages.record(POOL, &"a", end);
        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, REFUSED);
        assert_eq!(
            records[0].args[..2],
            [POOL, RefusalCause::Authorize as u8]
        );
    }

    // The two ends ask the operator for different actions, so a pool that
    // goes dark after it refused the login is told again.
    #[test]
    fn a_change_of_the_end_records_again() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Rejected(RefusalCause::Authorize));
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        assert_eq!(test_util::codes_after(0), [REFUSED, CONNECT_FAILED]);
    }

    #[test]
    fn a_new_entry_records_again() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        outages.record(POOL, &"b", SessionEnd::Lost(LostCause::Dns));
        assert_eq!(test_util::codes_after(0), [CONNECT_FAILED, CONNECT_FAILED]);
    }

    // A resolver that fails on one attempt and answers on the next gives
    // a dead pool a new cause each time, which must not fill the ring.
    #[test]
    fn a_change_of_the_cause_records_nothing() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Connect));
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Transport));
        assert_eq!(test_util::codes_after(0), [CONNECT_FAILED]);
    }

    #[test]
    fn a_session_cut_short_records_disconnected_and_its_next_end() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        outages.record_cut_short(POOL);
        outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Dns));
        assert_eq!(
            test_util::codes_after(0),
            [CONNECT_FAILED, DISCONNECTED, CONNECT_FAILED]
        );
        let records = test_util::records_after(0);
        assert_eq!(records[1].args[..2], [POOL, LostCause::Config as u8]);
    }

    // The hold of the session loop limits how often a pool is told as
    // connected, so each end of such a session records.
    #[test]
    fn a_session_told_as_connected_records_disconnected_then_one_failure() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record_served(POOL, &"a", SessionEnd::Lost(LostCause::Transport));
        outages.record_served(POOL, &"a", SessionEnd::Lost(LostCause::Transport));
        for _ in 0..3 {
            outages.record(POOL, &"a", SessionEnd::Lost(LostCause::Transport));
        }
        assert_eq!(
            test_util::codes_after(0),
            [DISCONNECTED, DISCONNECTED, CONNECT_FAILED]
        );
    }

    #[test]
    fn a_refusal_after_a_served_job_records_as_a_refusal() {
        test_util::install();
        let mut outages = Outages::default();
        outages.record_served(POOL, &"a", SessionEnd::Rejected(RefusalCause::Authorize));
        assert_eq!(test_util::codes_after(0), [REFUSED]);
    }

    // A config change that keeps the list empty must not fill the ring.
    #[test]
    fn an_empty_list_records_once_until_an_entry_comes() {
        test_util::install();
        let mut outages = Outages::<&str>::default();
        outages.list_empty();
        outages.list_empty();
        outages.list_filled();
        outages.list_empty();
        assert_eq!(test_util::codes_after(0), [LIST_EMPTY, LIST_EMPTY]);
    }
}
