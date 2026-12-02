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

//! Tests for the dashboard asset pipeline, the login form parser and
//! the HTTP handler.
//!
//! The asset tests hold the invariant the handler relies on, that each
//! payload is a real gzip stream which decompresses to well-formed HTML
//! carrying the app's API surface. The anchors are string literals that
//! survive minification, never mangled identifiers or scoped classes.

use std::io::Read;
use std::string::String;

use rusty_fork::rusty_fork_test;
use ubos_http::mock::{MockSocket, Reply};

use super::{
    BODY_READ_BUFFER_SIZE, DashboardService, FORM_FIELD_MAX_LEN, Method, form_field, percent_decode,
};

/// The brand tokens `build.rs` stamps, which no shipped page may still
/// carry. Both pages carry all four, so one list serves both tests.
const BRAND_TOKENS: [&str; 4] = [
    "@UBOS_BRAND_NAME@",
    "@UBOS_BRAND_ACCENT@",
    "@UBOS_BRAND_ACCENT_HI@",
    "@UBOS_BRAND_ACCENT_TEXT@",
];

/// The brand name the build resolved, written to `OUT_DIR` by build.rs
/// from the same `brand.json` it stamped the pages with.
const BRAND_NAME: &str = include_str!(concat!(env!("OUT_DIR"), "/brand-name"));

fn decompress(gz: &[u8]) -> String {
    let mut html = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut html)
        .expect("BUG: gzip decode body");
    html
}

#[test]
fn index_payload_is_well_formed_html() {
    let html = decompress(crate::INDEX_HTML_GZ);
    assert!(
        html.starts_with("<!DOCTYPE html>"),
        "missing doctype: {:?}",
        &html[..html.len().min(40)]
    );
    assert!(
        html.trim_end().ends_with("</html>"),
        "missing closing </html>"
    );
}

#[test]
fn index_payload_has_no_unsubstituted_build_markers() {
    // A source identifier left behind means the bundler did not
    // substitute; a stamp token left behind means `build.rs` did not.
    let html = decompress(crate::INDEX_HTML_GZ);
    assert!(!html.contains("__BRAND_NAME__"), "brand name not injected");
    for token in BRAND_TOKENS {
        assert!(!html.contains(token), "{token} not stamped");
    }
    assert!(
        html.contains(BRAND_NAME),
        "page does not carry the brand name {BRAND_NAME}"
    );
}

#[test]
fn index_payload_contains_api_surface() {
    let html = decompress(crate::INDEX_HTML_GZ);
    assert!(html.contains("/api/info"), "missing /api/info literal");
    assert!(html.contains("/api/config"), "missing /api/config literal");
    assert!(
        html.contains("/api/system/events"),
        "missing /api/system/events path"
    );
    assert!(
        html.contains("/api/system/start"),
        "missing /api/system/start action path"
    );
}

#[test]
fn index_payload_advertises_the_pubkey_in_the_pool_url() {
    let html = decompress(crate::INDEX_HTML_GZ);
    // The key is edited inside the pool URL rather than in a field of its
    // own, so the placeholder is what tells the operator it belongs there.
    assert!(
        html.contains("stratum2+tcp://host:port/pubkey"),
        "pool URL placeholder does not advertise the pubkey path"
    );
    // The anchor is the old rejection message, not the word `base64`:
    // Basic auth encodes its credentials that way, so the bare word lives
    // in the bundle for reasons of its own.
    assert!(
        !html.contains("32 bytes of base64"),
        "stale base64 pubkey rejection message still present"
    );
}

