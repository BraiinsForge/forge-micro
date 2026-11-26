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

//! Integration tests for `StratumV1Client` connect+drive paths
//! using an in-memory tokio duplex as the transport.

extern crate std;

use std::vec::Vec;

use super::*;

use crate::Sv1Config;
use crate::state::PendingRequestKind;
use embedded_io_adapters::tokio_1::FromTokio;
use mining_protocol::{
    Error, JobId, MiningClient, MiningClientVisitor, MiningJob, SessionRejection, SessionUpdate,
    Share, SubmitResult,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn test_config() -> Sv1Config {
    Sv1Config::new("alice.worker1", "x").expect("test fixture: user/password fit Sv1Config buffer")
}

#[test]
fn configure_request_mask_matches_protocol_constant() {
    // CONFIGURE_MAP hard-codes the version-rolling mask as a JSON
    // string; it must stay equal to the protocol-wide BIP320 constant.
    let expected = std::format!(
        "\"version-rolling.mask\":\"{:08x}\"",
        mining_protocol::BIP320_VERSION_MASK
    );
    let body = std::str::from_utf8(CONFIGURE_MAP).expect("CONFIGURE_MAP is ASCII JSON");
    assert!(
        body.contains(&expected),
        "CONFIGURE_MAP {body} must embed {expected}"
    );
}

// The request carries the BIP310 parameter object with flat dotted
// keys: one pool rejects the nested form as an illegal parameter and
// another answers it with version rolling off.
#[test]
fn configure_request_uses_bip310_parameters() {
    let mut buf = [0u8; ENCODE_BUFFER_BYTES];
    let configure = Configure {
        features: &["version-rolling"],
        configure_map: CONFIGURE_MAP,
    };
    let len = encode_configure(&mut buf, 1, &configure).expect("configure fits the buffer");
    assert_eq!(
        &buf[..len],
        &br#"{"id":1,"method":"mining.configure","params":[["version-rolling"],{"version-rolling.mask":"1fffe000","version-rolling.min-bit-count":2}]}
"#[..],
    );
}

/// Spy visitor that records observable parameters so tests can
/// assert on what dispatch produced.
#[derive(Default)]
struct RecordingVisitor {
    new_jobs: u32,
    submit_results: u32,
    accepted_work: Vec<u64>,
    rejected_work: Vec<u64>,
    session_updates: u32,
    last_target: Option<[u8; 32]>,
    last_version_mask: Option<u32>,
    last_extranonce_2_size: Option<u8>,
    last_clean_jobs: Option<bool>,
    last_job_version: Option<u32>,
    last_prefix: Option<Vec<u8>>,
    accepted_count: Option<u32>,
    rejection: Option<Rejection>,
    reconnect: Option<Reconnect>,
}

/// The cause a pool gave for a rejected share.
#[derive(Debug, PartialEq)]
struct Rejection {
    code: Option<u32>,
    message: Option<std::string::String>,
}

/// Where and when a pool asked the client to reconnect.
#[derive(Debug, PartialEq)]
struct Reconnect {
    host: std::string::String,
    port: u16,
    wait_seconds: u16,
}

impl MiningClientVisitor for RecordingVisitor {
    fn visit_new_job(&mut self, job: MiningJob<'_>) {
        self.new_jobs += 1;
        self.last_clean_jobs = Some(job.clean_jobs);
        self.last_job_version = Some(job.version);
        self.last_extranonce_2_size = Some(job.extranonce_2_size);
    }
    fn visit_submit_result(&mut self, result: SubmitResult<'_>) {
        self.submit_results += 1;
        match result {
            SubmitResult::Accepted { count, work } => {
                self.accepted_work.push(work);
                self.accepted_count = Some(count);
            }
            SubmitResult::Rejected {
                error_code,
                error_message,
                work,
            } => {
                self.rejected_work.push(work);
                self.rejection = Some(Rejection {
                    code: error_code,
                    message: error_message.map(Into::into),
                });
            }
        }
    }
    fn visit_session_update(&mut self, update: SessionUpdate<'_>) {
        self.session_updates += 1;
        match update {
            SessionUpdate::SetTarget(target) => self.last_target = Some(*target),
            SessionUpdate::SetVersionMask(mask) => self.last_version_mask = Some(mask),
            SessionUpdate::SetExtranonce { prefix, en2_size } => {
                self.last_prefix = Some(prefix.to_vec());
                self.last_extranonce_2_size = Some(en2_size);
            }
            SessionUpdate::Reconnect {
                host,
                port,
                wait_seconds,
            } => {
                self.reconnect = Some(Reconnect {
                    host: host.into(),
                    port,
                    wait_seconds,
                });
            }
        }
    }
}

/// Drive once against `b`'s payload, then dispatch into `visitor`.
async fn pump_one(client: &mut StratumV1Client<'_>, payload: &[u8]) -> RecordingVisitor {
    let (a, mut b) = tokio::io::duplex(8192);
    let mut a_io = FromTokio::new(a);
    let payload_owned: Vec<u8> = payload.to_vec();
    tokio::spawn(async move {
        let _ = b.write_all(&payload_owned).await;
        let _ = b.write_all(b"\n").await;
    });
    client.drive(&mut a_io).await.expect("drive ok");
    let mut visitor = RecordingVisitor::default();
    client.accept(&mut visitor);
    visitor
}

#[tokio::test]
async fn connect_pipelines_handshake_messages() {
    let (a, b) = tokio::io::duplex(4096);
    let mut a_io = FromTokio::new(a);
    let mut b_io = b;

    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    client
        .connect(&mut a_io)
        .await
        .expect("connect must succeed against a writable pipe");

    let mut received = [0u8; 4096];
    let n = b_io.read(&mut received).await.expect("read");
    let bytes = &received[..n];

    let request_lines: Vec<&[u8]> = bytes
        .split(|byte: &u8| *byte == b'\n')
        .filter(|chunk: &&[u8]| !chunk.is_empty())
        .collect();
    assert_eq!(
        request_lines.len(),
        3,
        "expected configure, subscribe, authorize"
    );

    let configure = core::str::from_utf8(request_lines[0]).expect("utf-8");
    assert!(
        configure.contains("\"method\":\"mining.configure\""),
        "{configure}"
    );
    assert!(configure.contains("\"id\":1"), "{configure}");
    assert!(
        configure.contains("\"version-rolling\""),
        "configure must request version-rolling: {configure}"
    );

    let subscribe = core::str::from_utf8(request_lines[1]).expect("utf-8");
    assert!(
        subscribe.contains("\"method\":\"mining.subscribe\""),
        "{subscribe}"
    );
    assert!(subscribe.contains("\"id\":2"), "{subscribe}");

    let authorize = core::str::from_utf8(request_lines[2]).expect("utf-8");
    assert!(
        authorize.contains("\"method\":\"mining.authorize\""),
        "{authorize}"
    );
    assert!(authorize.contains("\"id\":3"), "{authorize}");
    assert!(
        authorize.contains("alice.worker1"),
        "authorize must carry the configured user: {authorize}"
    );
}

#[tokio::test]
async fn drive_propagates_transport_close_as_error() {
    let (a, b) = tokio::io::duplex(4096);
    let mut a_io = FromTokio::new(a);
    drop(b);

    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let err = client
        .drive(&mut a_io)
        .await
        .expect_err("closed pipe must error");
    assert!(matches!(err, Error::Transport));
}

#[tokio::test]
async fn accept_dispatches_set_difficulty_as_set_target() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = pump_one(
        &mut client,
        br#"{"id":null,"method":"mining.set_difficulty","params":[1024]}"#,
    )
    .await;

    assert_eq!(visitor.session_updates, 1);
    let target = visitor.last_target.expect("target recorded");
    // diff > 0 means the target is neither all-zero nor all-FF.
    assert!(target.iter().any(|byte| *byte != 0));
    assert!(target.iter().any(|byte| *byte != 0xFF));
}

