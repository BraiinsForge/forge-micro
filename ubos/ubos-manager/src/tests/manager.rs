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

//! Tests of [`super::run_manager`] and of the [`Handle`] that feeds it,
//! run against the real mining handle and the real event ring.
//!
//! `run_manager` never returns, so each test polls it by hand: it sends
//! one message, polls the task until it parks on the empty command
//! channel, and then reads what the operator and the other tasks can
//! see, which is the published mask, the recorded events and the
//! commands that reached mining.
//!
//! The test plays the miner: it keeps the mining runner and takes every
//! queued command after each message, so a scenario can be of any length
//! and a manager that sent the wrong command fails it.

use core::future::Future;
use core::pin::{Pin, pin};
use core::task::{Context, Poll, Waker};
use std::boxed::Box;
use std::vec::Vec;

use rusty_fork::rusty_fork_test;
use ubos_events::{EventRecord, RetainedRing, const_fnv1a};

use super::run_manager;
use crate::{Handle, Message, PauseReason, PauseReasons, PauseSubscription};

/// The handlers that `run_manager` reaches log through `defmt` when the
/// feature is on, and no board's global logger is reachable from a host
/// build, so this binary carries one that discards every frame.
#[cfg(feature = "defmt")]
mod test_logger {
    #[defmt::global_logger]
    struct TestLogger;

    // `defmt` needs a timestamp source next to the logger; nothing
    // decodes the frames, so every timestamp reads zero.
    defmt::timestamp!("{=u32}", 0);

    // Safety: the logger keeps no state and drops every byte, so it has
    // nothing that two contexts could reach at once.
    unsafe impl defmt::Logger for TestLogger {
        fn acquire() {}

        unsafe fn flush() {}

        unsafe fn release() {}

        unsafe fn write(_bytes: &[u8]) {}
    }
}

/// How many records the ring of a test holds, which is more than any
/// scenario here records.
const RING_RECORDS: usize = 32;

/// The code of the event that the `events!` entry `name` records.
const fn event(name: &str) -> u32 {
    const_fnv1a(name)
}

const HALTED_BROKEN_FAN: u32 = event("mining_halted_broken_fan");
const HALTED_USER_REQUEST: u32 = event("mining_halted_user_request");
const HALTED_OTA_UPDATE: u32 = event("mining_halted_ota_update");
const HALTED_TUNER_FAULT: u32 = event("mining_halted_tuner_fault");
const RESUMED: u32 = event("mining_resumed");

/// A command that reached mining. It mirrors [`ubos_mining::Message`],
/// which a test cannot compare.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Halt,
    Resume,
}

/// How many times the long scenario stops and starts mining, which
/// queues more commands than the mining channel holds at once.
const HALT_RESUME_ROUNDS: usize = 8;

/// What one message made visible outside the manager.
struct Step {
    /// The mask the manager published for the message, or `None` when it
    /// published nothing.
    published: Option<PauseReasons>,
    /// The codes of the events the message recorded, oldest first.
    events: Vec<u32>,
    /// The commands the message sent to mining, oldest first.
    commands: Vec<Command>,
}

/// Installs the event ring of this process, so that the events of the
/// manager are kept for the test to read. The caller runs in a process
/// of its own, because the ring is installed once.
fn install_ring() {
    let ring = Box::leak(Box::new(RetainedRing::<RING_RECORDS>::new()));
    ubos_events::init(ring, || 0);
}

/// The codes of the events recorded after the record `after_seq`, oldest
/// first.
fn events_after(after_seq: u32) -> Vec<u32> {
    let mut records = [EventRecord::EMPTY; RING_RECORDS];
    let count = ubos_events::snapshot_after(&mut records, after_seq);
    records[..count].iter().map(|record| record.code).collect()
}

/// Polls `task` once, which runs it until it waits for something. The
/// manager waits only for the next command, so one poll handles every
/// message that is queued.
fn settle<F: Future>(task: &mut Pin<&mut F>) {
    let mut cx = Context::from_waker(Waker::noop());
    let _ = task.as_mut().poll(&mut cx);
}

/// Queues `message` for the manager. The command channel has room in
/// every test, so the send finishes on its first poll.
fn send(manager: Handle, message: Message) {
    let mut cx = Context::from_waker(Waker::noop());
    let queued = pin!(manager.send(message)).poll(&mut cx);
    assert!(queued.is_ready(), "the command channel must have room");
}

