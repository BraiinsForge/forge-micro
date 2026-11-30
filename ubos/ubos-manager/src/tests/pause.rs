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

//! Unit tests for the `PauseReasons` bitmap.

use super::message::Message;
use super::pause::{Edge, PauseReason, PauseReasons};

#[test]
fn default_is_empty() {
    let reasons = PauseReasons::default();
    assert!(reasons.is_empty());
    assert!(!reasons.contains(PauseReason::OtaUpdate));
}

#[test]
fn assert_sets_bit() {
    let reasons = PauseReasons::default().assert(PauseReason::BrokenFan);
    assert!(!reasons.is_empty());
    assert!(reasons.contains(PauseReason::BrokenFan));
    assert!(!reasons.contains(PauseReason::OtaUpdate));
}

#[test]
fn assert_is_idempotent() {
    let once = PauseReasons::default().assert(PauseReason::UserRequest);
    let twice = once.assert(PauseReason::UserRequest);
    assert_eq!(once, twice);
}

#[test]
fn clear_unsets_bit() {
    let reasons = PauseReasons::default()
        .assert(PauseReason::BrokenFan)
        .clear(PauseReason::BrokenFan);
    assert!(reasons.is_empty());
}

#[test]
fn clear_unset_bit_is_noop() {
    let reasons = PauseReasons::default().clear(PauseReason::TunerFault);
    assert!(reasons.is_empty());
}

#[test]
fn multiple_reasons_coexist() {
    let reasons = PauseReasons::default()
        .assert(PauseReason::OtaUpdate)
        .assert(PauseReason::BrokenFan);
    assert!(reasons.contains(PauseReason::OtaUpdate));
    assert!(reasons.contains(PauseReason::BrokenFan));
    assert!(!reasons.is_empty());
}

#[test]
fn clear_one_leaves_others_set() {
    let reasons = PauseReasons::default()
        .assert(PauseReason::OtaUpdate)
        .assert(PauseReason::BrokenFan)
        .clear(PauseReason::BrokenFan);
    assert!(reasons.contains(PauseReason::OtaUpdate));
    assert!(!reasons.contains(PauseReason::BrokenFan));
    assert!(!reasons.is_empty());
}

#[test]
fn empty_edge_after_clearing_last_bit() {
    let asserted = PauseReasons::default().assert(PauseReason::TunerFault);
    assert!(!asserted.is_empty());
    let cleared = asserted.clear(PauseReason::TunerFault);
    assert!(cleared.is_empty());
}

#[test]
fn all_variants_occupy_distinct_bits() {
    let all = PauseReasons::default()
        .assert(PauseReason::OtaUpdate)
        .assert(PauseReason::BrokenFan)
        .assert(PauseReason::UserRequest)
        .assert(PauseReason::TunerFault);
    assert!(all.contains(PauseReason::OtaUpdate));
    assert!(all.contains(PauseReason::BrokenFan));
    assert!(all.contains(PauseReason::UserRequest));
    assert!(all.contains(PauseReason::TunerFault));
}

#[test]
fn dominant_returns_none_when_empty() {
    assert_eq!(PauseReasons::default().dominant(), None);
}

#[test]
fn dominant_returns_single_active_reason() {
    let reasons = PauseReasons::default().assert(PauseReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(PauseReason::UserRequest));
}

#[test]
fn dominant_prefers_broken_fan_over_all() {
    let reasons = PauseReasons::default()
        .assert(PauseReason::BrokenFan)
        .assert(PauseReason::TunerFault)
        .assert(PauseReason::OtaUpdate)
        .assert(PauseReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(PauseReason::BrokenFan));
}

#[test]
fn dominant_priority_order_below_broken_fan() {
    let reasons = PauseReasons::default()
        .assert(PauseReason::BrokenFan)
        .assert(PauseReason::TunerFault)
        .assert(PauseReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(PauseReason::BrokenFan));

    let reasons = PauseReasons::default()
        .assert(PauseReason::TunerFault)
        .assert(PauseReason::OtaUpdate)
        .assert(PauseReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(PauseReason::TunerFault));

    let reasons = PauseReasons::default().assert(PauseReason::UserRequest);
    assert_eq!(reasons.dominant(), Some(PauseReason::UserRequest));
}