#[tokio::test]
async fn accept_dispatches_set_version_mask() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = pump_one(
        &mut client,
        br#"{"id":null,"method":"mining.set_version_mask","params":["1fffe000"]}"#,
    )
    .await;
    assert_eq!(visitor.session_updates, 1);
    assert_eq!(visitor.last_version_mask, Some(0x1fff_e000));
}

/// Feed `payload` as the reply to a pending `mining.configure`.
async fn accept_configure_reply(
    client: &mut StratumV1Client<'_>,
    payload: &str,
) -> RecordingVisitor {
    let configure_id = client.register_pending(PendingRequestKind::Configure);
    let line = payload.replace("{id}", &std::format!("{configure_id}"));
    pump_one(client, line.as_bytes()).await
}

#[tokio::test]
async fn configure_grant_sets_the_version_mask() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = accept_configure_reply(
        &mut client,
        r#"{"id":{id},"result":{"version-rolling":true,"version-rolling.mask":"1fffe000"},"error":null}"#,
    )
    .await;
    assert_eq!(visitor.last_version_mask, Some(0x1fff_e000));
}

// The three ways pools refuse version rolling all end the session:
// an error with a `false` result, rolling switched off, and a zero mask.
#[tokio::test]
async fn configure_refusal_ends_the_session() {
    for reply in [
        r#"{"id":{id},"result":false,"error":[27,"Illegal parameter",null]}"#,
        r#"{"id":{id},"result":{"version-rolling":false},"error":null}"#,
        r#"{"id":{id},"result":{"version-rolling":true,"version-rolling.mask":"00000000"},"error":null}"#,
    ] {
        let config = test_config();
        let mut client = StratumV1Client::new(&config);
        let visitor = accept_configure_reply(&mut client, reply).await;
        assert_eq!(visitor.last_version_mask, None, "{reply}");
        // A rejected session reports its cause before touching the pipe.
        let (a, _b) = tokio::io::duplex(64);
        let result = client.drive(&mut FromTokio::new(a)).await;
        assert!(
            matches!(
                result,
                Err(Error::SessionRejected(
                    SessionRejection::VersionRollingRefused
                ))
            ),
            "{reply}: {result:?}"
        );
    }
}

