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

use rusty_fork::rusty_fork_test;
use ubos_events::{Cause, const_fnv1a, test_util};

use crate::ota::{ConfirmOutcome, OtaCause, OtaError, ota_session, record_confirm};

/// Every error with the word of its cause.
const CAUSES: [(OtaError, &str); 9] = [
    (OtaError::NoPartitionTable, "no_table"),
    (OtaError::SlotOverflow, "slot_overflow"),
    (OtaError::Flash, "flash"),
    (OtaError::ShortUpload, "short_upload"),
    (OtaError::WrongHardware, "hardware"),
    (OtaError::Connection, "connection"),
    (OtaError::InvalidImage, "invalid_image"),
    (OtaError::OffsetMismatch, "offset"),
    (OtaError::ShortChunk, "short_chunk"),
];

#[test]
fn each_error_has_the_cause_of_its_word_and_place() {
    assert_eq!(CAUSES.len(), OtaCause::WORDS.len());
    for (error, word) in CAUSES {
        let cause = OtaCause::from(error);
        assert_eq!(OtaCause::WORDS[usize::from(cause.code())], word);
        assert_eq!(cause.code(), error as u8 - 1);
    }
}

rusty_fork_test! {
    #[test]
    fn an_upload_that_installs_records_its_start_and_its_install() {
        test_util::install();
        ota_session().begin();
        ota_session().rebooting();

        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("ota_started"), const_fnv1a("ota_installed")]
        );
    }

    #[test]
    fn a_failure_records_its_cause() {
        test_util::install();
        ota_session().record_error(OtaError::WrongHardware);

        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("ota_failed"));
        assert_eq!(records[0].args[0], OtaCause::WrongHardware.code());
    }

    #[test]
    fn an_idle_abort_records_the_timeout() {
        test_util::install();
        ota_session().timeout();

        assert_eq!(test_util::codes_after(0), [const_fnv1a("ota_timed_out")]);
    }

    #[test]
    fn a_second_error_of_one_upload_records_no_second_event() {
        test_util::install();
        ota_session().begin();
        ota_session().record_error(OtaError::Flash);
        ota_session().record_error(OtaError::Connection);

        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("ota_started"), const_fnv1a("ota_failed")]
        );
    }

    #[test]
    fn a_begin_that_fails_after_a_failed_upload_is_recorded() {
        test_util::install();
        ota_session().begin();
        ota_session().record_error(OtaError::Connection);
        ota_session().begin_failed(OtaError::Flash);

        assert_eq!(
            test_util::codes_after(0),
            [
                const_fnv1a("ota_started"),
                const_fnv1a("ota_failed"),
                const_fnv1a("ota_failed")
            ]
        );
    }

    #[test]
    fn a_confirm_records_its_outcome() {
        test_util::install();
        record_confirm(ConfirmOutcome::Confirmed);
        record_confirm(ConfirmOutcome::Failed);

        assert_eq!(
            test_util::codes_after(0),
            [const_fnv1a("ota_confirmed"), const_fnv1a("ota_confirm_failed")]
        );
    }

    #[test]
    fn a_revert_is_recorded_once() {
        test_util::install();
        record_confirm(ConfirmOutcome::Reverted);
        record_confirm(ConfirmOutcome::Reverted);

        assert_eq!(test_util::codes_after(0), [const_fnv1a("ota_reverted")]);
    }

    #[test]
    fn a_revert_after_an_update_is_recorded_again() {
        test_util::install();
        record_confirm(ConfirmOutcome::Reverted);
        ota_session().begin();
        record_confirm(ConfirmOutcome::Reverted);

        assert_eq!(
            test_util::codes_after(0),
            [
                const_fnv1a("ota_reverted"),
                const_fnv1a("ota_started"),
                const_fnv1a("ota_reverted")
            ]
        );
    }

    // The scan reads the ring in batches, so the revert has to be found
    // behind more records than one batch holds.
    #[test]
    fn a_revert_behind_many_records_is_recorded_once() {
        test_util::install();
        record_confirm(ConfirmOutcome::Reverted);
        for _ in 0..40 {
            record_confirm(ConfirmOutcome::Confirmed);
        }
        record_confirm(ConfirmOutcome::Reverted);

        let reverts = test_util::codes_after(0)
            .into_iter()
            .filter(|code| *code == const_fnv1a("ota_reverted"))
            .count();
        assert_eq!(reverts, 1);
    }
}
