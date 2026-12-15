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

//! Tests for [`ChainStats`] and [`Chains`].

use super::*;
extern crate std;

use super::ChainPresence;

/// The leading-zero bits of a difficulty-one target.
const DIFF_1_BITS: u32 = 32;

/// A target of power-of-two difficulty `2^log2`, built from its
/// leading-zero count as the drivers' targets are.
fn pow2_target(log2: u32) -> [u8; 32] {
    let bits = DIFF_1_BITS + log2;
    let mut target = [0u8; 32];
    target[31 - (bits / 8) as usize] = 0x80 >> (bits % 8);
    target
}

/// The difficulty-one target, so a solution against it counts one
/// share in every counter these tests read.
fn some_target() -> [u8; 32] {
    pow2_target(0)
}

#[test]
fn record_share_bumps_share_count_and_pool_slot() {
    let stats = ChainStats::new();
    stats.record_share(&some_target(), 2);

    assert_eq!(stats.valid_share_count().get(), 1);
    assert_eq!(stats.pool_shares(2).get(), 1);
    assert_eq!(stats.pool_shares(0).get(), 0);
}

// A solution found against a harder filter counts as that many shares in
// both counters, so a counter times 2^32 stays the hash count.
#[test]
fn record_share_weighs_a_solution_by_its_difficulty() {
    let stats = ChainStats::new();
    stats.record_share(&pow2_target(10), 1);
    stats.record_share(&some_target(), 1);

    assert_eq!(stats.valid_share_count().get(), 1024 + 1);
    assert_eq!(stats.pool_shares(1).get(), 1024 + 1);
}

#[test]
fn record_share_out_of_range_slot_still_counts_share() {
    let stats = ChainStats::new();
    stats.record_share(&some_target(), 99);

    assert_eq!(stats.valid_share_count().get(), 1);
    for slot in 0..MAX_POOL_SLOTS {
        assert_eq!(stats.pool_shares(slot).get(), 0);
    }
    assert_eq!(stats.pool_shares(99).get(), 0);
}

#[test]
fn active_pool_round_trips_and_rejects_out_of_range_slots() {
    let stats = ChainStats::new();
    assert_eq!(stats.active_pool(), None);

    stats.set_active_pool(Some(2));
    assert_eq!(stats.active_pool(), Some(2));

    stats.set_active_pool(Some(MAX_POOL_SLOTS));
    assert_eq!(stats.active_pool(), None);

    stats.set_active_pool(Some(0));
    stats.set_active_pool(None);
    assert_eq!(stats.active_pool(), None);
}

#[test]
fn clear_resets_bring_up_fields_but_not_lifetime_counters() {
    let stats = ChainStats::new();
    stats.record_share(&some_target(), 0);
    stats.set_presence(ChainPresence::Present { chips: 120 });
    stats.set_frequency(Frequency::from_khz(500_000));
    stats.set_active_pool(Some(1));

    stats.clear();

    assert_eq!(
        stats.valid_share_count().get(),
        1,
        "clear must not touch valid_share_count"
    );
    assert_eq!(
        stats.pool_shares(0).get(),
        1,
        "clear must not touch pool_shares"
    );
    assert_eq!(stats.chips(), 0);
    assert_eq!(stats.frequency().khz(), 0);
    assert_eq!(stats.active_pool(), None);
    assert_eq!(
        stats.presence(),
        ChainPresence::Unknown,
        "clear must reset presence"
    );
}

#[test]
fn a_failure_round_trips_until_the_chain_reset_clears_it() {
    let stats = ChainStats::new();
    assert_eq!(stats.failure(), None);

    for failure in [
        ChainFailure::ChipCount {
            found: 3,
            expected: u8::MAX,
        },
        ChainFailure::ConfigRefused,
        ChainFailure::LineLost,
    ] {
        stats.set_failure(failure);
        assert_eq!(stats.failure(), Some(failure));
        assert_eq!(stats.snapshot().failure, Some(failure));
    }

    stats.clear();
    assert_eq!(stats.failure(), None);
}

#[test]
fn presence_round_trips_and_updates_chips() {
    let stats = ChainStats::new();
    assert_eq!(stats.presence(), ChainPresence::Unknown);

    stats.set_presence(ChainPresence::Present { chips: 120 });
    assert_eq!(stats.presence(), ChainPresence::Present { chips: 120 });
    assert_eq!(stats.chips(), 120);

    stats.set_presence(ChainPresence::Absent);
    assert_eq!(stats.presence(), ChainPresence::Absent);
    assert_eq!(stats.chips(), 0);

    stats.set_presence(ChainPresence::Faulted { found: 3 });
    assert_eq!(stats.presence(), ChainPresence::Faulted { found: 3 });
    assert_eq!(stats.chips(), 0);
}