#[tokio::test]
async fn accept_dispatches_subscribe_response_as_set_extranonce() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let visitor = pump_one(&mut client, payload.as_bytes()).await;
    assert_eq!(visitor.session_updates, 1);
    assert_eq!(visitor.last_extranonce_2_size, Some(4));
}

#[tokio::test]
async fn accept_dispatches_notify_as_new_job() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);

    // Prime extranonce_1 / extranonce_2_size so the notify can build
    // a complete MiningJob.
    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let subscribe_payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let _ = pump_one(&mut client, subscribe_payload.as_bytes()).await;

    let notify = build_notify_line(true);
    let visitor = pump_one(&mut client, notify.as_bytes()).await;
    assert_eq!(visitor.new_jobs, 1);
    assert_eq!(visitor.last_clean_jobs, Some(true));
    assert_eq!(visitor.last_job_version, Some(0x2000_0004));
    assert_eq!(visitor.last_extranonce_2_size, Some(4));
}

#[tokio::test]
async fn submit_rejects_unknown_job_id() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let share = Share {
        id: JobId(999),
        nonce: 0,
        ntime: 0,
        version_bits: 0,
        extranonce_2: &[],
    };
    assert!(matches!(client.submit(&share), Err(Error::UnknownJobId),));
}

#[tokio::test]
async fn submit_encodes_mining_submit_with_wire_job_id() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);

    // Prime extranonce_1 / extranonce_2_size and a JobId mapping by
    // pumping a subscribe response and a notify.
    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let subscribe_payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let _ = pump_one(&mut client, subscribe_payload.as_bytes()).await;
    let visitor = pump_one(&mut client, build_notify_line(false).as_bytes()).await;
    assert_eq!(visitor.new_jobs, 1);

    // The first job allocated by the adapter is JobId(0).
    let share = Share {
        id: JobId(0),
        nonce: 0xdead_beef,
        ntime: 0x6044_9522,
        version_bits: 0,
        extranonce_2: &[0xaa, 0xbb, 0xcc, 0xdd],
    };
    client
        .submit(&share)
        .expect("submit must accept the known JobId");

    // A completed submit wakes the caller without a pool reply.
    let (a, mut b) = tokio::io::duplex(4096);
    let mut a_io = FromTokio::new(a);
    assert_eq!(client.submit(&share), Err(Error::Busy));
    assert_eq!(
        client.drive(&mut a_io).await,
        Ok(DriveEvent::OutboundFlushed)
    );

    let mut received = [0u8; 4096];
    let n = b.read(&mut received).await.expect("read");
    let bytes = core::str::from_utf8(&received[..n]).expect("utf-8");

    assert!(bytes.contains("\"method\":\"mining.submit\""), "{bytes}");
    assert!(
        bytes.contains(&std::format!("\"{NOTIFY_JOB_ID}\"")),
        "wire job_id must round-trip: {bytes}"
    );
    assert!(bytes.contains("\"aabbccdd\""), "extranonce_2 hex: {bytes}");
    assert!(bytes.contains("\"deadbeef\""), "nonce hex: {bytes}");
}

/// Queue one submit at pool difficulty 1024, flush it, and answer it
/// with `reply`, which is built from the submit id.
async fn answer_submit(reply: fn(u32) -> std::string::String) -> RecordingVisitor {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let _ = pump_one(
        &mut client,
        br#"{"id":null,"method":"mining.set_difficulty","params":[1024]}"#,
    )
    .await;
    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let subscribe_payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let _ = pump_one(&mut client, subscribe_payload.as_bytes()).await;
    let _ = pump_one(&mut client, build_notify_line(false).as_bytes()).await;

    let share = Share {
        id: JobId(0),
        nonce: 1,
        ntime: 1,
        version_bits: 0,
        extranonce_2: &[0, 0, 0, 0],
    };
    client.submit(&share).expect("submit queues");
    let (a, _b) = tokio::io::duplex(4096);
    let mut a_io = FromTokio::new(a);
    assert_eq!(
        client.drive(&mut a_io).await,
        Ok(DriveEvent::OutboundFlushed)
    );
    pump_one(&mut client, reply(subscribe_id + 1).as_bytes()).await
}

