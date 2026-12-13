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

//! Stop reason types and bitmask type.
//!
//! Only `run_manager` writes the published mask, from the [`Message`]s
//! it receives, and every other task reads a copy. The dangerous
//! temperature flag of `ubos-thermal` and the missing temperature stop
//! of `ubos-mining` stop mining without passing through here.

use crate::message::Message;

#[cfg(test)]
#[path = "tests/stop.rs"]
mod tests;

ubos_events::cause! {
    /// Every condition that causes the manager to stop mining.
    ///
    /// Each variant maps to one bit in [`StopReasons`], and any non-empty
    /// mask means mining must be stopped; there is no observation-only stop
    /// reason. An event shows a reason as its word, and the variants only
    /// grow at the end, because a record stores the number of its word.
    #[cfg_attr(feature = "defmt", derive(defmt::Format))]
    pub enum StopReason {
        /// Operator-requested stop via `POST /api/system/stop`.
        UserRequest = "user_request",
        /// An over-the-air firmware update is in progress and is erasing flash.
        OtaUpdate = "ota_update",
    }
}

impl StopReason {
    /// The bit of this reason in [`StopReasons`].
    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// Live bitmask of active stop reasons. Positions are hidden behind the
/// `assert`/`clear`/`contains`/`is_empty` API, so a caller never
/// manipulates bits directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct StopReasons(u8);

impl StopReasons {
    /// Apply a `Message` to this mask, returning the new mask.
    #[must_use]
    pub(crate) fn apply(self, message: Message) -> Self {
        let (reason, asserted) = effect(message);
        if asserted {
            self.assert(reason)
        } else {
            self.clear(reason)
        }
    }

    /// Apply `message` and say what it asks of mining.
    ///
    /// A mask can only leave the empty state through a message that
    /// asserts a reason, so the reason of a stop is the one the message
    /// names.
    #[must_use]
    pub(crate) fn step(self, message: Message) -> (Self, Edge) {
        let after = self.apply(message);
        let (reason, asserted) = effect(message);
        let edge = match (self.is_empty(), after.is_empty()) {
            (true, false) => Edge::Stop(reason),
            (false, true) => Edge::Start,
            (true, true) if message == Message::Start => Edge::Wake,
            (false, false) if after != self && asserted => Edge::Added(reason),
            (false, false) if after != self => Edge::Cleared(reason),
            _ => Edge::Hold,
        };
        (after, edge)
    }

    /// The mask with `reason` set. A reason that is already set stays set.
    #[must_use]
    pub fn assert(self, reason: StopReason) -> Self {
        Self(self.0 | reason.bit())
    }

    /// The mask without `reason`. The other reasons keep mining stopped.
    #[must_use]
    pub fn clear(self, reason: StopReason) -> Self {
        Self(self.0 & !reason.bit())
    }

    /// True when mining may run.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when `reason` is one of the reasons that stop mining.
    #[must_use]
    pub fn contains(self, reason: StopReason) -> bool {
        self.0 & reason.bit() != 0
    }

    /// The highest-priority active reason, or `None` when the mask is
    /// empty. The order is `PRIORITY`. The overheat stop is
    /// the flag of `ubos-thermal`, and the API reports it in front of every
    /// reason in this mask.
    #[must_use]
    pub fn dominant(self) -> Option<StopReason> {
        PRIORITY.into_iter().find(|&r| self.contains(r))
    }
}

/// What a message asks of mining, given the mask before it and the mask
/// after it. The manager task carries each one out, so the decision is
/// a value a test can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    /// The first reason was asserted, and it is the cause of the stop.
    Stop(StopReason),
    /// The last reason cleared, so mining restarts.
    Start,
    /// A `Start` found nothing stopped. It still reaches mining, for a
    /// miner that stopped itself after a bring-up found no chain or
    /// after a chain failed.
    Wake,
    /// Mining stays stopped, and one more reason holds it.
    Added(StopReason),
    /// Mining stays stopped, and one reason holds it no longer.
    Cleared(StopReason),
    /// Mining and the mask stay as they are.
    Hold,
}

/// The one bit a message moves, and whether it asserts or clears it.
/// This is the whole of the manager's interpretation.
pub(crate) const fn effect(message: Message) -> (StopReason, bool) {
    match message {
        Message::OtaBegin => (StopReason::OtaUpdate, true),
        Message::OtaEnd => (StopReason::OtaUpdate, false),
        Message::Stop => (StopReason::UserRequest, true),
        Message::Start => (StopReason::UserRequest, false),
    }
}

/// Every [`StopReason`], most severe first, which is the order
/// [`StopReasons::dominant`] walks.
const PRIORITY: [StopReason; REASON_COUNT] = [StopReason::OtaUpdate, StopReason::UserRequest];

/// How many reasons exist. The match is exhaustive, so a new variant does
/// not compile until it is added here and the count moves with it, which
/// in turn fails [`PRIORITY`]'s array literal until the new reason is
/// ranked. A hand-written count would catch neither.
const REASON_COUNT: usize = match StopReason::UserRequest {
    StopReason::OtaUpdate | StopReason::UserRequest => 2,
};
