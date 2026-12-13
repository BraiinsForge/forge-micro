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

//! Stratum V1 wire message types and encoders.

use serde::Serialize;
use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::ser::{SerializeSeq, Serializer};

use core::fmt;

#[cfg(test)]
#[path = "tests/messages.rs"]
mod tests;

/// Upper bound on the merkle branch count of one `mining.notify`. A
/// branch of N hashes covers up to 2^N transactions, so no real block
/// reaches the bound.
pub const MAX_MERKLE_BRANCH_LEN: usize = 32;

/// The params of a `mining.notify`, borrowed from the line. Each string
/// is the text the pool sent, not yet decoded.
#[derive(PartialEq)]
pub struct Notify<'a> {
    /// The id the pool gives the job. A submit echoes it as text.
    pub job_id: &'a str,
    /// The previous block hash as 64 hex digits, in the word-swapped order
    /// of the V1 wire.
    pub prev_hash: &'a str,
    /// The hex of the coinbase bytes that stand before the extranonce.
    pub coin_base_1: &'a str,
    /// The hex of the coinbase bytes that stand after the extranonce.
    pub coin_base_2: &'a str,
    /// The merkle path of the coinbase, one hash of 64 hex digits for each
    /// level.
    pub merkle_branch: heapless::Vec<&'a str, MAX_MERKLE_BRANCH_LEN>,
    /// The block version as big-endian hex.
    pub version: &'a str,
    /// The compact target of the block as big-endian hex.
    pub bits: &'a str,
    /// The block time in Unix seconds as big-endian hex.
    pub time: &'a str,
    /// True when the pool drops every earlier job, so a share for one of
    /// them is stale.
    pub clean_jobs: bool,
}

impl fmt::Debug for Notify<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Notify")
            .field("job_id", &self.job_id)
            .field("prev_hash", &self.prev_hash)
            .field("clean_jobs", &self.clean_jobs)
            .finish()
    }
}

// Notify arrives as a 9-element JSON array.
// Borrow all string slices directly from the input buffer.
impl<'de: 'a, 'a> serde::Deserialize<'de> for Notify<'a> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct NotifyVisitor;

        impl<'de> Visitor<'de> for NotifyVisitor {
            type Value = Notify<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "9-element array [job_id, prev_hash, cb1, cb2, branches, ver, bits, time, clean]",
                )
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let job_id: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("job_id"))?;
                let prev_hash: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("prev_hash"))?;
                let coin_base_1: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("coin_base_1"))?;
                let coin_base_2: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("coin_base_2"))?;
                let merkle_branch: heapless::Vec<&str, MAX_MERKLE_BRANCH_LEN> = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("merkle_branch"))?;
                let version: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("version"))?;
                let bits: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("bits"))?;
                let time: &str = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("time"))?;
                let clean_jobs: bool = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::missing_field("clean_jobs"))?;
                Ok(Notify {
                    job_id,
                    prev_hash,
                    coin_base_1,
                    coin_base_2,
                    merkle_branch,
                    version,
                    bits,
                    time,
                    clean_jobs,
                })
            }
        }

        deserializer.deserialize_seq(NotifyVisitor)
    }
}

/// The params of a `mining.set_difficulty`. The value is the share
/// difficulty, where 1 stands for the target `0xFFFF * 2^208`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetDifficulty(pub f64);

/// The params of a `mining.set_version_mask`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetVersionMask {
    /// The version bits the miner may roll, parsed from the hex of the wire.
    pub mask: u32,
}

/// The params of a `mining.set_extranonce`, which replace the extranonce
/// of the session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetExtranonce<'a> {
    /// The new extranonce prefix as hex.
    pub extra_nonce_1: &'a str,
    /// The byte count of the extranonce that the miner rolls.
    pub extra_nonce_2_size: u8,
}

/// The params of a `client.reconnect`, which move the client to another
/// endpoint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientReconnect<'a> {
    /// The host name or the address to connect to.
    pub host: &'a str,
    /// The TCP port to connect to.
    pub port: u16,
    /// The delay before the new connection, in seconds.
    pub wait: u16,
}

/// The params of a `mining.subscribe` request.
#[derive(Debug)]
pub struct Subscribe<'a> {
    /// The name the client software gives itself. `None` goes on the wire
    /// as JSON `null`.
    pub agent_signature: Option<&'a str>,
    /// The extranonce prefix of an earlier session that the client asks to
    /// resume. `None` goes on the wire as JSON `null`.
    pub extra_nonce_1: Option<&'a str>,
}

/// The params of a `mining.configure` request.
#[derive(Debug)]
pub struct Configure<'a> {
    /// The names of the extensions the client asks for, such as
    /// `version-rolling`.
    pub features: &'a [&'a str],
    /// A JSON object with the parameters of the extensions, already
    /// encoded. The encoder embeds it verbatim.
    pub configure_map: &'a [u8],
}