#[tokio::test]
async fn accepted_submit_carries_the_pool_difficulty_as_work() {
    let visitor =
        answer_submit(|id| std::format!(r#"{{"id":{id},"result":true,"error":null}}"#)).await;
    assert_eq!(visitor.accepted_work, [1024]);
    assert_eq!(visitor.rejected_work, [] as [u64; 0]);
}

#[tokio::test]
async fn rejected_submit_carries_the_pool_difficulty_as_work() {
    let visitor = answer_submit(|id| {
        std::format!(r#"{{"id":{id},"result":null,"error":[23,"Low difficulty share",null]}}"#)
    })
    .await;
    assert_eq!(visitor.rejected_work, [1024]);
    assert_eq!(visitor.accepted_work, [] as [u64; 0]);
}

#[tokio::test]
async fn accept_dispatches_notify_with_coinbase_2_between_512_and_1024_bytes() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);

    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let subscribe_payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let _ = pump_one(&mut client, subscribe_payload.as_bytes()).await;

    let notify = build_notify_line_with_coinbase_2_len(true, 600);
    let visitor = pump_one(&mut client, notify.as_bytes()).await;
    assert_eq!(visitor.new_jobs, 1);
}

#[tokio::test]
async fn accept_drops_notify_with_coinbase_2_over_1024_bytes() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);

    let subscribe_id = client.register_pending(PendingRequestKind::Subscribe);
    let subscribe_payload = std::format!(
        r#"{{"id":{subscribe_id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":null}}"#,
    );
    let _ = pump_one(&mut client, subscribe_payload.as_bytes()).await;

    let notify = build_notify_line_with_coinbase_2_len(true, 1025);
    let visitor = pump_one(&mut client, notify.as_bytes()).await;
    assert_eq!(visitor.new_jobs, 0);
}

/// Like `build_notify_line`, but pads `coinbase_2` to exactly
/// `coinbase_2_bytes` bytes by repeating a two-byte hex pattern, so
/// tests can probe `MAX_COINBASE_PART` boundaries without a
/// semantically valid coinbase.
fn build_notify_line_with_coinbase_2_len(
    clean_jobs: bool,
    coinbase_2_bytes: usize,
) -> std::string::String {
    let merkle = "[\"ae23055e00f0f697cc3640124812d96d4fe8bdfa03484c1c638ce5a1c0e9aa81\"]";
    let coinbase_1 = "01000000010000000000000000000000000000000000000000000000000000000000000000ffffffff4b03a5020cfabe6d6d379ae882651f6469f2ed6b8b40a4f9a4b41fd838a3ad6de8cba775f4e8f1d3080100000000000000";
    let coinbase_2: std::string::String = "ab".repeat(coinbase_2_bytes);
    let prev_hash = "ef4b9a48c7986466de4adc002f7337a6e121bc43000376ea0000000000000000";
    let clean = if clean_jobs { "true" } else { "false" };
    std::format!(
        r#"{{"id":null,"method":"mining.notify","params":["{NOTIFY_JOB_ID}","{prev_hash}","{coinbase_1}","{coinbase_2}",{merkle},"20000004","1705c739","64495522",{clean}]}}"#
    )
}

/// Real-pool notify shape with a 12-branch merkle path. Borrowed
/// from the parser test fixtures.
fn build_notify_line(clean_jobs: bool) -> std::string::String {
    let merkle = "[\"ae23055e00f0f697cc3640124812d96d4fe8bdfa03484c1c638ce5a1c0e9aa81\",\
        \"980fb87cb61021dd7afd314fcb0dabd096f3d56a7377f6f320684652e7410a21\",\
        \"a52e9868343c55ce405be8971ff340f562ae9ab6353f07140d01666180e19b52\",\
        \"7435bdfa004e603953b2ed39f118803934d9cf17b06d979ceb682f2251bafac2\",\
        \"2a91f061a22d27cb8f44eea79938fb241ebeb359891aa907f05ffde7ed44e52e\",\
        \"302401f80eb5e958155135e25200bb8ea181ad2d05e804a531c7314d86403cdc\",\
        \"318ecb6161eb9b4cfd802bd730e2d36c167ddf102e70aa7b4158e2870dd47392\",\
        \"1114332a9858e0cf84b2425bb1e59eaabf91dd102d114aa443d57fc1b3beb0c9\",\
        \"f43f38095c810613ed795a44d9fab02ff25269706f454885db9be05cdf9c06e1\",\
        \"3e2fc26b27fddc39668b59099cd9635761bb72ed92404204e12bdff08b16fb75\",\
        \"463c19427286342120039a83218fa87ce45448e246895abac11fff0036076758\",\
        \"03d287f655813e540ddb9c4e7aeb922478662b0f5d8e9d0cbd564b20146bab76\"]";
    let coinbase_1 = "01000000010000000000000000000000000000000000000000000000000000000000000000ffffffff4b03a5020cfabe6d6d379ae882651f6469f2ed6b8b40a4f9a4b41fd838a3ad6de8cba775f4e8f1d3080100000000000000";
    let coinbase_2 = "41903d4c1b2f736c7573682f0000000003ca890d27000000001976a9147c154ed1dc59609e3d26abb2df2ea3d587cd8c4188ac00000000000000002c6a4c2952534b424c4f434b3a4cb4cb2ddfc37c41baf5ef6b6b4899e3253a8f1dfc7e5dd68a5b5b27005014ef0000000000000000266a24aa21a9ed5caa249f1af9fbf71c986fea8e076ca34ae3514fb2f86400561b28c7b15949bf00000000";
    let prev_hash = "ef4b9a48c7986466de4adc002f7337a6e121bc43000376ea0000000000000000";
    let clean = if clean_jobs { "true" } else { "false" };
    std::format!(
        r#"{{"id":null,"method":"mining.notify","params":["{NOTIFY_JOB_ID}","{prev_hash}","{coinbase_1}","{coinbase_2}",{merkle},"20000004","1705c739","64495522",{clean}]}}"#
    )
}

