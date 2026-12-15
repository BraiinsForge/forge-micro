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

//! Tests of work publication, session teardown and outbound arbitration.

use super::*;
use crate::tests_doubles::BlockOnMock as _;
use embassy_time::{Duration, Instant};
use rusty_fork::rusty_fork_test;

use crate::asic_session::AsicSession;
use crate::extension::{NoExtension, SessionExtension};
use crate::state::StratumState;
use crate::tests_doubles::{FailingClient, NullTransport};
use mining_protocol::{ExtensionFrame, JobId, LazyMerkle, MiningClientVisitor, MiningJob};

const SAMPLE_PREV_HASH: [u8; 32] = [0x11; 32];
const SAMPLE_TARGET: [u8; 32] = [0x22; 32];
const SAMPLE_ROOT: [u8; 32] = [0x33; 32];

fn sample_job(id: u32) -> MiningJob<'static> {
    static PREV_HASH: [u8; 32] = SAMPLE_PREV_HASH;
    static TARGET: [u8; 32] = SAMPLE_TARGET;
    static ROOT: [u8; 32] = SAMPLE_ROOT;
    MiningJob {
        id: JobId(id),
        prev_hash: &PREV_HASH,
        target: &TARGET,
        version: 0x2000_0000,
        nbits: 0x1705_c739,
        ntime: 0x6000_0000,
        clean_jobs: false,
        extranonce_2_size: 0,
        merkle: LazyMerkle::Final(&ROOT),
    }
}

/// Publish `n` times against a single fresh job with a fixed `step`
/// and collect the resulting `ntime_offset` after each publish.
fn offsets(step: u32, n: usize) -> heapless::Vec<u32, 16> {
    let mut state = StratumState::new(0);
    state.visit_new_job(sample_job(1));
    let asic: AsicSession = AsicSession::new();

    let mut out = heapless::Vec::new();
    for _ in 0..n {
        state.publish_work(asic.pool_handle(0), step);
        let offset = state.job_ring.current().expect("slot present").ntime_offset;
        out.push(offset).expect("fits capacity");
    }
    out
}

rusty_fork_test! {
    #[test]
    fn rolls_one_second_per_publish() {
        // The ticker branch always passes step=1; see `run_stratum_client`
        // for why.
        assert_eq!(offsets(1, 4).as_slice(), &[1, 2, 3, 4]);
    }
}

rusty_fork_test! {
    #[test]
    fn advances_by_the_given_step() {
        assert_eq!(offsets(3, 3).as_slice(), &[3, 6, 9]);
    }
}

rusty_fork_test! {
    #[test]
    fn offset_caps_at_ntime_roll_max_secs() {
        let mut state = StratumState::new(0);
        state.visit_new_job(sample_job(1));
        let asic: AsicSession = AsicSession::new();

        // A period large enough that two ticks would overshoot the cap.
        let period = NTIME_ROLL_MAX_SECS / 2 + 100;
        state.publish_work(asic.pool_handle(0), period);
        state.publish_work(asic.pool_handle(0), period);
        assert_eq!(
            state.job_ring.current().expect("slot present").ntime_offset,
            NTIME_ROLL_MAX_SECS
        );
    }
}

rusty_fork_test! {
    #[test]
    fn zero_step_leaves_offset_unchanged() {
        // The job-acceptance publish, with no ticker running, passes
        // step=0: ntime stays pinned to the job's base.
        assert_eq!(offsets(0, 5).as_slice(), &[0, 0, 0, 0, 0]);
    }
}

rusty_fork_test! {
    #[test]
    fn offset_resets_on_new_job() {
        let mut state = StratumState::new(0);
        state.visit_new_job(sample_job(1));
        let asic: AsicSession = AsicSession::new();

        state.publish_work(asic.pool_handle(0), 1);
        state.publish_work(asic.pool_handle(0), 1);
        assert_eq!(
            state.job_ring.current().expect("slot present").ntime_offset,
            2
        );

        state.visit_new_job(sample_job(2));
        assert_eq!(
            state.job_ring.current().expect("slot present").ntime_offset,
            0
        );

        state.publish_work(asic.pool_handle(0), 1);
        assert_eq!(
            state.job_ring.current().expect("slot present").ntime_offset,
            1
        );
    }
}

