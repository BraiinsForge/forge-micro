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

//! Unit tests for the `StopReasons` bitmap.

use super::{Edge, StopReason, StopReasons};
use crate::message::Message;

#[test]
fn default_is_empty() {
    let reasons = StopReasons::default();
    assert!(reasons.is_empty());
    assert!(!reasons.contains(StopReason::OtaUpdate));
}

#[test]
fn assert_sets_bit() {
    let reasons = StopReasons::default().assert(StopReason::UserRequest);
    assert!(!reasons.is_empty());
    assert!(reasons.contains(StopReason::UserRequest));
    assert!(!reasons.contains(StopReason::OtaUpdate));
}

#[test]
fn assert_is_idempotent() {
    let once = StopReasons::default().assert(StopReason::UserRequest);
    let twice = once.assert(StopReason::UserRequest);
    assert_eq!(once, twice);
}

#[test]
fn clear_unsets_bit() {
    let reasons = StopReasons::default()
        .assert(StopReason::UserRequest)
        .clear(StopReason::UserRequest);
    assert!(reasons.is_empty());
}

#[test]
fn clear_unset_bit_is_noop() {
    let reasons = StopReasons::default().clear(StopReason::OtaUpdate);
    assert!(reasons.is_empty());
}

#[test]
fn multiple_reasons_coexist() {
    let reasons = StopReasons::default()
        .assert(StopReason::OtaUpdate)
        .assert(StopReason::UserRequest);
    assert!(reasons.contains(StopReason::OtaUpdate));
    assert!(reasons.contains(StopReason::UserRequest));
    assert!(!reasons.is_empty());
}

#[test]
fn clear_one_leaves_others_set() {
    let reasons = StopReasons::default()
        .assert(StopReason::OtaUpdate)
        .assert(StopReason::UserRequest)
        .clear(StopReason::UserRequest);
    assert!(reasons.contains(StopReason::OtaUpdate));
    assert!(!reasons.contains(StopReason::UserRequest));
    assert!(!reasons.is_empty());
}

#[test]
fn empty_edge_after_clearing_last_bit() {
    let asserted = StopReasons::default().assert(StopReason::OtaUpdate);
    assert!(!asserted.is_empty());
    let cleared = asserted.clear(StopReason::OtaUpdate);
    assert!(cleared.is_empty());
}

#[test]
fn dominant_returns_none_when_empty() {
    assert_eq!(StopReasons::default().dominant(), None);
}

#[test]
fn dominant_returns_single_active_reason() {
    let reasons = StopReasons::default().assert(StopReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(StopReason::UserRequest));
}

/// Every reason, most severe first. Written out here so that the test
/// does not read the rank from the code it checks.
const BY_SEVERITY: [StopReason; 2] = [StopReason::OtaUpdate, StopReason::UserRequest];

#[test]
fn of_two_active_reasons_the_dominant_one_is_the_more_severe() {
    for (rank, &first) in BY_SEVERITY.iter().enumerate() {
        for &second in &BY_SEVERITY[rank + 1..] {
            let both = StopReasons::default().assert(first).assert(second);
            assert_eq!(
                both.dominant(),
                Some(first),
                "{first:?} must outrank {second:?}"
            );
        }
    }
}

/// The mask after `messages`, applied in order to an empty one.
fn after(messages: &[Message]) -> StopReasons {
    messages
        .iter()
        .fold(StopReasons::default(), |reasons, &message| {
            reasons.apply(message)
        })
}

#[test]
fn the_first_reason_stops_and_names_itself() {
    let cases = [
        (Message::OtaBegin, StopReason::OtaUpdate),
        (Message::Stop, StopReason::UserRequest),
    ];
    for (message, reason) in cases {
        let (reasons, edge) = StopReasons::default().step(message);
        assert_eq!(edge, Edge::Stop(reason), "{message:?}");
        assert!(reasons.contains(reason), "{message:?}");
    }
}

#[test]
fn a_second_reason_does_not_stop_again() {
    let (reasons, edge) = after(&[Message::Stop]).step(Message::OtaBegin);
    assert_eq!(edge, Edge::Added(StopReason::OtaUpdate));
    assert!(reasons.contains(StopReason::OtaUpdate));
}

#[test]
fn a_repeated_reason_does_not_stop_again() {
    let (_, edge) = after(&[Message::Stop]).step(Message::Stop);
    assert_eq!(edge, Edge::Hold);
}

#[test]
fn mining_starts_only_when_the_last_reason_clears() {
    let stopped = after(&[Message::Stop, Message::OtaBegin]);
    let (one_left, edge) = stopped.step(Message::OtaEnd);
    assert_eq!(edge, Edge::Cleared(StopReason::OtaUpdate));
    let (none_left, edge) = one_left.step(Message::Start);
    assert_eq!(edge, Edge::Start);
    assert!(none_left.is_empty());
}

#[test]
fn a_clearing_message_for_a_reason_that_is_not_held_changes_nothing() {
    let (reasons, edge) = after(&[Message::Stop]).step(Message::OtaEnd);
    assert_eq!(edge, Edge::Hold);
    assert_eq!(reasons, after(&[Message::Stop]));
}

#[test]
fn a_start_with_nothing_stopped_wakes_a_parked_miner() {
    let (reasons, edge) = StopReasons::default().step(Message::Start);
    assert_eq!(edge, Edge::Wake);
    assert!(reasons.is_empty());
}

#[test]
fn a_start_that_ends_the_user_stop_starts() {
    let (_, edge) = after(&[Message::Stop]).step(Message::Start);
    assert_eq!(edge, Edge::Start);
}

#[test]
fn a_start_under_another_stop_leaves_mining_stopped() {
    let (reasons, edge) = after(&[Message::Stop, Message::OtaBegin]).step(Message::Start);
    assert_eq!(edge, Edge::Cleared(StopReason::UserRequest));
    assert_eq!(reasons, after(&[Message::OtaBegin]));
}

#[test]
fn an_update_end_with_nothing_stopped_changes_nothing() {
    let (reasons, edge) = StopReasons::default().step(Message::OtaEnd);
    assert_eq!(edge, Edge::Hold);
    assert!(reasons.is_empty());
}
