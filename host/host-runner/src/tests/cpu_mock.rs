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
use stratum_client::WorkAssignment;

#[must_use]
fn nonce_meets_target(work: &WorkAssignment, nonce: u32) -> bool {
    let header = build_header(work, nonce);
    let hash = sha256d(&header);
    hash_meets_target(&hash, &work.target)
}

fn fixture(target: [u8; 32]) -> WorkAssignment {
    WorkAssignment {
        assignment_id: 1,
        prev_hash: [0; 32],
        merkle_root: [0; 32],
        target,
        version: 0x2000_0000,
        version_mask: 0,
        nbits: 0x1d00_ffff,
        ntime: 0x6044_9522,
    }
}

#[test]
fn hash_meets_max_target_for_any_nonce() {
    let work = fixture([0xFFu8; 32]);
    assert!(nonce_meets_target(&work, 0));
    assert!(nonce_meets_target(&work, 0x1234_5678));
}

#[test]
fn hash_misses_zero_target() {
    let work = fixture([0u8; 32]);
    assert!(!nonce_meets_target(&work, 0));
    assert!(!nonce_meets_target(&work, 1));
}

#[test]
fn build_header_layout_is_canonical() {
    let work = WorkAssignment {
        assignment_id: 0,
        prev_hash: [0xAA; 32],
        merkle_root: [0xBB; 32],
        target: [0; 32],
        version: 0x1234_5678,
        version_mask: 0,
        nbits: 0x9ABC_DEF0,
        ntime: 0x6112_3456,
    };
    let header = build_header(&work, 0xCAFE_BABE);

    // version little-endian
    assert_eq!(&header[0..4], &[0x78, 0x56, 0x34, 0x12]);
    // prev_hash bytes verbatim
    assert_eq!(&header[4..36], &[0xAA; 32]);
    // merkle_root bytes verbatim
    assert_eq!(&header[36..68], &[0xBB; 32]);
    // ntime little-endian
    assert_eq!(&header[68..72], &[0x56, 0x34, 0x12, 0x61]);
    // nbits little-endian
    assert_eq!(&header[72..76], &[0xF0, 0xDE, 0xBC, 0x9A]);
    // nonce little-endian
    assert_eq!(&header[76..80], &[0xBE, 0xBA, 0xFE, 0xCA]);
}

/// The mock on `session`. Its loop never returns, and this wrapper gives
/// the future an output type that `step` can name.
async fn mock_on(session: &'static AsicSession) -> core::convert::Infallible {
    run_asic_cpu(session).await
}

/// Polls the mock once, which runs it up to its next yield.
///
/// The mock never returns, so a test steps it by hand and reads the
/// session between steps.
fn step(mock: core::pin::Pin<&mut impl Future<Output = core::convert::Infallible>>) {
    assert!(embassy_futures::poll_once(mock).is_pending());
}

/// Empties the solution queue of slot 0 and returns what it held.
fn drain(session: &AsicSession) -> Vec<Solution> {
    let pool = session.pool_handle(0);
    core::iter::from_fn(|| pool.try_take_solution()).collect()
}

#[test]
fn mock_submits_no_solution_before_work_is_published() {
    static SESSION: AsicSession = AsicSession::new();
    let mut mock = core::pin::pin!(mock_on(&SESSION));

    step(mock.as_mut());
    step(mock.as_mut());

    assert!(drain(&SESSION).is_empty());
}

#[test]
fn mock_submits_the_nonces_that_meet_the_target_with_the_work_identity() {
    static SESSION: AsicSession = AsicSession::new();
    let mut mock = core::pin::pin!(mock_on(&SESSION));
    let work = fixture([0xFFu8; 32]);
    SESSION.pool_handle(0).publish_work(work);

    step(mock.as_mut());

    // Every nonce wins against the most permissive target, and the
    // queue keeps the first ones the chunk produced.
    let solutions = drain(&SESSION);
    assert_eq!(solutions.len(), stratum_client::SOLUTION_QUEUE_DEPTH);
    for (expected_nonce, solution) in (0u32..).zip(&solutions) {
        assert_eq!(solution.nonce, expected_nonce);
        assert_eq!(solution.assignment_id, work.assignment_id);
        assert_eq!(solution.ntime, work.ntime);
        assert_eq!(solution.version_bits, 0);
    }
}

#[test]
fn mock_submits_nothing_for_a_target_no_hash_meets() {
    static SESSION: AsicSession = AsicSession::new();
    let mut mock = core::pin::pin!(mock_on(&SESSION));
    SESSION.pool_handle(0).publish_work(fixture([0u8; 32]));

    step(mock.as_mut());
    step(mock.as_mut());

    assert!(drain(&SESSION).is_empty());
}

#[test]
fn mock_continues_the_nonce_range_in_the_next_chunk_of_the_same_work() {
    static SESSION: AsicSession = AsicSession::new();
    let mut mock = core::pin::pin!(mock_on(&SESSION));
    SESSION.pool_handle(0).publish_work(fixture([0xFFu8; 32]));
    step(mock.as_mut());
    drain(&SESSION);

    step(mock.as_mut());

    let solutions = drain(&SESSION);
    assert_eq!(solutions.first().map(|s| s.nonce), Some(HASHES_PER_CHUNK));
}

#[test]
fn mock_restarts_from_nonce_zero_when_new_work_arrives() {
    static SESSION: AsicSession = AsicSession::new();
    let mut mock = core::pin::pin!(mock_on(&SESSION));
    SESSION.pool_handle(0).publish_work(fixture([0xFFu8; 32]));
    step(mock.as_mut());
    drain(&SESSION);

    let fresh = WorkAssignment {
        assignment_id: 2,
        ..fixture([0xFFu8; 32])
    };
    SESSION.pool_handle(0).publish_work(fresh);
    step(mock.as_mut());

    let solutions = drain(&SESSION);
    let first = solutions.first().expect("the new work yields solutions");
    assert_eq!(first.assignment_id, 2);
    assert_eq!(first.nonce, 0);
}