rusty_fork_test! {
    // The granted version-rolling mask rides every published
    // `WorkAssignment`: `StratumState::version_mask` is read straight
    // into the assignment `publish_work` builds, so a chip driver
    // downstream of the `AsicSession` sees which bits it may roll.
    #[test]
    fn version_mask_reaches_the_published_work_assignment() {
        let mut state = StratumState::new(0);
        state.visit_new_job(sample_job(1));
        state.version_mask = 0x1FFF_E000;
        let asic: AsicSession = AsicSession::new();

        state.publish_work(asic.pool_handle(0), 0);

        let mut receiver = asic.work_receiver(0).expect("slot 0 has a receiver");
        let assignment = receiver
            .try_get()
            .expect("publish_work published an assignment");
        assert_eq!(assignment.version_mask, 0x1FFF_E000);
    }
}

rusty_fork_test! {
    // Mirrors the `last_published != Some(current_job_id)` guard in
    // `run_stratum_client_inner`'s `Either3::First` arm: with no ticker,
    // that comparison is the only thing deciding whether a given
    // `client.accept()` triggers a `publish_work` call. `JobId`'s
    // `Copy + PartialEq` derive is what makes the comparison viable
    // without borrowing the ring.
    #[test]
    fn last_published_dedup_fires_once_per_distinct_job() {
        fn accept(current_job_id: JobId, last_published: &mut Option<JobId>, publishes: &mut u32) {
            if *last_published != Some(current_job_id) {
                *publishes += 1;
                *last_published = Some(current_job_id);
            }
        }

        let mut last_published: Option<JobId> = None;
        let mut publishes = 0;

        // Same job accepted repeatedly, such as repeated `client.drive()`
        // wakeups with no new job in between, publishes only the first time.
        accept(JobId(1), &mut last_published, &mut publishes);
        accept(JobId(1), &mut last_published, &mut publishes);
        accept(JobId(1), &mut last_published, &mut publishes);
        assert_eq!(publishes, 1);

        // A distinct job publishes again exactly once.
        accept(JobId(2), &mut last_published, &mut publishes);
        accept(JobId(2), &mut last_published, &mut publishes);
        assert_eq!(publishes, 2);
    }
}

rusty_fork_test! {
    // A session that ends empties its slot's work cell, so the dispatcher
    // stops handing the chip a dead pool's job.
    #[test]
    fn ended_session_clears_its_work() {
        let mut state = StratumState::new(0);
        state.visit_new_job(sample_job(1));
        let asic: AsicSession = AsicSession::new();
        state.publish_work(asic.pool_handle(0), 0);
        let receiver = asic.work_receiver(0).expect("slot 0 has a receiver");
        assert!(receiver.contains_value());

        let result = run_stratum_client(
            &mut FailingClient::new(Error::Transport),
            &mut NullTransport,
            asic.pool_handle(0),
            &mut state,
            None,
            &mut NoExtension,
        ).block_on_mock();

        assert_eq!(result, Err(Error::Transport));
        assert!(!receiver.contains_value());
    }
}

/// An extension that records which foreign frames reached it.
struct Recording {
    frames: heapless::Vec<(u16, u8), 4>,
}

impl SessionExtension for Recording {
    fn connected(&mut self, _user: &str) {}
    fn disconnected(&mut self) {}

    fn frame(&mut self, frame: ExtensionFrame<'_>) {
        self.frames
            .push((frame.extension_type, frame.msg_type))
            .expect("fits capacity");
    }

    fn deadline(&self) -> Option<Instant> {
        None
    }

    fn tick(&mut self) {}

    fn outbound(&self) -> Option<ExtensionFrame<'_>> {
        None
    }

    fn outbound_result(&mut self, _result: Result<(), Error>) {}
}