/// Takes every command that is queued for mining, oldest first, as the
/// miner would. The channel is empty afterwards, so the manager never
/// waits for room in it.
fn mining_commands(miner: &ubos_mining::Runner) -> Vec<Command> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut commands = Vec::new();
    while let Poll::Ready(message) = pin!(miner.next_message()).poll(&mut cx) {
        commands.push(match message {
            ubos_mining::Message::Halt => Command::Halt,
            ubos_mining::Message::Resume => Command::Resume,
        });
    }
    commands
}

/// Sends `message`, lets the manager handle it, and returns what that
/// made visible.
fn step<F: Future>(
    task: &mut Pin<&mut F>,
    manager: Handle,
    miner: &ubos_mining::Runner,
    mask: &mut PauseSubscription,
    message: Message,
) -> Step {
    let before = ubos_events::latest_seq();
    send(manager, message);
    settle(task);
    Step {
        published: mask.try_changed(),
        events: events_after(before),
        commands: mining_commands(miner),
    }
}

/// Runs a real manager over `messages`, one at a time, and returns what
/// each one made visible. It takes the handles a board takes in `main`,
/// so the caller runs in a process of its own.
fn run(messages: &[Message]) -> Vec<Step> {
    install_ring();
    let (mut runner, manager) = Handle::take();
    let (miner, mining) = ubos_mining::Handle::take();
    let mut mask = manager.subscribe();
    let mut task = pin!(run_manager(&mut runner, mining));
    settle(&mut task);
    messages
        .iter()
        .map(|&message| step(&mut task, manager, &miner, &mut mask, message))
        .collect()
}

/// Asserts that `message` alone halts a running board: the published
/// mask holds `reason` and nothing else, the one event recorded is
/// `halted`, the cause the operator reads, and mining gets one halt.
fn assert_halts_with_cause(message: Message, reason: PauseReason, halted: u32) {
    let steps = run(&[message]);
    assert_eq!(
        steps[0].published,
        Some(PauseReasons::default().assert(reason))
    );
    assert_eq!(steps[0].events, [halted]);
    assert_eq!(steps[0].commands, [Command::Halt]);
}