/// The difficulty a pending submit in these tests was made at.
const SUBMIT_DIFFICULTY: u64 = 1024;

/// Feed `payload` as the reply to a pending request of `kind`.
async fn accept_reply(
    client: &mut StratumV1Client<'_>,
    kind: PendingRequestKind,
    payload: &str,
) -> RecordingVisitor {
    let id = client.register_pending(kind);
    let line = payload.replace("{id}", &std::format!("{id}"));
    pump_one(client, line.as_bytes()).await
}

/// The cause the session was ended for, or `None` while it goes on.
fn rejection(client: &StratumV1Client<'_>) -> Option<SessionRejection> {
    match client.state {
        V1State::Rejected(cause) => Some(cause),
        V1State::Active => None,
    }
}

#[tokio::test]
async fn an_accepted_submit_reports_one_share_at_the_difficulty_it_was_made_at() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = accept_reply(
        &mut client,
        PendingRequestKind::Submit {
            pool_difficulty: SUBMIT_DIFFICULTY,
        },
        r#"{"id":{id},"result":true,"error":null}"#,
    )
    .await;
    assert_eq!(visitor.submit_results, 1);
    assert_eq!(visitor.accepted_count, Some(1));
    assert_eq!(visitor.accepted_work, [SUBMIT_DIFFICULTY]);
    assert_eq!(visitor.rejection, None);
    assert_eq!(rejection(&client), None);
}

#[tokio::test]
async fn a_rejected_submit_reports_the_code_and_message_of_the_pool() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = accept_reply(
        &mut client,
        PendingRequestKind::Submit {
            pool_difficulty: SUBMIT_DIFFICULTY,
        },
        r#"{"id":{id},"result":null,"error":[23,"Low difficulty share",null]}"#,
    )
    .await;
    assert_eq!(visitor.accepted_count, None);
    assert_eq!(
        visitor.rejection,
        Some(Rejection {
            code: Some(23),
            message: Some("Low difficulty share".into()),
        })
    );
    // A rejected share is the pool's verdict on one share and the session goes on.
    assert_eq!(rejection(&client), None);
}

// A `false` result without an error object is a rejection with no cause,
// and a negative error code has no unsigned form to report.
#[tokio::test]
async fn a_rejected_submit_without_a_usable_code_reports_none() {
    for (reply, expected) in [
        (
            r#"{"id":{id},"result":false,"error":null}"#,
            Rejection {
                code: None,
                message: None,
            },
        ),
        (
            r#"{"id":{id},"result":null,"error":[-1,"Stale",null]}"#,
            Rejection {
                code: None,
                message: Some("Stale".into()),
            },
        ),
    ] {
        let config = test_config();
        let mut client = StratumV1Client::new(&config);
        let visitor = accept_reply(
            &mut client,
            PendingRequestKind::Submit {
                pool_difficulty: SUBMIT_DIFFICULTY,
            },
            reply,
        )
        .await;
        assert_eq!(visitor.accepted_count, None, "{reply}");
        assert_eq!(visitor.rejection, Some(expected), "{reply}");
    }
}

// A reply is matched to its request once, so a second reply with the same
// id counts no second share.
#[tokio::test]
async fn a_reply_for_an_id_nothing_waits_for_is_dropped() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let submit_id = client.register_pending(PendingRequestKind::Submit {
        pool_difficulty: SUBMIT_DIFFICULTY,
    });
    let reply = std::format!(r#"{{"id":{submit_id},"result":true,"error":null}}"#);
    let first = pump_one(&mut client, reply.as_bytes()).await;
    assert_eq!(first.submit_results, 1);

    let second = pump_one(&mut client, reply.as_bytes()).await;
    assert_eq!(second.submit_results, 0);
    assert_eq!(second.session_updates, 0);
    assert_eq!(rejection(&client), None);
}

// A changed extranonce reaches the visitor and every later job, because
// a share built on the old one hashes a coinbase the pool does not hold.
#[tokio::test]
async fn set_extranonce_changes_the_prefix_and_the_size_later_jobs_carry() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = pump_one(
        &mut client,
        br#"{"id":null,"method":"mining.set_extranonce","params":["cafe",6]}"#,
    )
    .await;
    assert_eq!(visitor.session_updates, 1);
    assert_eq!(visitor.last_prefix.as_deref(), Some(&[0xca, 0xfe][..]));
    assert_eq!(visitor.last_extranonce_2_size, Some(6));

    let job = pump_one(&mut client, build_notify_line(false).as_bytes()).await;
    assert_eq!(job.new_jobs, 1);
    assert_eq!(job.last_extranonce_2_size, Some(6));
}

#[tokio::test]
async fn set_extranonce_past_the_share_buffer_ends_the_session() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let line = std::format!(
        r#"{{"id":null,"method":"mining.set_extranonce","params":["cafe",{}]}}"#,
        MAX_EXTRANONCE_2 + 1
    );
    let visitor = pump_one(&mut client, line.as_bytes()).await;
    assert_eq!(visitor.session_updates, 0);
    assert_eq!(
        rejection(&client),
        Some(SessionRejection::ExtranonceTooLarge)
    );
}