rusty_fork_test! {
    // The loop's visitor hands mining events to the state and foreign
    // frames to the extension, so neither sees the other's traffic.
    #[test]
    fn the_session_visitor_routes_extension_frames_and_mining_events_apart() {
        let mut state = StratumState::new(0);
        let mut recording = Recording {
            frames: heapless::Vec::new(),
        };
        let mut visitor = SessionVisitor {
            state: &mut state,
            extension: &mut recording,
        };
        visitor.visit_extension_frame(ExtensionFrame {
            is_channel_message: false,
            extension_type: 0x1234,
            msg_type: 7,
            payload: b"",
        });
        visitor.visit_new_job(sample_job(1));
        assert_eq!(recording.frames.as_slice(), &[(0x1234, 7)]);
        assert!(state.job_ring.current().is_some());
    }
}

rusty_fork_test! {
    // A session that carries no extension never wakes for one and never
    // has a frame to send, whatever reaches it.
    #[test]
    fn no_extension_has_no_deadline_and_nothing_to_send() {
        let mut none = NoExtension;
        none.connected("none");
        none.disconnected();
        none.frame(ExtensionFrame {
            is_channel_message: false,
            extension_type: 0x1234,
            msg_type: 7,
            payload: b"x",
        });
        none.tick();
        assert_eq!(none.deadline(), None);
        assert!(none.outbound().is_none());
    }
}

/// Scripted I/O events keep the session tests independent of wall-clock time.
#[derive(Clone, Copy)]
enum DriveStep {
    Block,
    BlockWithSolutions,
    CleanJob,
    Flush,
    /// A flush that ends on its third poll. A timer is ready on its second
    /// poll at the earliest, so a deadline that is already due fires first
    /// if the loop armed it.
    LateFlush,
    End,
}

const FIRST_NONCE: u32 = 11;
const SECOND_NONCE: u32 = 12;
const EXTENSION_SEND: u32 = 0;

/// A client with one outbound slot and a cancellable blocked write.
struct ScriptedClient<'a> {
    asic: &'a AsicSession,
    solution: Solution,
    steps: &'a [DriveStep],
    at: usize,
    occupied: bool,
    submitted: heapless::Vec<u32, 8>,
    send_error: Option<Error>,
    submit_error: Option<Error>,
}

impl<'a> ScriptedClient<'a> {
    /// A client with a free outbound slot that follows `steps` and refuses
    /// nothing. A test sets the fields its case needs on top of this one.
    fn new(asic: &'a AsicSession, steps: &'a [DriveStep]) -> Self {
        Self {
            asic,
            solution: Solution {
                assignment_id: 0,
                nonce: 0,
                ntime: 0,
                version_bits: 0,
            },
            steps,
            at: 0,
            occupied: false,
            submitted: heapless::Vec::new(),
            send_error: None,
            submit_error: None,
        }
    }
}

impl MiningClient for ScriptedClient<'_> {
    async fn connect<T: Read + Write>(&mut self, _transport: &mut T) -> Result<(), Error> {
        Ok(())
    }

    fn user(&self) -> &'static str {
        "scripted"
    }

    fn submit(&mut self, share: &Share<'_>) -> Result<(), Error> {
        if self.occupied {
            return Err(Error::Busy);
        }
        if let Some(error) = self.submit_error.take() {
            return Err(error);
        }
        self.occupied = true;
        self.submitted.push(share.nonce).expect("script fits");
        Ok(())
    }

    fn send_extension(&mut self, _frame: &ExtensionFrame<'_>) -> Result<(), Error> {
        if let Some(error) = self.send_error {
            return Err(error);
        }
        if self.occupied {
            return Err(Error::Busy);
        }
        self.occupied = true;
        self.submitted.push(EXTENSION_SEND).expect("script fits");
        Ok(())
    }

    async fn drive<T: Read + Write>(&mut self, _transport: &mut T) -> Result<DriveEvent, Error> {
        let step = *self.steps.get(self.at).expect("script exhausted");
        self.at += 1;
        match step {
            DriveStep::Block => core::future::pending().await,
            DriveStep::LateFlush => {
                embassy_futures::yield_now().await;
                embassy_futures::yield_now().await;
                assert!(self.occupied);
                self.occupied = false;
                Ok(DriveEvent::OutboundFlushed)
            }
            DriveStep::BlockWithSolutions => {
                for nonce in [FIRST_NONCE, SECOND_NONCE] {
                    assert!(self.asic.submit_solution(
                        0,
                        Solution {
                            nonce,
                            ..self.solution
                        }
                    ));
                }
                core::future::pending().await
            }
            DriveStep::CleanJob => Ok(DriveEvent::FrameReceived),
            DriveStep::Flush => {
                assert!(self.occupied);
                self.occupied = false;
                Ok(DriveEvent::OutboundFlushed)
            }
            DriveStep::End => Err(Error::Transport),
        }
    }

    fn accept<V: MiningClientVisitor>(&mut self, visitor: &mut V) {
        visitor.visit_new_job(MiningJob {
            clean_jobs: true,
            ..sample_job(2)
        });
    }
}

