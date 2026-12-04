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

//! Tests for the count events of a pool slot.

use rusty_fork::rusty_fork_test;
use ubos_events::{const_fnv1a, test_util};

use super::{CountsTold, PoolMetrics};

const POOL: u8 = 1;

rusty_fork_test! {
    // A pool that rejects each share must write one record for each
    // period, however many shares it rejected.
    #[test]
    fn a_pool_that_rejects_each_share_records_one_event_for_each_period() {
        test_util::install();
        let metrics = PoolMetrics::new();
        let mut told = CountsTold::default();
        for _ in 0..10 {
            metrics.record_share_rejected(1);
        }
        told.record(POOL, &metrics.snapshot());
        told.record(POOL, &metrics.snapshot());
        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("pool_shares_rejected"));
        assert_eq!(records[0].args[..5], [POOL, 10, 0, 0, 0]);
    }

    #[test]
    fn a_period_without_growth_records_nothing() {
        test_util::install();
        let metrics = PoolMetrics::new();
        let mut told = CountsTold::default();
        told.record(POOL, &metrics.snapshot());
        assert_eq!(test_util::codes_after(0), []);
    }

    #[test]
    fn each_count_records_its_own_event() {
        test_util::install();
        let metrics = PoolMetrics::new();
        let mut told = CountsTold::default();
        metrics.record_job_dropped();
        metrics.record_solution_stale();
        metrics.record_solution_stale();
        told.record(POOL, &metrics.snapshot());
        let records = test_util::records_after(0);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].code, const_fnv1a("pool_jobs_dropped"));
        assert_eq!(records[1].code, const_fnv1a("pool_stale_solutions"));
        assert_eq!(records[1].args[1], 2);
    }
}
