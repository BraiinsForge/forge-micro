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

//! The pool events of a reconnect loop: how a session ended, and one
//! event for each change of that, so a dead pool does not fill the ring.

use embassy_time::Duration;
use ubos_logging::warn;

use crate::connector::SessionError;

/// Delay between reconnect attempts when the TCP session drops or the
/// stratum loop returns. Same cadence for every board.
pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// Delay between reconnect attempts after the pool actively rejected
/// the session. A rejection such as an unknown user or failed auth
/// does not fix itself, and each SV2 attempt burns a full noise
/// handshake, so it retries far less often than a dropped transport.
pub const SESSION_REJECTED_DELAY: Duration = Duration::from_secs(30);

#[cfg(test)]
#[path = "tests/outage.rs"]
mod tests;

/// How a session ended, as the operator acts on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The pool answered and refused the session, so the operator
    /// corrects the login.
    Rejected,
    /// The transport or the protocol failed, or the pool closed the
    /// session, so the operator looks at the network and the address.
    Lost,
}

impl SessionEnd {
    /// The end that `result` of one session stands for.
    #[must_use]
    pub fn of(result: &Result<(), SessionError>) -> Self {
        match result {
            Err(error) if error.is_rejection() => Self::Rejected,
            _ => Self::Lost,
        }
    }

    /// How long the reconnect loop waits before the next attempt. A
    /// refusal does not correct itself, so it waits longer.
    #[must_use]
    pub const fn retry_delay(self) -> Duration {
        match self {
            Self::Rejected => SESSION_REJECTED_DELAY,
            Self::Lost => RECONNECT_DELAY,
        }
    }
}

/// The session ends of one pool slot that the event log already tells.
///
/// `K` is the pool entry of the slot. The entry is held and not a flag,
/// because an update of another section of the config must not record
/// the same pool again.
pub struct Outages<K> {
    reported: Option<(K, SessionEnd)>,
}

impl<K> Default for Outages<K> {
    fn default() -> Self {
        Self { reported: None }
    }
}

impl<K: Clone + PartialEq> Outages<K> {
    /// Forget the last event, because the session served a job and its
    /// end is the pool going down.
    pub fn served(&mut self) {
        self.reported = None;
    }

    /// Record that a session of `entry` ended with `end`, as pool `pool`
    /// of the operator. An end that the last event told of the same
    /// entry records nothing.
    pub fn record(&mut self, pool: u8, entry: &K, end: SessionEnd) {
        if matches!(&self.reported, Some((told, last)) if told == entry && *last == end) {
            return;
        }
        match end {
            SessionEnd::Rejected => {
                warn!("stratum-client: pool {} refused the session", pool);
                crate::events::pool_rejected(pool);
            }
            SessionEnd::Lost => {
                warn!("stratum-client: pool {} unreachable", pool);
                crate::events::pool_unreachable(pool);
            }
        }
        self.reported = Some((entry.clone(), end));
    }
}