/// An extension that always exposes the next frame after a queue result.
struct QueuedExtension {
    remaining: usize,
    results: heapless::Vec<Result<(), Error>, 4>,
}

impl SessionExtension for QueuedExtension {
    fn connected(&mut self, _user: &str) {}
    fn disconnected(&mut self) {}
    fn frame(&mut self, _frame: ExtensionFrame<'_>) {}
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn tick(&mut self) {
        panic!("no deadline");
    }
    fn outbound(&self) -> Option<ExtensionFrame<'_>> {
        (self.remaining > 0).then_some(ExtensionFrame {
            extension_type: 0x1234,
            msg_type: 0,
            is_channel_message: false,
            payload: b"frame",
        })
    }
    fn outbound_result(&mut self, result: Result<(), Error>) {
        self.remaining -= 1;
        self.results.push(result).expect("script fits");
    }
}

/// Run the production loop through a blocked write and its scripted recovery.
fn run_script(steps: &[DriveStep]) -> heapless::Vec<u32, 8> {
    run_script_refusing(steps, None)
}

/// Run the same script with a client that refuses its first free submit with
/// `submit_error`, so a test can follow what the loop does with that share.
fn run_script_refusing(steps: &[DriveStep], submit_error: Option<Error>) -> heapless::Vec<u32, 8> {
    let asic = AsicSession::new();
    let mut state = StratumState::new(0);
    state.visit_new_job(sample_job(1));
    state.publish_work(asic.pool_handle(0), 0);
    let assignment = asic
        .work_receiver(0)
        .expect("receiver")
        .try_get()
        .expect("work");
    let mut client = ScriptedClient {
        solution: Solution {
            assignment_id: assignment.assignment_id,
            nonce: FIRST_NONCE,
            ntime: assignment.ntime,
            version_bits: 0,
        },
        submit_error,
        ..ScriptedClient::new(&asic, steps)
    };
    let mut extension = QueuedExtension {
        remaining: 2,
        results: heapless::Vec::new(),
    };
    let result = run_stratum_client(
        &mut client,
        &mut NullTransport,
        asic.pool_handle(0),
        &mut state,
        None,
        &mut extension,
    )
    .block_on_mock();
    assert_eq!(result, Err(Error::Transport));
    assert_eq!(extension.results.as_slice(), &[Ok(()), Ok(())]);
    assert!(asic.pool_handle(0).try_take_solution().is_none());
    client.submitted
}

rusty_fork_test! {
    #[test]
    fn blocked_extension_writes_retain_shares_and_give_them_priority() {
        let sent = run_script(&[
            DriveStep::BlockWithSolutions,
            DriveStep::Flush,
            DriveStep::Flush,
            DriveStep::Flush,
            DriveStep::End,
        ]);
        assert_eq!(
            sent.as_slice(),
            &[EXTENSION_SEND, FIRST_NONCE, SECOND_NONCE, EXTENSION_SEND]
        );
    }
}

