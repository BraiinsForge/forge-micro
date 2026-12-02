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
use std::vec::Vec;

use rusty_fork::rusty_fork_test;
use ubos_events::{const_fnv1a, test_util};
use ubos_mining::test_util::next_message;

use super::run_manager;
use crate::{Handle, Message, StopReason, StopReasons, StopSubscription};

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

/// The code of the event that the `events!` entry `name` records.
const fn event(name: &str) -> u32 {
    const_fnv1a(name)
}

const STOPPED_USER_REQUEST: u32 = event("mining_halted_user_request");
const STOPPED_OTA_UPDATE: u32 = event("mining_halted_ota_update");
const STARTED: u32 = event("mining_resumed");
const REASON_ADDED: u32 = event("stop_reason_added");
const REASON_CLEARED: u32 = event("stop_reason_cleared");

/// A command that reached mining. It mirrors [`ubos_mining::Message`],
/// which a test cannot compare.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Stop,
    Start,
}

/// How many times the long scenario stops and starts mining, which
/// queues more commands than the mining channel holds at once.
const STOP_START_ROUNDS: usize = 8;

/// What one message made visible outside the manager.
struct Step {
    /// The mask the manager published for the message, or `None` when it
    /// published nothing.
    published: Option<StopReasons>,
    /// The codes of the events the message recorded, oldest first.
    events: Vec<u32>,
    /// The commands the message sent to mining, oldest first.
    commands: Vec<Command>,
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
    while let Poll::Ready(message) = pin!(next_message(miner)).poll(&mut cx) {
        commands.push(match message {
            ubos_mining::Message::Stop => Command::Stop,
            ubos_mining::Message::Start => Command::Start,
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
    mask: &mut StopSubscription,
    message: Message,
) -> Step {
    let before = ubos_events::latest_seq();
    send(manager, message);
    settle(task);
    Step {
        published: mask.try_changed(),
        events: test_util::codes_after(before),
        commands: mining_commands(miner),
    }
}

/// Runs a real manager over `messages`, one at a time, and returns what
/// each one made visible. It takes the handles a board takes in `main`,
/// so the caller runs in a process of its own.
fn run(messages: &[Message]) -> Vec<Step> {
    test_util::install();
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

/// Asserts that `message` alone stops a running board: the published
/// mask holds `reason` and nothing else, the one event recorded is
/// `stopped`, the cause the operator reads, and mining gets one stop.
fn assert_stops_with_cause(message: Message, reason: StopReason, stopped: u32) {
    let steps = run(&[message]);
    assert_eq!(
        steps[0].published,
        Some(StopReasons::default().assert(reason))
    );
    assert_eq!(steps[0].events, [stopped]);
    assert_eq!(steps[0].commands, [Command::Stop]);
}

// Each test takes the handles that a board takes in `main` and installs
// the event ring, so it runs in a process of its own.
rusty_fork_test! {
    #[test]
    fn an_ota_update_stops_and_records_its_cause() {
        assert_stops_with_cause(
            Message::OtaBegin,
            StopReason::OtaUpdate,
            STOPPED_OTA_UPDATE,
        );
    }

    #[test]
    fn a_user_request_stops_and_records_its_cause() {
        assert_stops_with_cause(
            Message::Stop,
            StopReason::UserRequest,
            STOPPED_USER_REQUEST,
        );
    }

    #[test]
    fn a_user_start_does_not_lift_another_stop() {
        let steps = run(&[Message::OtaBegin, Message::Start]);
        assert_eq!(
            steps[1].published,
            Some(StopReasons::default().assert(StopReason::OtaUpdate))
        );
        assert!(
            steps[1].events.is_empty(),
            "a start under another stop must not report a start"
        );
        assert_eq!(steps[0].commands, [Command::Stop]);
        assert!(
            steps[1].commands.is_empty(),
            "a start under another stop must not start mining"
        );
    }

    #[test]
    fn mining_starts_only_when_the_last_reason_clears() {
        let steps = run(&[
            Message::OtaBegin,
            Message::Stop,
            Message::OtaEnd,
            Message::Start,
        ]);
        assert_eq!(
            steps[2].published,
            Some(StopReasons::default().assert(StopReason::UserRequest))
        );
        assert_eq!(
            steps[2].events,
            [REASON_CLEARED],
            "one reason still holds mining, so no start is owed"
        );
        assert_eq!(steps[3].published, Some(StopReasons::default()));
        assert_eq!(steps[3].events, [STARTED]);
        assert_eq!(steps[0].commands, [Command::Stop]);
        assert!(
            steps[1].commands.is_empty(),
            "mining is stopped already, so a second reason sends no stop"
        );
        assert!(
            steps[2].commands.is_empty(),
            "one reason still holds mining, so no start is sent"
        );
        assert_eq!(steps[3].commands, [Command::Start]);
    }

    #[test]
    fn a_reason_that_changes_under_a_stop_records_the_change() {
        let steps = run(&[
            Message::OtaBegin,
            Message::Stop,
            Message::Stop,
            Message::OtaEnd,
            Message::Start,
        ]);
        let events: Vec<&[u32]> = steps.iter().map(|step| step.events.as_slice()).collect();
        assert_eq!(
            events,
            [
                &[STOPPED_OTA_UPDATE][..],
                &[REASON_ADDED],
                &[],
                &[REASON_CLEARED],
                &[STARTED],
            ]
        );
    }

    #[test]
    fn a_second_reason_under_a_stop_joins_the_mask_and_records_the_new_reason() {
        let steps = run(&[Message::Stop, Message::OtaBegin]);
        assert_eq!(
            steps[1].published,
            Some(
                StopReasons::default()
                    .assert(StopReason::UserRequest)
                    .assert(StopReason::OtaUpdate)
            )
        );
        assert_eq!(
            steps[1].events,
            [REASON_ADDED],
            "mining stopped for the first reason, so the second records no stop"
        );
        assert_eq!(steps[0].commands, [Command::Stop]);
        assert!(
            steps[1].commands.is_empty(),
            "mining stopped for the first reason, so the second sends no stop"
        );
    }

    #[test]
    fn a_repeated_reason_publishes_the_same_mask_and_records_no_second_cause() {
        let steps = run(&[Message::Stop, Message::Stop]);
        assert_eq!(steps[1].published, steps[0].published);
        assert!(
            steps[1].events.is_empty(),
            "the reason is on already, so it records no second cause"
        );
        assert_eq!(steps[0].commands, [Command::Stop]);
        assert!(
            steps[1].commands.is_empty(),
            "mining is stopped already, so a repeat sends no stop"
        );
    }

    #[test]
    fn a_start_with_nothing_stopped_publishes_an_empty_mask_and_records_nothing() {
        let steps = run(&[Message::Start]);
        assert_eq!(steps[0].published, Some(StopReasons::default()));
        assert!(
            steps[0].events.is_empty(),
            "nothing was stopped, so no start is owed"
        );
        assert_eq!(
            steps[0].commands,
            [Command::Start],
            "the start still reaches a miner that parked itself"
        );
    }

    #[test]
    fn the_mask_reads_empty_before_the_manager_has_published() {
        let (_runner, manager) = Handle::take();
        assert!(manager.stop_reasons().is_empty());
    }

    #[test]
    fn the_handle_reads_the_reasons_the_manager_last_published() {
        let (mut runner, manager) = Handle::take();
        let (miner, mining) = ubos_mining::Handle::take();
        let mut task = pin!(run_manager(&mut runner, mining));

        send(manager, Message::Stop);
        send(manager, Message::OtaBegin);
        send(manager, Message::Start);
        settle(&mut task);

        assert_eq!(
            manager.stop_reasons(),
            StopReasons::default().assert(StopReason::OtaUpdate)
        );
        assert_eq!(
            mining_commands(&miner),
            [Command::Stop],
            "the update holds mining when the user starts, so no start is sent"
        );
    }

    #[test]
    fn a_scenario_longer_than_the_mining_queue_delivers_every_command_in_order() {
        let steps = run(&[Message::Stop, Message::Start].repeat(STOP_START_ROUNDS));
        for round in steps.chunks(2) {
            assert_eq!(round[0].commands, [Command::Stop]);
            assert_eq!(round[1].commands, [Command::Start]);
        }
    }
}