/// Every reason, most severe first. Written out here so that the test
/// does not read the rank from the code it checks.
const BY_SEVERITY: [PauseReason; 4] = [
    PauseReason::BrokenFan,
    PauseReason::TunerFault,
    PauseReason::OtaUpdate,
    PauseReason::UserRequest,
];

#[test]
fn of_two_active_reasons_the_dominant_one_is_the_more_severe() {
    for (rank, &first) in BY_SEVERITY.iter().enumerate() {
        for &second in &BY_SEVERITY[rank + 1..] {
            let both = PauseReasons::default().assert(first).assert(second);
            assert_eq!(
                both.dominant(),
                Some(first),
                "{first:?} must outrank {second:?}"
            );
        }
    }
}

#[test]
fn a_user_resume_lifts_only_the_users_own_pause() {
    let reasons = PauseReasons::default()
        .apply(Message::Stop)
        .apply(Message::BrokenFan)
        .apply(Message::Start);
    assert!(!reasons.contains(PauseReason::UserRequest));
    assert!(reasons.contains(PauseReason::BrokenFan));
    assert!(!reasons.is_empty());
}

/// The mask after `messages`, applied in order to an empty one.
fn after(messages: &[Message]) -> PauseReasons {
    messages
        .iter()
        .fold(PauseReasons::default(), |reasons, &message| {
            reasons.apply(message)
        })
}

#[test]
fn the_first_reason_halts_and_names_itself() {
    let cases = [
        (Message::BrokenFan, PauseReason::BrokenFan),
        (Message::TunerFault, PauseReason::TunerFault),
        (Message::OtaBegin, PauseReason::OtaUpdate),
        (Message::Stop, PauseReason::UserRequest),
    ];
    for (message, reason) in cases {
        let (reasons, edge) = PauseReasons::default().step(message);
        assert_eq!(edge, Edge::Halt(reason), "{message:?}");
        assert!(reasons.contains(reason), "{message:?}");
    }
}

#[test]
fn a_second_reason_does_not_halt_again() {
    let (reasons, edge) = after(&[Message::Stop]).step(Message::BrokenFan);
    assert_eq!(edge, Edge::Hold);
    assert!(reasons.contains(PauseReason::BrokenFan));
}

#[test]
fn a_repeated_reason_does_not_halt_again() {
    let (_, edge) = after(&[Message::BrokenFan]).step(Message::BrokenFan);
    assert_eq!(edge, Edge::Hold);
}

#[test]
fn mining_resumes_only_when_the_last_reason_clears() {
    let halted = after(&[Message::TunerFault, Message::BrokenFan]);
    let (one_left, edge) = halted.step(Message::FanRestored);
    assert_eq!(edge, Edge::Hold);
    let (none_left, edge) = one_left.step(Message::TunerRecovered);
    assert_eq!(edge, Edge::Resume);
    assert!(none_left.is_empty());
}

#[test]
fn a_start_with_nothing_paused_wakes_a_parked_miner() {
    let (reasons, edge) = PauseReasons::default().step(Message::Start);
    assert_eq!(edge, Edge::Wake);
    assert!(reasons.is_empty());
}

#[test]
fn a_start_that_ends_the_user_pause_resumes() {
    let (_, edge) = after(&[Message::Stop]).step(Message::Start);
    assert_eq!(edge, Edge::Resume);
}

#[test]
fn a_start_under_another_halt_leaves_mining_halted() {
    let (reasons, edge) = after(&[Message::BrokenFan]).step(Message::Start);
    assert_eq!(edge, Edge::Hold);
    assert!(!reasons.is_empty());
}

#[test]
fn a_clearing_message_with_nothing_paused_changes_nothing() {
    let clearing = [
        Message::FanRestored,
        Message::TunerRecovered,
        Message::OtaEnd,
    ];
    for message in clearing {
        let (reasons, edge) = PauseReasons::default().step(message);
        assert_eq!(edge, Edge::Hold, "{message:?}");
        assert!(reasons.is_empty(), "{message:?}");
    }
}
