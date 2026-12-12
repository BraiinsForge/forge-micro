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

//! Chain presence: whether a hashboard connector answers enumeration,
//! and what the miner does about it.
//!
//! A machine can have more hashboard connectors than boards plugged
//! into them, so enumeration is a per-chain question rather than a
//! whole-machine one. [`transition`] is the pure decision table the
//! miner drives its enumeration loop with; it takes no I/O and holds
//! no state, so it is exhaustively testable without a chip.
//!
//! # Chain presence
//!
//! `Miner` resets and enumerates every chain at
//! the same time, each over its own UART. It records the result in the
//! `ChainStats` of that chain as a `ChainPresence`.
//!
//! The rustdoc of this crate holds the rules, in `src/`:
//!
//! | Rule | Item | File |
//! |------|------|------|
//! | What each presence means | `ChainPresence` | `stats/presence.rs` |
//! | The retry budget and what the miner does with each answer | `transition` and `ENUMERATE_ATTEMPTS` | `chain/presence.rs` |
//! | What one bring-up attempt does | `chain::Handle::bring_up` | `chain/handle.rs` |
//! | The wait between two attempts | `RETRY_SETTLE` | `chain/handle.rs` |
//!
//! Only a bring-up where no chain becomes present cuts the rail and starts
//! another cycle. One absent or faulted chain stops the machine, unless
//! the config allows a failed chain. See "The failed chain stop" in [`crate::miner`].
//!
//! The temperature read is part of the budget because the first die of a
//! chain is what starts that chain in the thermal task, which reads no
//! presence and knows a chain from its dies alone. A failed bring-up step
//! keeps the rule that a chain the tuner sees has one reading of its own
//! behind it. How the task measures the silence of a chain and when it
//! forgets a chain is the module doc of
//! `ubos/ubos-thermal/src/chain.rs`.
//!
//! A stop depends on the dies too. A rail cut ends the dies of every
//! chain, so a board whose chips are its thermometer becomes silent when
//! it stops. That silence is no fault, because a stopped board has
//! nothing powered. `ubos-mining` therefore reads the missing readings
//! as a fault only in `StartWork`, `Step` and `Settle`, after
//! `AwaitTemperature` saw a reading. The stop that follows ends the
//! readings of such a board, so it does not end by itself. See "The
//! missing temperature stop" in [`crate::miner`].
//!
//! ## Tolerance ends at bring-up
//!
//! The config field `miner.allow_failed_chains` lets the machine mine
//! without a chain that the bring-up did not find present. That tolerance
//! is a property of enumeration and of nothing after it. A
//! chain is written as `Present`, `Absent` or `Faulted` only by the
//! bring-up loop and by the rail cut, so once the machine is mining there
//! is no path that moves a chain out of the ramp. Two runtime faults
//! therefore take the whole machine down, with the field on or off:
//!
//! - **A chain that reported a die and goes silent.** The thermal task
//!   takes no dies while such a chain is silent for its budget. The chip
//!   filter then becomes empty. If the cooling PID follows the chips,
//!   thermal sets the missing PID temperature flag, and `ubos-mining`
//!   cuts the rail and stops. The other chains hash and stop with it,
//!   because an unread die is the greater risk. A chain that never
//!   reported a die is not watched.
//!
//!   The stop stays until the operator clears it. See "The missing
//!   temperature stop" in [`crate::miner`].
//! - **A present chain that refuses a ramp step.** The plan executor
//!   reports the first error, so the miner cuts the rail and retries the
//!   whole bring-up. A persistent frequency-command failure therefore
//!   stops the other chains too.
//!
//! Giving the miner a way to demote a chain after bring-up is the work
//! this needs, and it is not done.
//!
//! The PSU rail is shared, but each chain has its own frequency record and plan entry.
//! Both policies move all present chains toward one frequency.
//! The fastest chain limits the shared voltage along the `V^2 * f` curve.
//! The executor ignores plan entries for absent and faulted connectors.

#[cfg(test)]
#[path = "tests/presence.rs"]
mod tests;

use crate::stats::ChainPresence;

/// Reset and enumerate attempts a chain gets before its answer is
/// treated as final.
pub const ENUMERATE_ATTEMPTS: u8 = 3;

/// What the miner does next after one reset-and-enumerate attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Keep bringing the machine up with this chain in its new state.
    Continue,
    /// Put this chain back in reset and leave it out of the ramp.
    Park,
    /// Reset and enumerate this chain again.
    Retry,
}

/// Decide a chain's presence and what to do next, given the chip count
/// `found` on this attempt, the board's `expected` chip count, and the
/// 1-based `attempt` number this call represents.
///
/// A chain passes only on the count its descriptor claims. Every other
/// answer is retried up to [`ENUMERATE_ATTEMPTS`], zero chips included,
/// because a receive error in the enumerate window leaves a populated
/// chain as mute as an empty connector and only the budget bounds the
/// mistake either way.
///
/// A parked chain is `Absent` when its last answer was nothing at all
/// and `Faulted` when it was a count that is not the expected one.
///
/// A zero `expected` is a descriptor that claims no chips, so the empty
/// answer reads as the absent connector it is and parks at once, no
/// retry being able to change it.
#[must_use]
pub fn transition(found: u8, expected: u8, attempt: u8) -> (ChainPresence, Action) {
    if expected == 0 {
        return (ChainPresence::Absent, Action::Park);
    }
    if found == expected {
        return (ChainPresence::Present { chips: found }, Action::Continue);
    }
    if attempt < ENUMERATE_ATTEMPTS {
        return (ChainPresence::Unknown, Action::Retry);
    }
    if found == 0 {
        return (ChainPresence::Absent, Action::Park);
    }
    (ChainPresence::Faulted { found }, Action::Park)
}

/// Decide what to do after a chain that enumerated `found` chips, the
/// expected count, refused its safe-boot configuration on the 1-based
/// `attempt`.
///
/// The chain gets the same [`ENUMERATE_ATTEMPTS`] budget a short count
/// does, because a refused baud switch or register write after a good
/// enumeration is the same class of transient glitch. On the last
/// attempt it is parked as `Faulted`, carrying the count it answered.
#[must_use]
pub fn configure_failed(found: u8, attempt: u8) -> (ChainPresence, Action) {
    if attempt < ENUMERATE_ATTEMPTS {
        (ChainPresence::Unknown, Action::Retry)
    } else {
        (ChainPresence::Faulted { found }, Action::Park)
    }
}