#[tokio::test]
async fn a_subscribe_reply_past_the_share_buffer_ends_the_session() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let reply = std::format!(
        r#"{{"id":{{id}},"result":[[["mining.notify","abc"]],"deadbeef",{}],"error":null}}"#,
        MAX_EXTRANONCE_2 + 1
    );
    let visitor = accept_reply(&mut client, PendingRequestKind::Subscribe, &reply).await;
    assert_eq!(visitor.session_updates, 0);
    assert_eq!(
        rejection(&client),
        Some(SessionRejection::ExtranonceTooLarge)
    );
}

#[tokio::test]
async fn a_refused_subscribe_ends_the_session() {
    for reply in [
        r#"{"id":{id},"result":null,"error":[20,"Not supported",null]}"#,
        r#"{"id":{id},"result":[[["mining.notify","abc"]],"deadbeef",4],"error":[20,"Not supported",null]}"#,
    ] {
        let config = test_config();
        let mut client = StratumV1Client::new(&config);
        let visitor = accept_reply(&mut client, PendingRequestKind::Subscribe, reply).await;
        assert_eq!(visitor.session_updates, 0, "{reply}");
        assert_eq!(
            rejection(&client),
            Some(SessionRejection::SubscribeRefused),
            "{reply}"
        );
    }
}

// An error object and a `false` result both mean the pool takes no share
// from this worker, so either one ends the session.
#[tokio::test]
async fn a_refused_authorize_ends_the_session() {
    for reply in [
        r#"{"id":{id},"result":null,"error":[24,"Unauthorized worker",null]}"#,
        r#"{"id":{id},"result":false,"error":null}"#,
    ] {
        let config = test_config();
        let mut client = StratumV1Client::new(&config);
        let _ = accept_reply(&mut client, PendingRequestKind::Authorize, reply).await;
        assert_eq!(
            rejection(&client),
            Some(SessionRejection::AuthorizeRefused),
            "{reply}"
        );
        // The cause reaches the work loop through the next drive as well.
        let (a, _b) = tokio::io::duplex(64);
        assert_eq!(
            client.drive(&mut FromTokio::new(a)).await,
            Err(Error::SessionRejected(SessionRejection::AuthorizeRefused)),
            "{reply}"
        );
    }
}

#[tokio::test]
async fn a_granted_authorize_keeps_the_session() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = accept_reply(
        &mut client,
        PendingRequestKind::Authorize,
        r#"{"id":{id},"result":true,"error":null}"#,
    )
    .await;
    assert_eq!(visitor.session_updates, 0);
    assert_eq!(rejection(&client), None);
}

#[tokio::test]
async fn client_reconnect_reports_where_and_when_to_reconnect() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = pump_one(
        &mut client,
        br#"{"id":null,"method":"client.reconnect","params":["pool.example",3333,5]}"#,
    )
    .await;
    assert_eq!(visitor.session_updates, 1);
    assert_eq!(
        visitor.reconnect,
        Some(Reconnect {
            host: "pool.example".into(),
            port: 3333,
            wait_seconds: 5,
        })
    );
}

/// Drive once against a silent pool and return what the client wrote.
async fn flushed(client: &mut StratumV1Client<'_>) -> std::string::String {
    let (a, mut b) = tokio::io::duplex(4096);
    assert_eq!(
        client.drive(&mut FromTokio::new(a)).await,
        Ok(DriveEvent::OutboundFlushed)
    );
    let mut received = [0u8; 4096];
    let n = b.read(&mut received).await.expect("read");
    std::str::from_utf8(&received[..n]).expect("utf-8").into()
}

#[tokio::test]
async fn a_ping_from_the_pool_is_answered_with_its_id() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let visitor = pump_one(
        &mut client,
        br#"{"id":7,"method":"mining.ping","params":[]}"#,
    )
    .await;
    assert_eq!(visitor.session_updates, 0);
    assert_eq!(
        flushed(&mut client).await,
        "{\"id\":7,\"result\":null,\"error\":null}\n"
    );
}

// A ping that arrives while a share waits in the outbound slot gets no
// reply, because a reply written over the share would lose it.
#[tokio::test]
async fn a_ping_never_overwrites_a_share_that_waits_to_be_sent() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let job = pump_one(&mut client, build_notify_line(false).as_bytes()).await;
    assert_eq!(job.new_jobs, 1);

    // Buffer the ping first, so the share is queued before it is dispatched.
    let (a, mut b) = tokio::io::duplex(4096);
    b.write_all(b"{\"id\":7,\"method\":\"mining.ping\",\"params\":[]}\n")
        .await
        .expect("write");
    assert_eq!(
        client.drive(&mut FromTokio::new(a)).await,
        Ok(DriveEvent::FrameReceived)
    );
    let share = Share {
        id: JobId(0),
        nonce: 0xdead_beef,
        ntime: 0x6044_9522,
        version_bits: 0,
        extranonce_2: &[],
    };
    client.submit(&share).expect("the outbound slot is free");
    client.accept(&mut RecordingVisitor::default());

    let sent = flushed(&mut client).await;
    assert!(sent.contains("\"method\":\"mining.submit\""), "{sent}");
    assert!(sent.contains("\"deadbeef\""), "{sent}");
    assert_eq!(sent.matches('\n').count(), 1, "{sent}");
}