/// The params of a `mining.authorize` request.
#[derive(Debug)]
pub struct Authorize<'a> {
    /// The worker name the pool credits the shares to.
    pub name: &'a str,
    /// The password of the worker, sent in the clear.
    pub password: &'a str,
}

/// The params of a `mining.submit` request for one share.
#[derive(Debug)]
pub struct Submit<'a> {
    /// The worker name that the session authorized.
    pub user_name: &'a str,
    /// The `job_id` of the notify the share belongs to, as the pool sent it.
    pub job_id: &'a str,
    /// The extranonce the miner rolled, as hex of `extra_nonce_2_size`
    /// bytes.
    pub extra_nonce_2: &'a str,
    /// The block time of the share as eight hex digits.
    pub time: &'a str,
    /// The nonce of the share as eight hex digits.
    pub nonce: &'a str,
    /// The version bits the miner rolled, as eight hex digits.
    pub version: &'a str,
}

/// The result of a `mining.subscribe`: the subscriptions as raw JSON, the
/// extranonce prefix as hex, and the byte count of the extranonce that
/// the miner rolls.
pub struct SubscribeResult<'a>(
    pub &'a [u8], // subscriptions — raw JSON slice
    pub &'a str,  // extra_nonce_1 (hex)
    pub u8,
);

impl fmt::Debug for SubscribeResult<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SubscribeResult")
            .field(&self.1)
            .field(&self.2)
            .finish()
    }
}

/// The result of a `mining.configure` as raw JSON.
/// [`parse_version_rolling_mask`](crate::parse_version_rolling_mask) reads
/// the mask from it.
pub struct ConfigureResult<'a>(pub &'a [u8]);

impl fmt::Debug for ConfigureResult<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ConfigureResult").finish()
    }
}

#[derive(Serialize)]
struct RequestEnvelope<P: Serialize> {
    id: u32,
    method: &'static str,
    params: P,
}

struct SubscribeParams<'a>(&'a Subscribe<'a>);

impl Serialize for SubscribeParams<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(2))?;
        seq.serialize_element(&self.0.agent_signature)?;
        seq.serialize_element(&self.0.extra_nonce_1)?;
        seq.end()
    }
}

struct AuthorizeParams<'a>(&'a Authorize<'a>);

impl Serialize for AuthorizeParams<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(2))?;
        seq.serialize_element(self.0.name)?;
        seq.serialize_element(self.0.password)?;
        seq.end()
    }
}

struct SubmitParams<'a>(&'a Submit<'a>);

impl Serialize for SubmitParams<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(6))?;
        seq.serialize_element(self.0.user_name)?;
        seq.serialize_element(self.0.job_id)?;
        seq.serialize_element(self.0.extra_nonce_2)?;
        seq.serialize_element(self.0.time)?;
        seq.serialize_element(self.0.nonce)?;
        seq.serialize_element(self.0.version)?;
        seq.end()
    }
}

/// Encode a `mining.subscribe` request into `buf`.
///
/// Params are `[agent_signature, extra_nonce_1]`. Returns the number of
/// bytes written, which includes the trailing newline that delimits a V1
/// message.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_subscribe(
    buf: &mut [u8],
    id: u32,
    msg: &Subscribe<'_>,
) -> Result<usize, crate::error::EncodeError> {
    let req = RequestEnvelope {
        id,
        method: "mining.subscribe",
        params: SubscribeParams(msg),
    };
    encode_with_serde(buf, &req)
}

/// Encode a `mining.authorize` request into `buf`.
///
/// Params are `[name, password]`. The password goes on the wire in the
/// clear, because V1 defines no other form for it. Returns the number of
/// bytes written, newline included.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_authorize(
    buf: &mut [u8],
    id: u32,
    msg: &Authorize<'_>,
) -> Result<usize, crate::error::EncodeError> {
    let req = RequestEnvelope {
        id,
        method: "mining.authorize",
        params: AuthorizeParams(msg),
    };
    encode_with_serde(buf, &req)
}

/// Encode a `mining.submit` request into `buf`.
///
/// Params are `[user_name, job_id, extra_nonce_2, time, nonce,
/// version]`, in that order, which is the order the pool reads them in.
/// Each of the last four is a hex string the caller has already
/// formatted, because the pool compares them as text. Returns the number
/// of bytes written, newline included.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_submit(
    buf: &mut [u8],
    id: u32,
    msg: &Submit<'_>,
) -> Result<usize, crate::error::EncodeError> {
    let req = RequestEnvelope {
        id,
        method: "mining.submit",
        params: SubmitParams(msg),
    };
    encode_with_serde(buf, &req)
}

/// Encode a `mining.extranonce.subscribe` request into `buf`.
///
/// Params are empty. Sending this asks the pool to push
/// `mining.set_extranonce` when it rotates the prefix, instead of
/// dropping the connection. Returns the number of bytes written, newline
/// included.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_extranonce_subscribe(
    buf: &mut [u8],
    id: u32,
) -> Result<usize, crate::error::EncodeError> {
    let req = RequestEnvelope::<[&str; 0]> {
        id,
        method: "mining.extranonce.subscribe",
        params: [],
    };
    encode_with_serde(buf, &req)
}

