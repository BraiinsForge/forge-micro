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

//! Tests for `SessionError::is_rejection`'s permanent/transient split,
//! and for how one session attempt reaches each side of it.

use super::*;
use crate::tests_doubles::BlockOnMock as _;
use rusty_fork::rusty_fork_test;

use crate::asic_session::AsicSession;
use crate::extension::NoExtension;
use crate::tests_doubles::{FailingClient, NullTransport};
use mining_protocol::SessionRejection;

#[test]
fn pool_refusals_are_rejections() {
    for cause in [
        SessionRejection::SubscribeRefused,
        SessionRejection::AuthorizeRefused,
    ] {
        let error = SessionError::<()>::Session(Error::SessionRejected(cause));
        assert!(error.is_rejection());
    }
    assert!(SessionError::<()>::Session(Error::AuthFailed).is_rejection());
}

#[test]
fn transient_failures_are_not_rejections() {
    assert!(!SessionError::<()>::Connect(()).is_rejection());
    for error in [Error::Transport, Error::Decode, Error::Adapter] {
        assert!(!SessionError::<()>::Session(error).is_rejection());
    }
}

/// The error of a connector that cannot reach its pool.
#[derive(Debug, PartialEq, Eq)]
struct Unreachable;

/// A connector that yields a transport or fails, as its field says.
struct ScriptedConnector {
    reachable: bool,
}

impl PoolConnector for ScriptedConnector {
    type Conn<'a> = NullTransport;
    type Error = Unreachable;

    async fn connect(&mut self) -> Result<Self::Conn<'_>, Self::Error> {
        if self.reachable {
            Ok(NullTransport)
        } else {
            Err(Unreachable)
        }
    }
}

/// Run one session attempt of a client whose pool refuses the
/// authorisation, over a scripted connector.
fn attempt(reachable: bool) -> (Result<(), SessionError<Unreachable>>, u32) {
    let asic: AsicSession = AsicSession::new();
    let mut state = StratumState::new(0);
    let mut client = FailingClient::new(Error::SessionRejected(SessionRejection::AuthorizeRefused));
    let result = run_stratum_session(
        &mut ScriptedConnector { reachable },
        &mut client,
        asic.pool_handle(0),
        &mut state,
        None,
        &mut NoExtension,
    )
    .block_on_mock();
    (result, client.handshakes)
}

rusty_fork_test! {
    // A connector that fails ends the attempt before any handshake, and the
    // failure reads as transient so the caller retries at the transport cadence.
    #[test]
    fn a_failed_connect_starts_no_session_and_is_not_a_rejection() {
        let (result, handshakes) = attempt(false);
        let error = result.expect_err("the connector failed");
        assert!(matches!(error, SessionError::Connect(Unreachable)));
        assert!(!error.is_rejection());
        assert_eq!(handshakes, 0);
    }
}

rusty_fork_test! {
    // A session the pool refuses over a connected transport surfaces as a
    // rejection, so the caller retries it at the slower cadence.
    #[test]
    fn a_refused_session_over_a_connected_transport_is_a_rejection() {
        let (result, handshakes) = attempt(true);
        let error = result.expect_err("the pool refused the session");
        assert!(matches!(
            error,
            SessionError::Session(Error::SessionRejected(SessionRejection::AuthorizeRefused))
        ));
        assert!(error.is_rejection());
        assert_eq!(handshakes, 1);
    }
}