// Logout ships as a navigation form, not a JS-driven anchor, so the
// browser follows the `302` to `/login` in one browser-paced request.
// Preact compiles the markup to `jsx('form', { action: '/logout', method:
// 'post' })`, so the payload carries the form's `action` and `method` as
// prop literals rather than HTML attributes.
#[test]
fn index_payload_logout_is_post_form() {
    // Preact compiles the markup to a `jsx` call, so the form's action
    // and method ship as prop literals and not as HTML attributes.
    let html = decompress(crate::INDEX_HTML_GZ);
    assert!(
        html.contains(r#"action:"/logout""#),
        "logout is not a form with action /logout"
    );
    assert!(html.contains(r#""post""#), "logout form does not POST");
}

#[test]
fn index_payload_size_within_budget() {
    // The bound guards against a minifier no-op or an accidental ship of
    // uncompressed bytes.
    const MAX_GZ_BYTES: usize = 28 * 1024;
    assert!(
        crate::INDEX_HTML_GZ.len() <= MAX_GZ_BYTES,
        "gz payload {} exceeds budget {}",
        crate::INDEX_HTML_GZ.len(),
        MAX_GZ_BYTES
    );
}

#[test]
fn index_asset_is_non_empty_gzip() {
    assert!(!crate::INDEX_HTML_GZ.is_empty(), "empty gzip stream");
    assert!(
        decompress(crate::INDEX_HTML_GZ).starts_with("<!DOCTYPE html>"),
        "gzip payload did not decode to HTML"
    );
}

#[test]
fn login_payload_is_well_formed_and_within_budget() {
    // The login page carries no framework, so a regression that pulls the
    // runtime back into it trips this bound.
    const MAX_GZ_BYTES: usize = 4 * 1024;
    let html = decompress(crate::LOGIN_HTML_GZ);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.trim_end().ends_with("</html>"));
    for token in BRAND_TOKENS {
        assert!(!html.contains(token), "{token} not stamped");
    }
    assert!(
        html.contains(BRAND_NAME),
        "page does not carry the brand name {BRAND_NAME}"
    );
    assert!(html.contains(r#"action="/login""#), "missing login form");
    assert!(
        crate::LOGIN_HTML_GZ.len() <= MAX_GZ_BYTES,
        "gz payload {} exceeds budget {}",
        crate::LOGIN_HTML_GZ.len(),
        MAX_GZ_BYTES
    );
}

#[test]
fn login_asset_is_non_empty_gzip() {
    assert!(!crate::LOGIN_HTML_GZ.is_empty(), "empty gzip stream");
    assert!(
        decompress(crate::LOGIN_HTML_GZ).starts_with("<!DOCTYPE html>"),
        "gzip payload did not decode to HTML"
    );
}

// ---------------------------------------------------------------------------
// Login form parsing
// ---------------------------------------------------------------------------

/// The decoded value as text, or `None`, for a compact assertion.
fn decoded(input: &str) -> Option<String> {
    percent_decode(input).map(|value| String::from(value.as_str()))
}

#[test]
fn percent_decode_follows_the_form_encoding() {
    assert_eq!(decoded("root").as_deref(), Some("root"));
    assert_eq!(decoded("two+words").as_deref(), Some("two words"));
    assert_eq!(decoded("p%40ss%21").as_deref(), Some("p@ss!"));
    assert_eq!(decoded("%c3%A9").as_deref(), Some("é"));
    assert_eq!(decoded("").as_deref(), Some(""));
}

#[test]
fn percent_decode_refuses_a_malformed_escape() {
    assert_eq!(decoded("%4"), None, "an escape cut short at the end");
    assert_eq!(decoded("ab%"), None, "a bare percent sign at the end");
    assert_eq!(decoded("%zz"), None, "an escape that is not hexadecimal");
}

#[test]
fn percent_decode_refuses_a_value_that_is_not_utf8() {
    assert_eq!(decoded("%FF"), None);
}

#[test]
fn percent_decode_holds_the_length_cap() {
    let longest = "a".repeat(FORM_FIELD_MAX_LEN);
    assert_eq!(decoded(&longest).as_deref(), Some(longest.as_str()));
    assert_eq!(decoded(&std::format!("{longest}a")), None);
    // An escape counts as the one byte it decodes to.
    let escaped = "%41".repeat(FORM_FIELD_MAX_LEN);
    assert_eq!(
        decoded(&escaped).as_deref(),
        Some(longest.replace('a', "A").as_str())
    );
}

/// The value of `key` in `body` as text, or `None`.
fn field(body: &str, key: &str) -> Option<String> {
    form_field(body, key).map(|value| String::from(value.as_str()))
}

#[test]
fn form_field_finds_a_key_anywhere_in_the_body() {
    let body = "username=root&password=p%40ss&remember=1";
    assert_eq!(field(body, "username").as_deref(), Some("root"));
    assert_eq!(field(body, "password").as_deref(), Some("p@ss"));
    assert_eq!(field(body, "remember").as_deref(), Some("1"));
    assert_eq!(
        field("username=&password=x", "username").as_deref(),
        Some("")
    );
}

#[test]
fn form_field_matches_whole_keys_only() {
    assert_eq!(field("xusername=evil", "username"), None);
    assert_eq!(
        field("xusername=evil&username=root", "username").as_deref(),
        Some("root")
    );
    assert_eq!(field("note=username%3Devil", "username"), None);
}

#[test]
fn form_field_is_none_for_a_missing_or_undecodable_value() {
    assert_eq!(field("password=x", "username"), None);
    assert_eq!(field("username=%zz", "username"), None);
}

// ---------------------------------------------------------------------------
// The HTTP handler
// ---------------------------------------------------------------------------

/// The auth and transport code that the handler reaches logs through
/// `defmt` when the feature is on, and no board's global logger is
/// reachable from a host build, so this binary carries one that discards
/// every frame.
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

    /// Turns a panic raised through `defmt` into a std panic. The HTTP
    /// code under the handler links that hook when the feature is on, and
    /// a panic there must fail the test that reached it.
    #[defmt::panic_handler]
    fn defmt_panic() -> ! {
        core::panic!("BUG: a panic raised through defmt")
    }
}

/// Seeds the token source and stores the default credentials, one time.
/// Each test runs in a process of its own, so a test that replaces the
/// credentials keeps its own after its first request.
fn start_auth() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        ubos_auth::csprng::seed_csprng([0x3cu8; 32]);
        ubos_auth::auth::init_credentials();
    });
}

