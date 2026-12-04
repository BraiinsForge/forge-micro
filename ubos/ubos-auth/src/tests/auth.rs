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

//! Tests for `auth::authenticate` and the base64 decoder.

extern crate std;

use rusty_fork::rusty_fork_test;
use ubos_events::{const_fnv1a, test_util};

use crate::auth::{
    AuthCtx, AuthError, authenticate, constant_time_eq, extract_session_cookie_from_str, login,
    logout, record_failure_counts, set_credentials, warn_if_default_credentials,
};

// --- basic auth via Authorization header ---

#[test]
fn basic_auth_root_root_accepted() {
    // No boot path seeds the store here; `init_credentials` is idempotent.
    crate::auth::init_credentials();
    // "root:root" in base64 is "cm9vdDpyb290"
    let result = authenticate(Some("Basic cm9vdDpyb290"), None);
    assert!(
        matches!(result, Ok(AuthCtx::Basic)),
        "root:root should authenticate as Basic"
    );
}

#[test]
fn basic_auth_wrong_password_rejected() {
    // "root:wrong" in base64 is "cm9vdDp3cm9uZw=="
    let result = authenticate(Some("Basic cm9vdDp3cm9uZw=="), None);
    assert!(
        matches!(result, Err(AuthError::BadCredentials)),
        "wrong password should return BadCredentials"
    );
}

#[test]
fn no_authorization_header_returns_anonymous() {
    let result = authenticate(None, None);
    assert!(
        matches!(result, Ok(AuthCtx::Anonymous)),
        "missing header should return Anonymous"
    );
}

#[test]
fn malformed_basic_header_rejected() {
    // Not valid base64.
    let result = authenticate(Some("Basic !!!notbase64!!!"), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "invalid base64 should return BadFormat"
    );
}

#[test]
fn basic_header_missing_colon_rejected() {
    // "rootroot" has no colon separator; base64 of "rootroot" is "cm9vdHJvb3Q="
    let result = authenticate(Some("Basic cm9vdHJvb3Q="), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "decoded value without colon should return BadFormat"
    );
}

// --- base64 edge cases reachable through `authenticate_basic` ---

#[test]
fn basic_header_equals_in_middle_rejected() {
    // `cm9v=Dpyb290` puts `=` in a non-terminal position. The decoder
    // must reject this rather than silently treating `=` as zero.
    let result = authenticate(Some("Basic cm9v=Dpyb290"), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "`=` mid-string must be rejected as malformed base64"
    );
}

#[test]
fn basic_header_three_pads_rejected() {
    // `Y===` is len-4 with three pads, which RFC 4648 disallows.
    let result = authenticate(Some("Basic Y==="), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "three-byte trailing padding must be rejected"
    );
}

#[test]
fn basic_header_url_safe_alphabet_rejected() {
    // `-` and `_` are URL-safe base64. Standard HTTP Basic auth uses
    // the standard alphabet (`+`, `/`); URL-safe should not decode.
    let result = authenticate(Some("Basic cm9-vDpyb290"), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "URL-safe alphabet must be rejected"
    );
}

#[test]
fn basic_header_non_multiple_of_four_rejected() {
    // `cm9vdDpyb290abc` is 15 chars (not a multiple of 4 after trim).
    let result = authenticate(Some("Basic cm9vdDpyb290abc"), None);
    assert!(
        matches!(result, Err(AuthError::BadFormat)),
        "base64 with non-multiple-of-4 length must be rejected"
    );
}

// --- extract_session_cookie_from_str edges ---

#[test]
fn session_cookie_extracted_when_alone() {
    assert_eq!(
        extract_session_cookie_from_str(Some("session=abc123def")),
        Some("abc123def")
    );
}

#[test]
fn session_cookie_extracted_with_other_cookies() {
    assert_eq!(
        extract_session_cookie_from_str(Some("pref=dark; session=xyz789; tracker=on")),
        Some("xyz789")
    );
}

#[test]
fn missing_cookie_header_returns_none() {
    assert_eq!(extract_session_cookie_from_str(None), None);
}

#[test]
fn cookie_header_without_session_returns_none() {
    assert_eq!(
        extract_session_cookie_from_str(Some("pref=dark; tracker=on")),
        None
    );
}

#[test]
fn cookie_with_empty_session_value_returns_empty_string() {
    assert_eq!(extract_session_cookie_from_str(Some("session=")), Some(""));
}

// --- constant_time_eq length-mismatch and final-byte mismatch ---