// A line that is no message is dropped, so the lines behind it are still
// read and the session is not held up by it.
#[tokio::test]
async fn an_unparseable_line_is_dropped_and_the_next_line_is_dispatched() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let garbage = pump_one(&mut client, b"this is not json").await;
    assert_eq!(
        garbage.new_jobs + garbage.submit_results + garbage.session_updates,
        0
    );

    let visitor = pump_one(
        &mut client,
        br#"{"id":null,"method":"mining.set_version_mask","params":["1fffe000"]}"#,
    )
    .await;
    assert_eq!(visitor.last_version_mask, Some(0x1fff_e000));
}

#[test]
fn accept_with_no_buffered_line_reports_nothing() {
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let mut visitor = RecordingVisitor::default();
    client.accept(&mut visitor);
    assert_eq!(
        visitor.new_jobs + visitor.submit_results + visitor.session_updates,
        0
    );
}

/// The wire job id of the notify line the tests feed.
const NOTIFY_JOB_ID: &str = "1d2e0c4d3d";

/// Prime a session whose pool assigned `extranonce_2_size`, with one job
/// under `wire_job_id`, which the adapter numbers `JobId(0)`.
async fn client_with_job<'cfg>(
    config: &'cfg Sv1Config,
    extranonce_2_size: usize,
    wire_job_id: &str,
) -> StratumV1Client<'cfg> {
    let mut client = StratumV1Client::new(config);
    let reply = std::format!(
        r#"{{"id":{{id}},"result":[[["mining.notify","abc"]],"deadbeef",{extranonce_2_size}],"error":null}}"#,
    );
    let subscribed = accept_reply(&mut client, PendingRequestKind::Subscribe, &reply).await;
    assert_eq!(subscribed.session_updates, 1);
    let notify = build_notify_line(false).replace(NOTIFY_JOB_ID, wire_job_id);
    let job = pump_one(&mut client, notify.as_bytes()).await;
    assert_eq!(job.new_jobs, 1);
    client
}

/// A share with an `extranonce_2` of `bytes` for `JobId(0)`.
fn share_with_extranonce_2(bytes: &[u8]) -> Share<'_> {
    Share {
        id: JobId(0),
        nonce: 0xdead_beef,
        ntime: 0x6044_9522,
        version_bits: 0x1fff_e000,
        extranonce_2: bytes,
    }
}

// The pool checks a share against the whole `extranonce_2` it assigned,
// so the longest one the session accepts goes out complete.
#[tokio::test]
async fn submit_sends_the_longest_extranonce_2_complete() {
    let config = test_config();
    let mut client = client_with_job(&config, MAX_EXTRANONCE_2, NOTIFY_JOB_ID).await;
    let extranonce_2: [u8; MAX_EXTRANONCE_2] = core::array::from_fn(|index| {
        0xa0 + u8::try_from(index).expect("test fixture: the index fits a byte")
    });
    assert_eq!(
        client.submit(&share_with_extranonce_2(&extranonce_2)),
        Ok(())
    );
    let line = flushed(&mut client).await;
    assert!(
        line.contains("\"a0a1a2a3a4a5a6a7a8a9aaabacadaeaf\""),
        "{line}"
    );
}

// A share the adapter cannot encode ends as an error and leaves the
// outbound slot free, because a cut `extranonce_2` is a share the pool
// refuses.
#[tokio::test]
async fn submit_refuses_an_extranonce_2_past_the_share_buffer() {
    let config = test_config();
    let mut client = client_with_job(&config, MAX_EXTRANONCE_2, NOTIFY_JOB_ID).await;
    let too_long = [0xa5u8; MAX_EXTRANONCE_2 + 1];
    assert_eq!(
        client.submit(&share_with_extranonce_2(&too_long)),
        Err(Error::Adapter)
    );
    assert_eq!(
        client.submit(&share_with_extranonce_2(&too_long[..MAX_EXTRANONCE_2])),
        Ok(())
    );
}