/// A LAN address the default allow-list admits.
const LAN_PEER: core::net::IpAddr =
    core::net::IpAddr::V4(core::net::Ipv4Addr::new(192, 168, 1, 10));

/// A public address the default allow-list refuses.
const WAN_PEER: core::net::IpAddr = core::net::IpAddr::V4(core::net::Ipv4Addr::new(8, 8, 8, 8));

/// The default credentials, `root:root`, as a Basic authorization header.
const BASIC_ROOT: &str = "Authorization: Basic cm9vdDpyb290";

/// The default credentials as the body of the login form.
const ROOT_FORM: &[u8] = b"username=root&password=root";

/// The session token `reply` sets as a cookie, or `None` when it sets
/// no cookie.
fn session_cookie(reply: &Reply) -> Option<&str> {
    let value = reply.header("Set-Cookie")?.strip_prefix("session=")?;
    Some(value.split(';').next().unwrap_or(value))
}

/// Sends `method path` with `headers` and `body` to the service from
/// `peer`, and returns the response.
fn request_from(
    peer: core::net::IpAddr,
    method: Method,
    path: &str,
    headers: &[&str],
    body: &[u8],
) -> Reply {
    let mut raw = std::format!(
        "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n",
        body.len()
    );
    for header in headers {
        raw.push_str(header);
        raw.push_str("\r\n");
    }
    raw.push_str("\r\n");
    let mut raw = raw.into_bytes();
    raw.extend_from_slice(body);

    start_auth();
    embassy_futures::block_on(MockSocket::new(&raw).exchange(&DashboardService, peer)).reply()
}

/// Sends a request from the LAN.
fn request(method: Method, path: &str, headers: &[&str], body: &[u8]) -> Reply {
    request_from(LAN_PEER, method, path, headers, body)
}

/// Logs in with the default credentials and returns the `Cookie` header
/// of the new session.
fn log_in() -> String {
    let reply = request(Method::Post, "/login", &[], ROOT_FORM);
    let token = session_cookie(&reply).expect("BUG: the default credentials opened no session");
    std::format!("Cookie: session={token}")
}