rusty_fork_test! {
    #[test]
    fn a_pending_share_is_revalidated_after_a_clean_job() {
        let sent = run_script(&[
            DriveStep::BlockWithSolutions,
            DriveStep::CleanJob,
            DriveStep::Flush,
            DriveStep::End,
        ]);
        assert_eq!(sent.as_slice(), &[EXTENSION_SEND, EXTENSION_SEND]);
    }
}

rusty_fork_test! {
    #[test]
    fn extension_queue_results_distinguish_busy_rejected_and_fatal() {
        let asic = AsicSession::new();
        let mut client = ScriptedClient::new(&asic, &[]);
        for (error, expected) in [
            (None, Ok(())),
            (Some(Error::Busy), Ok(())),
            (Some(Error::NotImplemented), Ok(())),
            (Some(Error::BufferTooSmall), Ok(())),
            (Some(Error::Transport), Err(Error::Transport)),
            (Some(Error::Adapter), Err(Error::Adapter)),
        ] {
            client.occupied = false;
            client.send_error = error;
            let mut extension = QueuedExtension {
                remaining: 1,
                results: heapless::Vec::new(),
            };
            assert_eq!(offer_outbound(&mut client, &mut extension), expected);
            if error == Some(Error::Busy) {
                assert!(extension.outbound().is_some());
                assert!(extension.results.is_empty());
            } else {
                assert!(extension.outbound().is_none());
                assert_eq!(extension.results.as_slice(), &[error.map_or(Ok(()), Err)]);
            }
        }
    }
}

rusty_fork_test! {
    // A solution whose assignment has left the work ring names no job, so
    // the loop drops it before it reaches the pool.
    #[test]
    fn a_solution_for_work_the_ring_no_longer_holds_is_never_submitted() {
        const UNKNOWN_ASSIGNMENT: u32 = 99;
        let asic = AsicSession::new();
        let mut state = StratumState::new(0);
        state.visit_new_job(sample_job(1));
        state.publish_work(asic.pool_handle(0), 0);
        let solution = Solution {
            assignment_id: UNKNOWN_ASSIGNMENT,
            nonce: FIRST_NONCE,
            ntime: 0,
            version_bits: 0,
        };
        let mut client = ScriptedClient {
            solution,
            ..ScriptedClient::new(&asic, &[])
        };

        assert_eq!(handle_solution(&mut client, &mut state, solution), Ok(()));

        assert!(client.submitted.is_empty());
        assert!(!client.occupied);
    }
}

rusty_fork_test! {
    // A share the adapter refuses for a reason other than a busy slot is
    // dropped, which leaves the slot to the waiting frame, and the session
    // carries on with the next share.
    #[test]
    fn a_share_the_adapter_refuses_is_dropped_and_the_next_one_is_sent() {
        let sent = run_script_refusing(
            &[
                DriveStep::BlockWithSolutions,
                DriveStep::Flush,
                DriveStep::Flush,
                DriveStep::Flush,
                DriveStep::End,
            ],
            Some(Error::Adapter),
        );
        assert_eq!(
            sent.as_slice(),
            &[EXTENSION_SEND, EXTENSION_SEND, SECOND_NONCE]
        );
    }
}

/// One scripted event of a pool that feeds jobs.
#[derive(Clone, Copy)]
enum Feed {
    /// A frame that carries the job with this id.
    Job(u32),
    /// A frame that carries no job.
    Idle,
    /// Silence until the loop has published this many assignments in all.
    UntilPublished(usize),
}

/// A client that feeds scripted jobs and records what the loop published
/// and whether the slot showed alive, each time the loop drives it.
struct FeedClient<'a> {
    work: embassy_sync::watch::DynReceiver<'a, crate::work::WorkAssignment>,
    feed: &'a [Feed],
    at: usize,
    arriving: Option<u32>,
    published: heapless::Vec<(u32, u32), 8>,
    alive: heapless::Vec<bool, 8>,
}