// The submit line holds the longest user, job id and `extranonce_2` the
// adapter accepts, so no accepted session produces a share that cannot
// be sent.
#[tokio::test]
async fn submit_fits_the_longest_line_in_the_encode_buffer() {
    let user = "u".repeat(crate::config::MAX_USER_LEN);
    let config = Sv1Config::new(&user, "x").expect("test fixture: the user fits Sv1Config");
    let wire_job_id = "j".repeat(MAX_JOB_ID_CHARS);
    let mut client = client_with_job(&config, MAX_EXTRANONCE_2, &wire_job_id).await;
    let extranonce_2 = [0xa5u8; MAX_EXTRANONCE_2];
    assert_eq!(
        client.submit(&share_with_extranonce_2(&extranonce_2)),
        Ok(())
    );
    let line = flushed(&mut client).await;
    // The request id of this line has one digit, and the longest id has
    // as many as `u32::MAX`.
    assert!(line.starts_with(r#"{"id":2,"#), "{line}");
    let longest_id_digits = std::format!("{}", u32::MAX).len();
    assert!(line.len() + longest_id_digits - 1 <= ENCODE_BUFFER_BYTES);
    assert!(line.contains(&user), "{line}");
    assert!(line.contains(&wire_job_id), "{line}");
    assert!(line.contains(&"a5".repeat(MAX_EXTRANONCE_2)), "{line}");
}

// A size the client accepts at subscribe is accepted in the notification
// too, and it is applied together with the prefix.
#[tokio::test]
async fn set_extranonce_applies_every_size_the_subscribe_accepts() {
    for size in [crate::scratch::MAX_EXTRANONCE_1 + 1, MAX_EXTRANONCE_2] {
        let config = test_config();
        let mut client = client_with_job(&config, 4, NOTIFY_JOB_ID).await;
        let line = std::format!(
            r#"{{"id":null,"method":"mining.set_extranonce","params":["cafe",{size}]}}"#,
        );
        let visitor = pump_one(&mut client, line.as_bytes()).await;
        let size = u8::try_from(size).expect("test fixture: the size fits a byte");
        assert_eq!(visitor.session_updates, 1, "{line}");
        assert_eq!(visitor.last_prefix.as_deref(), Some(&[0xca, 0xfe][..]));
        assert_eq!(visitor.last_extranonce_2_size, Some(size), "{line}");
        assert_eq!(client.session.extranonce_2_size, size, "{line}");

        let job = pump_one(&mut client, build_notify_line(false).as_bytes()).await;
        assert_eq!(job.last_extranonce_2_size, Some(size), "{line}");
    }
}

// A prefix the adapter cannot store ends the session, because the pool
// already checks shares against it and the old one earns nothing.
#[tokio::test]
async fn set_extranonce_with_an_unusable_prefix_ends_the_session() {
    for prefix in ["00112233445566778899", "cafe0g", "caf"] {
        let config = test_config();
        let mut client = client_with_job(&config, 4, NOTIFY_JOB_ID).await;
        let line = std::format!(
            r#"{{"id":null,"method":"mining.set_extranonce","params":["{prefix}",6]}}"#,
        );
        let visitor = pump_one(&mut client, line.as_bytes()).await;
        assert_eq!(visitor.session_updates, 0, "{line}");
        assert_eq!(client.session.extranonce_2_size, 4, "{line}");
        assert_eq!(
            rejection(&client),
            Some(SessionRejection::ExtranonceTooLarge),
            "{line}"
        );
    }
}

#[tokio::test]
async fn a_subscribe_reply_at_the_share_buffer_limit_is_applied() {
    let config = test_config();
    let client = client_with_job(&config, MAX_EXTRANONCE_2, NOTIFY_JOB_ID).await;
    assert_eq!(
        usize::from(client.session.extranonce_2_size),
        MAX_EXTRANONCE_2
    );
    assert_eq!(rejection(&client), None);
}

// A pool may list several subscriptions with long ids, and the extranonce
// stands after them, so the whole result is read.
#[tokio::test]
async fn a_long_subscribe_reply_is_applied() {
    const SUBSCRIPTION_ID_BYTES: usize = 300;
    let config = test_config();
    let mut client = StratumV1Client::new(&config);
    let reply = std::format!(
        r#"{{"id":{{id}},"result":[[["mining.notify","{}"]],"deadbeef",4],"error":null}}"#,
        "a".repeat(SUBSCRIPTION_ID_BYTES)
    );
    let visitor = accept_reply(&mut client, PendingRequestKind::Subscribe, &reply).await;
    assert_eq!(visitor.session_updates, 1);
    assert_eq!(rejection(&client), None);
    assert_eq!(client.session.extranonce_2_size, 4);
}

// A subscribe reply that gives no usable extranonce ends the session,
// because every job after it would hash a coinbase the pool does not
// hold.
#[tokio::test]
async fn a_subscribe_reply_without_a_usable_extranonce_ends_the_session() {
    for (reply, expected) in [
        (
            r#"{"id":{id},"result":true,"error":null}"#,
            SessionRejection::SubscribeRefused,
        ),
        (
            r#"{"id":{id},"result":[[["mining.notify","abc"]],"deadbeef"],"error":null}"#,
            SessionRejection::SubscribeRefused,
        ),
        (
            r#"{"id":{id},"result":[[["mining.notify","abc"]],"00112233445566778899",4],"error":null}"#,
            SessionRejection::ExtranonceTooLarge,
        ),
    ] {
        let config = test_config();
        let mut client = StratumV1Client::new(&config);
        let visitor = accept_reply(&mut client, PendingRequestKind::Subscribe, reply).await;
        assert_eq!(visitor.session_updates, 0, "{reply}");
        assert_eq!(rejection(&client), Some(expected), "{reply}");
    }
}