/// Fetches a fresh CSRF token for the session of `cookie`, as the header
/// that carries it back.
fn csrf_header(cookie: &str) -> String {
    let reply = request(Method::Head, "/", &[cookie], b"");
    let token = reply
        .header("X-CSRF-Token")
        .expect("BUG: a session got no CSRF token");
    std::format!("X-CSRF-Token: {token}")
}

/// Asserts that `reply` sends the browser to the login page and carries
/// nothing of the dashboard.
fn assert_sent_to_login(reply: &Reply) {
    assert_eq!(reply.status, 302, "{}", reply.head);
    assert_eq!(reply.header("Location"), Some("/login"));
    assert_eq!(reply.header("X-CSRF-Token"), None);
    assert_eq!(reply.header("Set-Cookie"), None);
    assert!(reply.body.is_empty(), "a redirect with a body");
}

/// Asserts that `reply` is the gzipped page `asset`, whole.
fn assert_page(reply: &Reply, asset: &[u8]) {
    assert_eq!(reply.status, 200, "{}", reply.head);
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(reply.header("Content-Encoding"), Some("gzip"));
    assert_eq!(reply.header("Cache-Control"), Some("no-store"));
    assert_eq!(
        reply.header("Content-Length"),
        Some(std::format!("{}", asset.len()).as_str())
    );
    assert!(reply.body == asset, "the body is not the page");
}