impl<'a> FeedClient<'a> {
    fn new(asic: &'a AsicSession, feed: &'a [Feed]) -> Self {
        Self {
            work: asic.work_receiver(0).expect("slot 0 has a receiver"),
            feed,
            at: 0,
            arriving: None,
            published: heapless::Vec::new(),
            alive: heapless::Vec::new(),
        }
    }

    fn record(&mut self, assignment: &crate::work::WorkAssignment) {
        self.published
            .push((assignment.assignment_id, assignment.ntime))
            .expect("script fits");
    }
}

impl MiningClient for FeedClient<'_> {
    async fn connect<T: Read + Write>(&mut self, _transport: &mut T) -> Result<(), Error> {
        Ok(())
    }

    fn user(&self) -> &'static str {
        "feed"
    }

    fn submit(&mut self, _share: &Share<'_>) -> Result<(), Error> {
        Ok(())
    }

    async fn drive<T: Read + Write>(&mut self, _transport: &mut T) -> Result<DriveEvent, Error> {
        if let Some(assignment) = self.work.try_changed() {
            self.record(&assignment);
        }
        self.alive.push(slot_alive()).expect("script fits");
        let Some(&step) = self.feed.get(self.at) else {
            return Err(Error::Transport);
        };
        match step {
            Feed::Job(id) => self.arriving = Some(id),
            Feed::Idle => {}
            Feed::UntilPublished(count) => {
                // The records live in the client because the loop drops this
                // future on every ticker tick and drives a fresh one.
                while self.published.len() < count {
                    let assignment = self.work.changed().await;
                    self.record(&assignment);
                }
            }
        }
        self.at += 1;
        Ok(DriveEvent::FrameReceived)
    }

    fn accept<V: MiningClientVisitor>(&mut self, visitor: &mut V) {
        if let Some(id) = self.arriving.take() {
            visitor.visit_new_job(sample_job(id));
        }
    }
}

/// The reachability flag of slot 0, which every session in these tests runs on.
fn slot_alive() -> bool {
    crate::metrics::for_slot(0)
        .expect("slot 0 in range")
        .snapshot()
        .alive
}

/// Run one session over `feed` and return the client with its records.
fn run_feed<'a>(
    asic: &'a AsicSession,
    feed: &'a [Feed],
    ntime_roll_period_secs: Option<u32>,
) -> FeedClient<'a> {
    let mut client = FeedClient::new(asic, feed);
    let mut state = StratumState::new(0);
    let result = run_stratum_client(
        &mut client,
        &mut NullTransport,
        asic.pool_handle(0),
        &mut state,
        ntime_roll_period_secs,
        &mut NoExtension,
    )
    .block_on_mock();
    assert_eq!(result, Err(Error::Transport));
    client
}

rusty_fork_test! {
    // With no ticker the loop hands each job to the chip exactly once, at
    // the base ntime, so a frame that brings no new job restarts no sweep.
    #[test]
    fn without_a_ticker_each_job_is_published_once_at_its_base_ntime() {
        let asic = AsicSession::new();
        let client = run_feed(
            &asic,
            &[Feed::Job(1), Feed::Idle, Feed::Idle, Feed::Job(2), Feed::Idle],
            None,
        );
        let base = sample_job(1).ntime;
        assert_eq!(client.published.as_slice(), &[(0, base), (1, base)]);
    }
}

rusty_fork_test! {
    // The slot shows alive from the first job on and dead once the session
    // has ended, so a pool that completes a handshake and sends no job never
    // reads as reachable.
    #[test]
    fn the_slot_is_alive_only_while_the_session_holds_a_job() {
        let asic = AsicSession::new();
        let client = run_feed(&asic, &[Feed::Idle, Feed::Job(1), Feed::Idle], None);
        assert_eq!(client.alive.as_slice(), &[false, false, true, true]);
        assert!(!slot_alive());
        assert!(!client.work.contains_value());
    }
}

rusty_fork_test! {
    // A pool that sends jobs and drops the session before the hold is over
    // is not connected, so a pool that does it on each attempt records
    // nothing here.
    #[test]
    fn a_session_that_ends_before_the_hold_records_nothing() {
        ubos_events::test_util::install();
        let asic = AsicSession::new();
        run_feed(
            &asic,
            &[Feed::Idle, Feed::Job(1), Feed::Job(2), Feed::Idle],
            None,
        );
        assert_eq!(ubos_events::test_util::codes_after(0), []);
    }
}