// Each test takes the handles that a board takes in `main` and installs
// the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn a_broken_fan_halts_and_records_its_cause() {
        assert_halts_with_cause(
            Message::BrokenFan,
            PauseReason::BrokenFan,
            HALTED_BROKEN_FAN,
        );
    }

    #[test]
    fn a_tuner_fault_halts_and_records_its_cause() {
        assert_halts_with_cause(
            Message::TunerFault,
            PauseReason::TunerFault,
            HALTED_TUNER_FAULT,
        );
    }

    #[test]
    fn an_ota_update_halts_and_records_its_cause() {
        assert_halts_with_cause(
            Message::OtaBegin,
            PauseReason::OtaUpdate,
            HALTED_OTA_UPDATE,
        );
    }

    #[test]
    fn a_user_stop_halts_and_records_its_cause() {
        assert_halts_with_cause(
            Message::Stop,
            PauseReason::UserRequest,
            HALTED_USER_REQUEST,
        );
    }

    #[test]
    fn a_user_start_does_not_lift_another_halt() {
        let steps = run(&[Message::BrokenFan, Message::Start]);
        assert_eq!(
            steps[1].published,
            Some(PauseReasons::default().assert(PauseReason::BrokenFan))
        );
        assert!(
            steps[1].events.is_empty(),
            "a start under another halt must not report a resume"
        );
        assert_eq!(steps[0].commands, [Command::Halt]);
        assert!(
            steps[1].commands.is_empty(),
            "a start under another halt must not resume mining"
        );
    }

    #[test]
    fn mining_resumes_only_when_the_last_reason_clears() {
        let steps = run(&[
            Message::BrokenFan,
            Message::Stop,
            Message::FanRestored,
            Message::Start,
        ]);
        assert_eq!(
            steps[2].published,
            Some(PauseReasons::default().assert(PauseReason::UserRequest))
        );
        assert!(
            steps[2].events.is_empty(),
            "one reason still holds mining, so no resume is owed"
        );
        assert_eq!(steps[3].published, Some(PauseReasons::default()));
        assert_eq!(steps[3].events, [RESUMED]);
        assert_eq!(steps[0].commands, [Command::Halt]);
        assert!(
            steps[1].commands.is_empty(),
            "mining is halted already, so a second reason sends no halt"
        );
        assert!(
            steps[2].commands.is_empty(),
            "one reason still holds mining, so no resume is sent"
        );
        assert_eq!(steps[3].commands, [Command::Resume]);
    }

    #[test]
    fn a_second_fault_under_a_halt_joins_the_mask_and_records_no_second_cause() {
        let steps = run(&[Message::TunerFault, Message::BrokenFan]);
        assert_eq!(
            steps[1].published,
            Some(
                PauseReasons::default()
                    .assert(PauseReason::TunerFault)
                    .assert(PauseReason::BrokenFan)
            )
        );
        assert!(
            steps[1].events.is_empty(),
            "mining halted for the first fault, so the second names no cause"
        );
        assert_eq!(steps[0].commands, [Command::Halt]);
        assert!(
            steps[1].commands.is_empty(),
            "mining halted for the first fault, so the second sends no halt"
        );
    }

    #[test]
    fn a_repeated_fault_publishes_the_same_mask_and_records_no_second_cause() {
        let steps = run(&[Message::BrokenFan, Message::BrokenFan]);
        assert_eq!(steps[1].published, steps[0].published);
        assert!(
            steps[1].events.is_empty(),
            "the fault is on already, so it records no second cause"
        );
        assert_eq!(steps[0].commands, [Command::Halt]);
        assert!(
            steps[1].commands.is_empty(),
            "mining is halted already, so a repeat sends no halt"
        );
    }

    #[test]
    fn a_start_with_nothing_paused_publishes_an_empty_mask_and_records_nothing() {
        let steps = run(&[Message::Start]);
        assert_eq!(steps[0].published, Some(PauseReasons::default()));
        assert!(
            steps[0].events.is_empty(),
            "nothing was paused, so no resume is owed"
        );
        assert_eq!(
            steps[0].commands,
            [Command::Resume],
            "the start still reaches a miner that parked itself"
        );
    }

    #[test]
    fn the_mask_reads_empty_before_the_manager_has_published() {
        let (_runner, manager) = Handle::take();
        assert!(manager.pause_reasons().is_empty());
        assert!(!manager.holds(PauseReason::BrokenFan));
    }

    #[test]
    fn the_handle_reads_the_reasons_the_manager_last_published() {
        let (mut runner, manager) = Handle::take();
        let (miner, mining) = ubos_mining::Handle::take();
        let mut task = pin!(run_manager(&mut runner, mining));

        send(manager, Message::TunerFault);
        send(manager, Message::OtaBegin);
        send(manager, Message::TunerRecovered);
        settle(&mut task);

        assert_eq!(
            manager.pause_reasons(),
            PauseReasons::default().assert(PauseReason::OtaUpdate)
        );
        assert!(manager.holds(PauseReason::OtaUpdate));
        assert!(!manager.holds(PauseReason::TunerFault));
        assert_eq!(
            mining_commands(&miner),
            [Command::Halt],
            "the update holds mining when the tuner recovers, so no resume is sent"
        );
    }

    #[test]
    fn a_scenario_longer_than_the_mining_queue_delivers_every_command_in_order() {
        let steps = run(&[Message::Stop, Message::Start].repeat(HALT_RESUME_ROUNDS));
        for round in steps.chunks(2) {
            assert_eq!(round[0].commands, [Command::Halt]);
            assert_eq!(round[1].commands, [Command::Resume]);
        }
    }

    #[test]
    fn a_waiter_for_a_change_wakes_with_the_new_mask() {
        let (mut runner, manager) = Handle::take();
        let (miner, mining) = ubos_mining::Handle::take();
        let mut task = pin!(run_manager(&mut runner, mining));
        let mut cx = Context::from_waker(Waker::noop());
        let mut changed = pin!(manager.changed());

        assert!(
            changed.as_mut().poll(&mut cx).is_pending(),
            "nothing is published yet, so the waiter must wait"
        );
        send(manager, Message::BrokenFan);
        settle(&mut task);

        assert_eq!(
            changed.as_mut().poll(&mut cx),
            Poll::Ready(PauseReasons::default().assert(PauseReason::BrokenFan))
        );
        assert_eq!(mining_commands(&miner), [Command::Halt]);
    }
}