// The login and session gates.
rusty_fork_test! {
    #[test]
    fn a_request_with_no_credentials_is_sent_to_the_login_instead_of_the_dashboard() {
        assert_sent_to_login(&request(Method::Get, "/", &[], b""));
        assert_sent_to_login(&request(Method::Head, "/", &[], b""));
    }

    #[test]
    fn a_wrong_basic_password_does_not_open_the_dashboard() {
        // `root:toor`.
        let wrong = "Authorization: Basic cm9vdDp0b29y";
        assert_sent_to_login(&request(Method::Get, "/", &[wrong], b""));
        assert_sent_to_login(&request(Method::Head, "/", &[wrong], b""));
        assert_sent_to_login(&request(Method::Get, "/", &["Authorization: Basic !"], b""));
    }

    #[test]
    fn a_session_cookie_the_board_never_issued_does_not_open_the_dashboard() {
        let forged = "Cookie: session=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert_sent_to_login(&request(Method::Get, "/", &[forged], b""));
        assert_sent_to_login(&request(Method::Head, "/", &[forged], b""));
        assert_sent_to_login(&request(Method::Get, "/", &["Cookie: session="], b""));
    }

    #[test]
    fn a_peer_outside_the_allow_list_is_refused_whatever_it_presents() {
        let cookie = log_in();
        let cases: [(Method, &str, &[&str], &[u8]); 7] = [
            (Method::Get, "/", &[BASIC_ROOT], b""),
            (Method::Get, "/", &[&cookie], b""),
            (Method::Head, "/", &[&cookie], b""),
            (Method::Get, "/login", &[], b""),
            (Method::Post, "/login", &[], ROOT_FORM),
            (Method::Get, "/dashboard-logo.svg", &[], b""),
            (Method::Get, "/login-logo.svg", &[], b""),
        ];
        for (method, path, headers, body) in cases {
            let reply = request_from(WAN_PEER, method, path, headers, body);
            assert_eq!(reply.status, 401, "{method} {path}: {}", reply.head);
            assert_eq!(reply.header("Set-Cookie"), None);
            assert_eq!(reply.header("X-CSRF-Token"), None);
            // The answer to a HEAD carries no body.
            let message: &[u8] = if method == Method::Head {
                b""
            } else {
                b"{\"message\":\"Client not in allowed network range\"}"
            };
            assert_eq!(reply.body, message, "{method} {path}");
        }
    }

    #[test]
    fn a_logout_from_outside_the_allow_list_leaves_the_session_open() {
        let cookie = log_in();
        let reply = request_from(WAN_PEER, Method::Post, "/logout", &[&cookie], b"");
        assert_eq!(reply.status, 401);
        assert_page(&request(Method::Get, "/", &[&cookie], b""), crate::INDEX_HTML_GZ);
    }

    #[test]
    fn a_login_over_a_session_without_its_csrf_token_is_refused() {
        let cookie = log_in();
        let other = log_in();
        let other_token = csrf_header(&other);
        let attempts: [&[&str]; 4] = [
            &[&cookie],
            &[&cookie, "X-CSRF-Token: "],
            &[&cookie, "X-CSRF-Token: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"],
            &[&cookie, &other_token],
        ];
        for headers in attempts {
            let reply = request(Method::Post, "/login", headers, ROOT_FORM);
            assert_eq!(reply.status, 403, "{}", reply.head);
            assert_eq!(reply.header("Set-Cookie"), None);
            assert_eq!(
                reply.body,
                b"{\"message\":\"CSRF token invalid or missing\"}"
            );
        }
        // The refused logins changed nothing: both sessions still open
        // the dashboard, and the other session's token is still its own.
        assert_page(&request(Method::Get, "/", &[&cookie], b""), crate::INDEX_HTML_GZ);
        let reply = request(Method::Post, "/login", &[&other, &other_token], ROOT_FORM);
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("Location"), Some("/"));
    }

    #[test]
    fn a_csrf_token_admits_one_login_only() {
        let cookie = log_in();
        let token = csrf_header(&cookie);
        // Wrong credentials keep the session, so the replay below is
        // refused by the token and not by a session that is gone.
        let first = request(Method::Post, "/login", &[&cookie, &token], b"username=root&password=x");
        assert_eq!(first.status, 302);
        assert_eq!(first.header("Location"), Some("/login?err=1"));
        let replay = request(Method::Post, "/login", &[&cookie, &token], ROOT_FORM);
        assert_eq!(replay.status, 403);
        assert_eq!(replay.header("Set-Cookie"), None);
    }

    #[test]
    fn a_login_over_a_session_with_its_csrf_token_replaces_the_session() {
        let old = log_in();
        let token = csrf_header(&old);
        let reply = request(Method::Post, "/login", &[&old, &token], ROOT_FORM);
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("Location"), Some("/"));
        let new = std::format!(
            "Cookie: session={}",
            session_cookie(&reply).expect("a new session cookie")
        );
        assert_ne!(new, old);
        assert_sent_to_login(&request(Method::Get, "/", &[&old], b""));
        assert_page(&request(Method::Get, "/", &[&new], b""), crate::INDEX_HTML_GZ);
    }

    #[test]
    fn the_right_credentials_open_a_session_that_reaches_the_dashboard() {
        let reply = request(Method::Post, "/login", &[], ROOT_FORM);
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("Location"), Some("/"));
        assert_eq!(reply.body, b"");
        let token = session_cookie(&reply).expect("a session cookie");
        assert_eq!(token.len(), 32);
        assert_eq!(
            reply.header("Set-Cookie"),
            Some(std::format!("session={token}; Path=/; HttpOnly; SameSite=Lax").as_str())
        );
        let cookie = std::format!("Cookie: session={token}");
        assert_page(&request(Method::Get, "/", &[&cookie], b""), crate::INDEX_HTML_GZ);
    }

    #[test]
    fn two_logins_get_two_different_sessions() {
        assert_ne!(log_in(), log_in());
    }

    #[test]
    fn wrong_or_malformed_credentials_open_no_session() {
        let bodies: [&[u8]; 9] = [
            b"username=root&password=toor",
            b"username=admin&password=root",
            b"username=root",
            b"password=root",
            b"",
            b"username=root&password=",
            b"username=root&password=ro%zzot",
            b"xusername=root&xpassword=root",
            b"username=root&password=root\xff",
        ];
        for body in bodies {
            let reply = request(Method::Post, "/login", &[], body);
            assert_eq!(reply.status, 302, "{}", reply.head);
            assert_eq!(reply.header("Location"), Some("/login?err=1"));
            assert_eq!(reply.header("Set-Cookie"), None);
        }
    }

    #[test]
    fn a_password_is_compared_after_the_form_decoding() {
        ubos_auth::auth::set_credentials("op", "p@ss w&rd");
        let encoded = request(Method::Post, "/login", &[], b"password=p%40ss+w%26rd&username=op");
        assert_eq!(encoded.header("Location"), Some("/"));
        assert!(session_cookie(&encoded).is_some());
        let old = request(Method::Post, "/login", &[], ROOT_FORM);
        assert_eq!(old.header("Location"), Some("/login?err=1"));
        assert_eq!(old.header("Set-Cookie"), None);
    }

    #[test]
    fn a_logout_ends_the_session_and_clears_the_cookie() {
        let cookie = log_in();
        let reply = request(Method::Post, "/logout", &[&cookie], b"");
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("Location"), Some("/login"));
        assert_eq!(
            reply.header("Set-Cookie"),
            Some("session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
        );
        assert_sent_to_login(&request(Method::Get, "/", &[&cookie], b""));
        assert_sent_to_login(&request(Method::Head, "/", &[&cookie], b""));
    }

    #[test]
    fn a_logout_ends_only_the_session_of_its_cookie() {
        let kept = log_in();
        let ended = log_in();
        request(Method::Post, "/logout", &[&ended], b"");
        assert_page(&request(Method::Get, "/", &[&kept], b""), crate::INDEX_HTML_GZ);
    }

    #[test]
    fn a_logout_with_no_session_lands_on_the_login_without_a_credential_prompt() {
        let stale = "Cookie: session=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        for headers in [&[][..], &[stale][..]] {
            let reply = request(Method::Post, "/logout", headers, b"");
            assert_eq!(reply.status, 302, "{}", reply.head);
            assert_eq!(reply.header("Location"), Some("/login"));
            assert_eq!(reply.header("WWW-Authenticate"), None);
        }
    }

    #[test]
    fn an_oversized_login_is_refused_and_does_not_spend_the_csrf_token() {
        let cookie = log_in();
        let token = csrf_header(&cookie);
        let mut oversized = std::vec::Vec::from(ROOT_FORM);
        oversized.resize(BODY_READ_BUFFER_SIZE + 1, b'&');
        let reply = request(Method::Post, "/login", &[&cookie, &token], &oversized);
        assert_eq!(reply.status, 413, "{}", reply.head);
        assert_eq!(reply.header("Set-Cookie"), None);
        assert_eq!(reply.body, b"payload too large");
        // The retry with a body that fits passes the gate on the same token.
        let retry = request(Method::Post, "/login", &[&cookie, &token], ROOT_FORM);
        assert_eq!(retry.status, 302, "{}", retry.head);
        assert_eq!(retry.header("Location"), Some("/"));
    }

    #[test]
    fn a_login_body_that_fills_the_buffer_exactly_is_read() {
        let mut body = std::vec::Vec::from(ROOT_FORM);
        body.resize(BODY_READ_BUFFER_SIZE, b'&');
        let reply = request(Method::Post, "/login", &[], &body);
        assert_eq!(reply.status, 302, "{}", reply.head);
        assert_eq!(reply.header("Location"), Some("/"));
    }
}