rusty_fork_test! {
    // The first tick of the ticker comes one second after the job, which
    // is past the hold of this test.
    #[test]
    fn a_session_that_holds_a_job_past_the_hold_records_pool_connected_once() {
        const HOLD: Duration = Duration::from_millis(10);
        ubos_events::test_util::install();
        let asic = AsicSession::new();
        let feed = [Feed::Job(1), Feed::UntilPublished(2)];
        let mut client = FeedClient::new(&asic, &feed);
        let mut state = StratumState::new(0);
        let result = super::run_stratum_client_inner(
            &mut client,
            &mut NullTransport,
            asic.pool_handle(0),
            &mut state,
            Some(0),
            &mut NoExtension,
            HOLD,
        )
        .block_on_mock();
        assert_eq!(result, Err(Error::Transport));
        assert!(state.connected);
        let records = ubos_events::test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, ubos_events::const_fnv1a("pool_connected"));
        assert_eq!(records[0].args[0], 1);
    }
}

rusty_fork_test! {
    // A period of zero is run as one second, and each tick republishes the
    // current job with ntime one second further on.
    #[test]
    fn the_ticker_republishes_the_job_one_ntime_second_per_tick() {
        const TICKS: usize = 2;
        let asic = AsicSession::new();
        let started = Instant::now();
        let client = run_feed(&asic, &[Feed::Job(1), Feed::UntilPublished(TICKS)], Some(0));
        let base = sample_job(1).ntime;
        assert_eq!(client.published.as_slice(), &[(0, base + 1), (1, base + 2)]);
        assert!(started.elapsed() >= Duration::from_secs(2));
    }
}

/// What a timed extension saw the loop do, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtensionEvent {
    Tick,
    Sent,
}

/// An extension with a deadline that is already due, which records the
/// order of its wake and of the release of its frame.
struct TimedExtension {
    due: Option<Instant>,
    waiting: bool,
    queue_on_tick: bool,
    events: heapless::Vec<ExtensionEvent, 4>,
}

impl SessionExtension for TimedExtension {
    fn connected(&mut self, _user: &str) {}
    fn disconnected(&mut self) {}
    fn frame(&mut self, _frame: ExtensionFrame<'_>) {}
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn tick(&mut self) {
        self.due = None;
        self.waiting = self.queue_on_tick;
        self.events.push(ExtensionEvent::Tick).expect("script fits");
    }
    fn outbound(&self) -> Option<ExtensionFrame<'_>> {
        self.waiting.then_some(ExtensionFrame {
            extension_type: 0x1234,
            msg_type: 0,
            is_channel_message: false,
            payload: b"frame",
        })
    }
    fn outbound_result(&mut self, result: Result<(), Error>) {
        assert_eq!(result, Ok(()));
        self.waiting = false;
        self.events.push(ExtensionEvent::Sent).expect("script fits");
    }
}

/// Run one session of a client with nothing to mine beside `extension`, and
/// return what the client sent.
fn run_timed(
    steps: &[DriveStep],
    occupied: bool,
    extension: &mut TimedExtension,
) -> heapless::Vec<u32, 8> {
    let asic = AsicSession::new();
    let mut state = StratumState::new(0);
    let mut client = ScriptedClient {
        occupied,
        ..ScriptedClient::new(&asic, steps)
    };
    let result = run_stratum_client(
        &mut client,
        &mut NullTransport,
        asic.pool_handle(0),
        &mut state,
        None,
        extension,
    )
    .block_on_mock();
    assert_eq!(result, Err(Error::Transport));
    client.submitted
}