#[test]
fn constant_time_eq_rejects_length_mismatch() {
    assert!(!constant_time_eq("abc", "abcd"));
    assert!(!constant_time_eq("", "x"));
    assert!(!constant_time_eq(
        "longer-string-here-yes",
        "longer-string-here-no"
    ));
}

#[test]
fn constant_time_eq_rejects_final_byte_mismatch() {
    assert!(!constant_time_eq("rootrootroot1", "rootrootroot2"));
    assert!(!constant_time_eq("a", "b"));
}

#[test]
fn constant_time_eq_accepts_equal_strings() {
    assert!(constant_time_eq("", ""));
    assert!(constant_time_eq("root", "root"));
    assert!(constant_time_eq(
        "abcdefghijklmnopqrstuvwxyz01234",
        "abcdefghijklmnopqrstuvwxyz01234"
    ));
}

#[test]
fn constant_time_eq_rejects_oversize_inputs() {
    // Identical oversize inputs would compare equal after truncation.
    let oversize = "abcdefghijklmnopqrstuvwxyz0123456";
    assert!(!constant_time_eq(oversize, oversize));
    // One oversize, one within bounds — also false.
    assert!(!constant_time_eq(
        oversize,
        "abcdefghijklmnopqrstuvwxyz012345"
    ));
}

// The ring and the latch are of the process, so each test runs in its own.
rusty_fork_test! {
    #[test]
    fn the_default_pair_records_one_event_for_each_boot() {
        test_util::install();
        crate::auth::init_credentials();
        warn_if_default_credentials();
        warn_if_default_credentials();
        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("default_credentials_used")]
        );
    }

    #[test]
    fn a_changed_pair_records_nothing() {
        test_util::install();
        set_credentials("operator", "secret");
        warn_if_default_credentials();
        assert_eq!(test_util::codes_after(0), []);
    }

    #[test]
    fn a_login_and_its_logout_record_one_event_each() {
        test_util::install();
        set_credentials("operator", "secret");
        crate::csprng::seed_csprng([0x42; 32]);
        let token = login("operator", "secret", None).expect("the pair matches");
        let cookie = std::format!("session={}", token.as_str());
        logout(Some(cookie.as_str()));
        logout(Some(cookie.as_str()));
        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("user_logged_in"), const_fnv1a("user_logged_out")]
        );
    }

    #[test]
    fn a_wrong_login_starts_no_session_and_records_nothing() {
        test_util::install();
        set_credentials("operator", "secret");
        assert!(login("operator", "wrong", None).is_none());
        assert!(login("", "", None).is_none());
        assert_eq!(test_util::codes_after(0), []);
    }

    #[test]
    fn a_login_ends_the_session_of_the_cookie_it_carries() {
        test_util::install();
        set_credentials("operator", "secret");
        crate::csprng::seed_csprng([0x42; 32]);
        let first = login("operator", "secret", None).expect("the pair matches");
        let cookie = std::format!("session={}", first.as_str());
        let second = login("operator", "secret", Some(cookie.as_str())).expect("the pair matches");
        assert!(!crate::session::validate_session(first.as_str()));
        assert!(crate::session::validate_session(second.as_str()));
    }

    #[test]
    fn ten_wrong_logins_record_one_event_with_the_count() {
        test_util::install();
        set_credentials("operator", "secret");
        for _ in 0..10 {
            assert!(login("operator", "wrong", None).is_none());
        }
        record_failure_counts();
        record_failure_counts();
        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("login_failed"));
        assert_eq!(records[0].args[..4], 10u32.to_le_bytes());
    }

    // A request with no header is anonymous, which is not a failure.
    #[test]
    fn a_failed_header_counts_and_an_absent_header_does_not() {
        test_util::install();
        set_credentials("operator", "secret");
        assert!(authenticate(None, None).is_ok());
        assert!(authenticate(Some("Basic !!!notbase64!!!"), None).is_err());
        // "operator:wrong" in base64 is "b3BlcmF0b3I6d3Jvbmc="
        assert!(authenticate(Some("Basic b3BlcmF0b3I6d3Jvbmc="), None).is_err());
        record_failure_counts();
        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("api_auth_failed"));
        assert_eq!(records[0].args[..4], 2u32.to_le_bytes());
    }

    #[test]
    fn a_period_without_failures_records_nothing() {
        test_util::install();
        record_failure_counts();
        assert_eq!(test_util::codes_after(0), []);
    }
}