fn table() -> [ChainStats; 3] {
    [const { ChainStats::new() }; 3]
}

fn snapshot(table: &[ChainStats]) -> Chains {
    table.iter().map(ChainStats::snapshot).collect()
}

#[test]
fn present_chain_count_counts_only_present() {
    let table = table();
    table[0].set_presence(ChainPresence::Present { chips: 12 });
    table[1].set_presence(ChainPresence::Absent);
    table[2].set_presence(ChainPresence::Faulted { found: 5 });

    assert_eq!(snapshot(&table).present_chain_count(), 1);
}

#[test]
fn share_counts_sum_across_chains() {
    let table = table();
    for _ in 0..3 {
        table[0].record_share(&some_target(), 0);
    }
    for _ in 0..5 {
        table[1].record_share(&some_target(), 0);
    }

    assert_eq!(snapshot(&table).machine_valid_share_count().get(), 8);
    assert_eq!(table[0].valid_share_count().get(), 3);
    assert_eq!(table[1].valid_share_count().get(), 5);
    assert_eq!(table[2].valid_share_count().get(), 0);
}

#[test]
fn a_take_returns_the_count_since_the_last_take_and_resets_it() {
    let stats = ChainStats::new();
    stats.add_dropped_share();
    assert_eq!(stats.take_dropped_shares(), 1);
    assert_eq!(stats.take_dropped_shares(), 0);
}

#[test]
fn the_uart_errors_are_a_lifetime_count_in_the_snapshot() {
    let stats = ChainStats::new();
    stats.add_uart_error();
    stats.add_uart_error();
    assert_eq!(stats.uart_errors(), 2);
    assert_eq!(stats.snapshot().uart_errors, 2);
}

#[test]
fn the_error_counters_saturate_instead_of_wrapping() {
    let stats = ChainStats::new();
    stats.uart_errors.store(u32::MAX, Ordering::Relaxed);
    stats.dropped_shares.store(u32::MAX, Ordering::Relaxed);
    stats.add_uart_error();
    stats.add_dropped_share();
    assert_eq!(stats.uart_errors(), u32::MAX);
    assert_eq!(stats.take_dropped_shares(), u32::MAX);
}

#[test]
fn record_invalid_share_weighs_a_solution_by_its_difficulty() {
    const LOG2: u32 = 10;
    let stats = ChainStats::new();
    stats.record_invalid_share(&pow2_target(LOG2));
    stats.record_invalid_share(&some_target());

    assert_eq!(stats.invalid_share_count().get(), (1 << LOG2) + 1);
    assert_eq!(stats.valid_share_count().get(), 0);
}

#[test]
fn desync_bytes_saturate_instead_of_wrapping() {
    let stats = ChainStats::new();
    stats.add_desync_bytes(u32::MAX - 1);
    stats.add_desync_bytes(8);
    assert_eq!(stats.desync_bytes(), u32::MAX);
}

#[test]
fn a_snapshot_carries_the_fields_of_each_chain() {
    let table = table();
    let chain = &table[1];
    chain.set_presence(ChainPresence::Present { chips: 4 });
    chain.set_frequency(Frequency::from_khz(500_000));
    chain.set_active_pool(Some(1));
    chain.record_share(&some_target(), 1);
    chain.record_invalid_share(&some_target());
    chain.add_desync_bytes(3);

    let chains = snapshot(&table);
    let snapshots: std::vec::Vec<_> = chains.iter().collect();

    assert_eq!(snapshots.len(), 3);
    assert_eq!(snapshots[0].presence, ChainPresence::Unknown);
    assert_eq!(snapshots[1].chips(), 4);
    assert_eq!(snapshots[1].frequency.khz(), 500_000);
    assert_eq!(snapshots[1].active_pool, Some(1));
    assert_eq!(snapshots[1].valid_shares.get(), 1);
    assert_eq!(snapshots[1].pool_shares[1].get(), 1);
    assert_eq!(snapshots[1].invalid_shares.get(), 1);
    assert_eq!(snapshots[1].desync_bytes, 3);
    assert_eq!(chains.present_chain_count(), 1);
}