rusty_fork_test! {
    // The loop wakes the extension at its deadline while the pool is
    // silent, and sends the frame the extension queues in answer.
    #[test]
    fn a_due_deadline_wakes_the_extension_and_its_frame_is_sent() {
        let mut extension = TimedExtension {
            due: Some(Instant::now()),
            waiting: false,
            queue_on_tick: true,
            events: heapless::Vec::new(),
        };
        let sent = run_timed(
            &[DriveStep::Block, DriveStep::Flush, DriveStep::End],
            false,
            &mut extension,
        );
        assert_eq!(
            extension.events.as_slice(),
            &[ExtensionEvent::Tick, ExtensionEvent::Sent]
        );
        assert_eq!(sent.as_slice(), &[EXTENSION_SEND]);
    }
}

rusty_fork_test! {
    // A frame that still waits for the outbound slot holds the deadline
    // back, so the extension is woken only after that frame is sent.
    #[test]
    fn a_waiting_frame_holds_the_deadline_back_until_it_is_sent() {
        let mut extension = TimedExtension {
            due: Some(Instant::now()),
            waiting: true,
            queue_on_tick: false,
            events: heapless::Vec::new(),
        };
        let sent = run_timed(
            &[DriveStep::LateFlush, DriveStep::Block, DriveStep::End],
            true,
            &mut extension,
        );
        assert_eq!(
            extension.events.as_slice(),
            &[ExtensionEvent::Sent, ExtensionEvent::Tick]
        );
        assert_eq!(sent.as_slice(), &[EXTENSION_SEND]);
    }
}

/// What the loop told an extension about the life of its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Connected,
    Disconnected,
}

/// An extension that records when its session connects and ends.
#[derive(Default)]
struct Lifetime {
    events: heapless::Vec<Life, 2>,
}

impl SessionExtension for Lifetime {
    fn connected(&mut self, _user: &str) {
        self.events.push(Life::Connected).expect("script fits");
    }
    fn disconnected(&mut self) {
        self.events.push(Life::Disconnected).expect("script fits");
    }
    fn frame(&mut self, _frame: ExtensionFrame<'_>) {}
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn tick(&mut self) {}
    fn outbound(&self) -> Option<ExtensionFrame<'_>> {
        None
    }
    fn outbound_result(&mut self, _result: Result<(), Error>) {}
}

rusty_fork_test! {
    #[test]
    fn a_session_that_ends_with_an_error_tells_its_extension() {
        let asic = AsicSession::new();
        let mut state = StratumState::new(0);
        let mut extension = Lifetime::default();
        let result = run_stratum_client(
            &mut ScriptedClient::new(&asic, &[DriveStep::End]),
            &mut NullTransport,
            asic.pool_handle(0),
            &mut state,
            None,
            &mut extension,
        )
        .block_on_mock();

        assert_eq!(result, Err(Error::Transport));
        assert_eq!(
            extension.events.as_slice(),
            &[Life::Connected, Life::Disconnected]
        );
    }

    #[test]
    fn a_session_that_its_caller_drops_tells_its_extension() {
        let asic = AsicSession::new();
        let mut state = StratumState::new(0);
        let mut extension = Lifetime::default();
        {
            let mut client = ScriptedClient::new(&asic, &[DriveStep::Block]);
            let mut transport = NullTransport;
            let mut session = core::pin::pin!(run_stratum_client(
                &mut client,
                &mut transport,
                asic.pool_handle(0),
                &mut state,
                None,
                &mut extension,
            ));
            assert!(embassy_futures::poll_once(session.as_mut()).is_pending());
        }

        assert_eq!(
            extension.events.as_slice(),
            &[Life::Connected, Life::Disconnected]
        );
    }

    #[test]
    fn a_session_whose_handshake_fails_tells_its_extension_nothing() {
        let asic: AsicSession = AsicSession::new();
        let mut state = StratumState::new(0);
        let mut extension = Lifetime::default();
        let result = run_stratum_client(
            &mut FailingClient::new(Error::Transport),
            &mut NullTransport,
            asic.pool_handle(0),
            &mut state,
            None,
            &mut extension,
        )
        .block_on_mock();

        assert_eq!(result, Err(Error::Transport));
        assert!(extension.events.is_empty());
    }
}
