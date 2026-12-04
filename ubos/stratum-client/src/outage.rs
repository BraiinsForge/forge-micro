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

use core::mem::discriminant;

use embassy_time::Duration;

use mining_protocol::{Error, SessionRejection};
use ubos_logging::warn;

use crate::connector::{ConnectError, SessionError};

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

ubos_events::cause! {
    /// Why a session was lost. `Dns` and `Connect` happen before any
    /// session exists, so only a record of a failed connect carries them.
    /// The words only grow at the end, because a record stores the number
    /// of its word.
    pub enum LostCause {
        /// The host name did not resolve.
        Dns = "dns",
        /// The connection to the address failed.
        Connect = "connect",
        /// The transport failed after it connected.
        Transport = "transport",
        /// The pool sent data that the client could not use.
        Protocol = "protocol",
        /// The pool closed the session.
        Closed = "closed",
        /// A change of the config ended the session.
        Config = "config",
    }
}

ubos_events::cause! {
    /// What the pool refused. The words only grow at the end, because a
    /// record stores the number of its word.
    pub enum RefusalCause {
        /// The pool refused the subscribe request.
        Subscribe = "subscribe",
        /// The pool refused the user of the login.
        Authorize = "authorize",
        /// The pool refused the setup of the connection.
        SetupConnection = "setup_connection",
        /// The pool refused to open a channel.
        OpenChannel = "open_channel",
        /// The pool gave an extranonce that is too large.
        Extranonce = "extranonce",
        /// The pool gave no version rolling.
        VersionRolling = "version_rolling",
        /// The key of the pool failed the check.
        PoolKey = "pool_key",
    }
}

/// How a session ended, as the operator acts on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The pool answered and refused the session, so the operator
    /// corrects the login.
    Rejected(RefusalCause),
    /// The transport or the protocol failed, or the pool closed the
    /// session, so the operator looks at the network and the address.
    Lost(LostCause),
}

impl SessionEnd {
    /// The end that `result` of one session stands for.
    #[must_use]
    pub fn of(result: &Result<(), SessionError>) -> Self {
        match result {
            Ok(()) => Self::Lost(LostCause::Closed),
            Err(SessionError::Connect(ConnectError::Dns)) => Self::Lost(LostCause::Dns),
            Err(SessionError::Connect(ConnectError::Tcp)) => Self::Lost(LostCause::Connect),
            Err(SessionError::Session(error)) => match error {
                Error::Transport => Self::Lost(LostCause::Transport),
                Error::AuthFailed => Self::Rejected(RefusalCause::PoolKey),
                Error::SessionRejected(cause) => Self::Rejected(match cause {
                    SessionRejection::SubscribeRefused => RefusalCause::Subscribe,
                    SessionRejection::AuthorizeRefused => RefusalCause::Authorize,
                    SessionRejection::SetupConnectionError => RefusalCause::SetupConnection,
                    SessionRejection::OpenMiningChannelError => RefusalCause::OpenChannel,
                    SessionRejection::ExtranonceTooLarge => RefusalCause::Extranonce,
                    SessionRejection::VersionRollingRefused => RefusalCause::VersionRolling,
                }),
                Error::Busy
                | Error::BufferTooSmall
                | Error::Decode
                | Error::UnknownJobId
                | Error::NotImplemented
                | Error::Adapter => Self::Lost(LostCause::Protocol),
            },
        }
    }

    /// How long the reconnect loop waits before the next attempt. A
    /// refusal does not correct itself, so it waits longer.
    #[must_use]
    pub const fn retry_delay(self) -> Duration {
        match self {
            Self::Rejected(_) => SESSION_REJECTED_DELAY,
            Self::Lost(_) => RECONNECT_DELAY,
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
    list_empty: bool,
}

impl<K> Default for Outages<K> {
    fn default() -> Self {
        Self {
            reported: None,
            list_empty: false,
        }
    }
}

impl<K: Clone + PartialEq> Outages<K> {
    /// Record that a change of the config cut short a session that the
    /// log told as connected. The next failure of the pool then records
    /// again, because it is the pool going down.
    pub fn record_cut_short(&mut self, pool: u8) {
        self.reported = None;
        crate::events::pool_disconnected(pool, LostCause::Config);
    }

    /// Record that slot 0 has no entry. A config change that keeps the
    /// list empty records nothing.
    pub fn list_empty(&mut self) {
        if !self.list_empty {
            crate::events::pool_list_empty();
        }
        self.list_empty = true;
    }

    /// Note that the slot has an entry again, so the next empty list
    /// records.
    pub fn list_filled(&mut self) {
        self.list_empty = false;
    }

    /// Record that a session of `entry` that the log told as connected
    /// ended with `end`. The next failure of the pool then records again,
    /// because it is the pool going down.
    pub fn record_served(&mut self, pool: u8, entry: &K, end: SessionEnd) {
        self.reported = None;
        match end {
            SessionEnd::Lost(cause) => crate::events::pool_disconnected(pool, cause),
            SessionEnd::Rejected(_) => self.record(pool, entry, end),
        }
    }

    /// Record that a session of `entry` ended with `end`, as pool `pool`
    /// of the operator. A refusal after a refusal of the same entry
    /// records nothing, and a loss after a loss the same, because a dead
    /// pool whose cause changes with each attempt would fill the ring.
    pub fn record(&mut self, pool: u8, entry: &K, end: SessionEnd) {
        if matches!(&self.reported, Some((told, last))
            if told == entry && discriminant(last) == discriminant(&end))
        {
            return;
        }
        match end {
            SessionEnd::Rejected(cause) => {
                warn!("stratum-client: pool {} refused the session", pool);
                crate::events::pool_session_refused(pool, cause);
            }
            SessionEnd::Lost(cause) => {
                warn!("stratum-client: pool {} unreachable", pool);
                crate::events::pool_connect_failed(pool, cause);
            }
        }
        self.reported = Some((entry.clone(), end));
    }
}
