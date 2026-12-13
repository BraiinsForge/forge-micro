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

//! JSON-RPC envelope types for Stratum V1.

use serde::{Deserialize, Serialize};

use super::messages::{ClientReconnect, Notify, SetDifficulty, SetExtranonce, SetVersionMask};

#[cfg(test)]
#[path = "tests/rpc.rs"]
mod tests;

/// One parsed line from the pool.
// Notify<'a> contains heapless::Vec<&str, 32> which is inherently large.
// Boxing is not available in no_std/no_alloc context.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Rpc<'a> {
    /// A reply to a request of this client, matched by its `id`.
    Response(Response<'a>),
    /// A message the pool sends on its own.
    Notification(Notification<'a>),
}

/// A reply to one request. Exactly one of the result and the error is
/// `Some`.
#[derive(Debug)]
pub struct Response<'a> {
    /// The `id` of the request that this reply answers.
    pub id: u32,
    /// The raw JSON of the `result` field. The kind of the request decides
    /// how to read it.
    pub stratum_result: Option<&'a [u8]>,
    /// The error the pool reports. It wins when the line carries a result
    /// too.
    pub stratum_error: Option<StratumError<'a>>,
}

/// A message the pool pushes, one variant for each method.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Notification<'a> {
    /// A new job, from `mining.notify`.
    Notify(Notify<'a>),
    /// A new share difficulty, from `mining.set_difficulty`.
    SetDifficulty(SetDifficulty),
    /// A new version-rolling mask, from `mining.set_version_mask`.
    SetVersionMask(SetVersionMask),
    /// A new extranonce, from `mining.set_extranonce`.
    SetExtranonce(SetExtranonce<'a>),
    /// A keepalive from the pool, from `mining.ping`. The client answers
    /// with [`encode_ping_response`](crate::encode_ping_response).
    Ping {
        /// The `id` of the ping, which the response echoes.
        id: u32,
    },
    /// An order to move to another endpoint, from `client.reconnect`.
    ClientReconnect(ClientReconnect<'a>),
}

/// The error of a response: the code, the message and an optional detail.
/// The code is 20 when the pool sent a bare string in place of the array.
#[derive(Debug)]
pub struct StratumError<'a>(pub i32, pub &'a str, pub Option<&'a str>);

/// The Stratum V1 methods this crate names. The serde name of each
/// variant is its name on the wire.
#[derive(Serialize, Deserialize, Copy, Clone, PartialEq, Debug)]
pub enum Method {
    /// Sent by the client to open the session.
    #[serde(rename = "mining.subscribe")]
    Subscribe,
    /// Sent by the client to negotiate extensions.
    #[serde(rename = "mining.configure")]
    Configure,
    /// Sent by the client to log a worker in.
    #[serde(rename = "mining.authorize")]
    Authorize,
    /// Sent by the client with one share.
    #[serde(rename = "mining.submit")]
    Submit,
    /// Sent by the pool with a new job.
    #[serde(rename = "mining.notify")]
    Notify,
    /// Sent by the pool with a new share difficulty.
    #[serde(rename = "mining.set_difficulty")]
    SetDifficulty,
    /// Sent by the pool with a new version-rolling mask.
    #[serde(rename = "mining.set_version_mask")]
    SetVersionMask,
    /// Sent by the client to ask for `mining.set_extranonce` messages.
    #[serde(rename = "mining.extranonce.subscribe")]
    ExtranonceSubscribe,
    /// Sent by the pool with a new extranonce.
    #[serde(rename = "mining.set_extranonce")]
    SetExtranonce,
    /// Sent by the pool as a keepalive.
    #[serde(rename = "mining.ping")]
    Ping,
    /// Sent by the pool to move the client to another endpoint.
    #[serde(rename = "client.reconnect")]
    ClientReconnect,
}