// The pages and the token a session reads from them.
rusty_fork_test! {
    #[test]
    fn the_dashboard_of_a_session_carries_a_csrf_token_the_login_gate_accepts() {
        let cookie = log_in();
        let page = request(Method::Get, "/", &[&cookie], b"");
        assert_page(&page, crate::INDEX_HTML_GZ);
        let token = page.header("X-CSRF-Token").expect("a token with the page");
        assert_eq!(token.len(), 32);
        let token = std::format!("X-CSRF-Token: {token}");
        let reply = request(Method::Post, "/login", &[&cookie, &token], ROOT_FORM);
        assert_eq!(reply.status, 302, "{}", reply.head);
        assert_eq!(reply.header("Location"), Some("/"));
    }

    #[test]
    fn a_head_of_the_dashboard_refreshes_the_csrf_token_without_the_page() {
        let cookie = log_in();
        let first = request(Method::Head, "/", &[&cookie], b"");
        let second = request(Method::Head, "/", &[&cookie], b"");
        for reply in [&first, &second] {
            assert_eq!(reply.status, 200, "{}", reply.head);
            assert_eq!(reply.header("Content-Length"), Some("0"));
            assert_eq!(reply.header("Content-Encoding"), None);
            assert_eq!(reply.header("Cache-Control"), Some("no-store"));
            assert_eq!(reply.body, b"");
        }
        let first = first.header("X-CSRF-Token").expect("a token");
        let second = second.header("X-CSRF-Token").expect("a token");
        assert_eq!(first.len(), 32);
        assert_ne!(first, second);
    }

    #[test]
    fn a_basic_client_gets_the_dashboard_without_a_csrf_token() {
        let page = request(Method::Get, "/", &[BASIC_ROOT], b"");
        assert_page(&page, crate::INDEX_HTML_GZ);
        assert_eq!(page.header("X-CSRF-Token"), None);
        let head = request(Method::Head, "/", &[BASIC_ROOT], b"");
        assert_eq!(head.status, 200);
        assert_eq!(head.header("Content-Length"), Some("0"));
        assert_eq!(head.header("X-CSRF-Token"), None);
        assert_eq!(head.body, b"");
    }

    #[test]
    fn the_login_page_is_served_to_a_browser_with_no_session() {
        let page = request(Method::Get, "/login", &[], b"");
        assert_page(&page, crate::LOGIN_HTML_GZ);
        assert_eq!(page.header("X-CSRF-Token"), None);
        assert_eq!(page.header("Set-Cookie"), None);
    }

    #[test]
    fn the_login_page_sends_a_live_session_to_the_dashboard() {
        let cookie = log_in();
        let reply = request(Method::Get, "/login", &[&cookie], b"");
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("Location"), Some("/"));
        assert_eq!(reply.body, b"");
    }

    #[test]
    fn each_logo_is_served_without_a_login_and_may_be_cached() {
        let logos = [
            ("/dashboard-logo.svg", crate::DASHBOARD_LOGO_SVG_GZ),
            ("/login-logo.svg", crate::LOGIN_LOGO_SVG_GZ),
        ];
        for (path, logo) in logos {
            let reply = request(Method::Get, path, &[], b"");
            assert_eq!(reply.status, 200, "{path}: {}", reply.head);
            assert_eq!(reply.header("Content-Type"), Some("image/svg+xml"));
            assert_eq!(reply.header("Content-Encoding"), Some("gzip"));
            assert_eq!(reply.header("Cache-Control"), Some("public, max-age=86400"));
            assert!(reply.body == logo, "{path}: the body is not the logo");
        }
    }

    #[test]
    fn a_known_path_refuses_a_method_it_does_not_serve() {
        let cases = [
            (Method::Post, "/"),
            (Method::Put, "/"),
            (Method::Delete, "/"),
            (Method::Get, "/logout"),
            (Method::Head, "/login"),
            (Method::Patch, "/login"),
            (Method::Post, "/dashboard-logo.svg"),
            (Method::Head, "/dashboard-logo.svg"),
            (Method::Post, "/login-logo.svg"),
            (Method::Head, "/login-logo.svg"),
        ];
        for (method, path) in cases {
            let reply = request(method, path, &[], b"");
            assert_eq!(reply.status, 405, "{method} {path}: {}", reply.head);
            assert_eq!(reply.header("Set-Cookie"), None);
        }
    }

    #[test]
    fn a_path_the_dashboard_does_not_own_is_not_found() {
        let cookie = log_in();
        for path in ["/index.html", "/login/", "/api/info", "/favicon.ico", "/?next=/"] {
            for headers in [&[][..], &[cookie.as_str()][..]] {
                let reply = request(Method::Get, path, headers, b"");
                assert_eq!(reply.status, 404, "{path}: {}", reply.head);
                assert_eq!(reply.body, b"not found");
            }
        }
        assert_eq!(request(Method::Post, "/api/config", &[], b"{}").status, 404);
    }
}