/// Encode a client-initiated `mining.ping` request into `buf`.
///
/// Params are empty. Returns the number of bytes written, newline
/// included. This is the request a client sends; the reply to a
/// pool-initiated ping is [`encode_ping_response`].
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_ping(buf: &mut [u8], id: u32) -> Result<usize, crate::error::EncodeError> {
    let req = RequestEnvelope::<[&str; 0]> {
        id,
        method: "mining.ping",
        params: [],
    };
    encode_with_serde(buf, &req)
}

/// Encode the reply to a pool-initiated `mining.ping` into `buf`.
///
/// The reply is `{"id":N,"result":null,"error":null}`. Returns the number
/// of bytes written, newline included.
///
/// The envelope is written by hand rather than through serde, because a
/// null `result` beside a null `error` is what the pool expects and
/// `serde-json-core` has no way to emit a raw null in a struct field.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the reply and its newline.
pub fn encode_ping_response(buf: &mut [u8], id: u32) -> Result<usize, crate::error::EncodeError> {
    let mut w = BufWriter::new(buf);
    w.emit(br#"{"id":"#)?;
    w.emit_u32(id)?;
    w.emit(br#","result":null,"error":null}"#)?;
    w.emit(b"\n")?;
    Ok(w.pos)
}

/// Encode a `mining.configure` request into `buf`.
///
/// Params are `[features, configure_map]`, where `features` is the list
/// of extension names and `configure_map` is the object carrying their
/// parameters. Returns the number of bytes written, newline included.
///
/// The envelope is written by hand, because `serde-json-core` has no
/// raw-value path and `configure_map` has to reach the wire as an object
/// rather than as a quoted string.
///
/// `msg.configure_map` is embedded verbatim and is not validated or
/// escaped here. A caller that puts anything but a well-formed JSON
/// object in it sends a malformed request.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) when
/// `buf` cannot hold the request and its newline.
pub fn encode_configure(
    buf: &mut [u8],
    id: u32,
    msg: &Configure<'_>,
) -> Result<usize, crate::error::EncodeError> {
    let mut w = BufWriter::new(buf);
    w.emit(br#"{"id":"#)?;
    w.emit_u32(id)?;
    w.emit(br#","method":"mining.configure","params":["#)?;
    w.emit(b"[")?;
    for (index, feat) in msg.features.iter().enumerate() {
        if index > 0 {
            w.emit(b",")?;
        }
        w.emit(b"\"")?;
        w.emit(feat.as_bytes())?;
        w.emit(b"\"")?;
    }
    w.emit(b"],")?;
    w.emit(msg.configure_map)?;
    w.emit(b"]}\n")?;
    Ok(w.pos)
}

/// Serialise `value` into `buf` and append the delimiting newline.
///
/// The shared tail of every encoder that has a serde shape. Returns the
/// number of bytes written, newline included.
///
/// # Errors
///
/// Returns [`EncodeError::BufferFull`](crate::error::EncodeError) both
/// when serde runs out of room and when the request fills `buf` exactly,
/// since the newline then has nowhere to go.
fn encode_with_serde<T: Serialize>(
    buf: &mut [u8],
    value: &T,
) -> Result<usize, crate::error::EncodeError> {
    let n =
        serde_json_core::to_slice(value, buf).map_err(|_| crate::error::EncodeError::BufferFull)?;
    if n >= buf.len() {
        return Err(crate::error::EncodeError::BufferFull);
    }
    buf[n] = b'\n';
    Ok(n + 1)
}

struct BufWriter<'b> {
    buf: &'b mut [u8],
    pos: usize,
}

impl<'b> BufWriter<'b> {
    fn new(buf: &'b mut [u8]) -> Self {
        BufWriter { buf, pos: 0 }
    }

    fn emit(&mut self, data: &[u8]) -> Result<(), crate::error::EncodeError> {
        let end = self.pos + data.len();
        if end > self.buf.len() {
            return Err(crate::error::EncodeError::BufferFull);
        }
        self.buf[self.pos..end].copy_from_slice(data);
        self.pos = end;
        Ok(())
    }

    fn emit_u32(&mut self, mut value: u32) -> Result<(), crate::error::EncodeError> {
        // u32::MAX is 4_294_967_295 — ten decimal digits, no sign.
        const MAX_U32_DECIMAL_DIGITS: usize = 10;
        let mut digits = [0u8; MAX_U32_DECIMAL_DIGITS];
        let mut len = 0;
        if value == 0 {
            return self.emit(b"0");
        }
        while value > 0 {
            // value % 10 is always 0-9, so the cast to u8 cannot truncate.
            #[allow(clippy::cast_possible_truncation)]
            let digit = b'0' + (value % 10) as u8;
            digits[len] = digit;
            value /= 10;
            len += 1;
        }
        digits[..len].reverse();
        self.emit(&digits[..len])
    }
}
