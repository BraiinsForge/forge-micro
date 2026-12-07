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

use super::*;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use rusty_fork::rusty_fork_test;

fn run<F: core::future::Future>(future: F) -> F::Output {
    use crate::clock::BlockOnMock as _;
    future.block_on_mock()
}

const ADDRESS: u8 = 0x40;
const INIT_WRITE: [u8; 2] = [0x00, 0x01];

/// A device whose init is one write, so these tests read the lock
/// protocol and the init sequence of no driver.
struct TestDevice<I>(core::marker::PhantomData<I>);

impl<I: embedded_hal_async::i2c::I2c> Device for TestDevice<I> {
    type Bus = I;
    type Config = ();
    type BusError = I::Error;

    async fn init(bus: &mut I, _config: &mut ()) -> Result<Option<ModelString>, Error<I::Error>> {
        bus.write(ADDRESS, &INIT_WRITE).await.map_err(Error::Bus)?;
        Ok(None)
    }
}

fn init_transactions() -> [Transaction; 1] {
    [Transaction::write(ADDRESS, INIT_WRITE.to_vec())]
}

/// Build a `Shared` over a mock bus, and return a second handle on the
/// same expectation queue. `Mock` clones share that queue through an
/// `Arc`, so the clone is how a test calls `done()` without reaching
/// past `Shared` for the bus it guards.
fn shared_with_bus(transactions: &[Transaction]) -> (Shared<TestDevice<Mock>>, Mock) {
    let bus = Mock::new(transactions);
    (Shared::new(bus.clone(), ()), bus)
}

#[test]
fn acquire_runs_the_full_init_sequence() {
    let (shared, mut bus) = shared_with_bus(&init_transactions());
    run(shared.acquire()).expect("BUG: init failed");
    bus.done();
}

#[test]
fn acquire_runs_init_once_and_caches_the_success() {
    let (shared, mut bus) = shared_with_bus(&init_transactions());
    // The guard has to go before the second call: `acquire` takes the
    // same lock and would otherwise wait on a future nothing wakes.
    drop(run(shared.acquire()).expect("BUG: first init failed"));
    // The mock holds exactly one init sequence, so a second run of it
    // would fail here rather than at `done` below.
    drop(run(shared.acquire()).expect("BUG: cached init returned error"));
    bus.done();
}

#[test]
fn acquire_caches_the_failure_kind() {
    // The init write gets a NACK.
    let expectations = [Transaction::write(ADDRESS, INIT_WRITE.to_vec()).with_error(
        embedded_hal_async::i2c::ErrorKind::NoAcknowledge(
            embedded_hal_async::i2c::NoAcknowledgeSource::Address,
        ),
    )];
    let (shared, mut bus) = shared_with_bus(&expectations);
    let first = run(shared.acquire());
    assert!(matches!(first.err(), Some(Error::Bus(_))));
    // The second caller never reaches the bus and reports the kind the
    // first attempt recorded.
    let second = run(shared.acquire());
    assert!(matches!(
        second.err(),
        Some(Error::InitFailed(ErrorKind::NoAcknowledge(_)))
    ));
    bus.done();
}

rusty_fork_test! {
    #[test]
    fn a_failed_init_records_one_event_with_its_cause() {
        use ubos_events::{Cause, const_fnv1a, test_util};

        test_util::install();
            let expectations = [
            Transaction::write(ADDRESS, INIT_WRITE.to_vec()).with_error(
                embedded_hal_async::i2c::ErrorKind::NoAcknowledge(
                    embedded_hal_async::i2c::NoAcknowledgeSource::Address,
                ),
            ),
        ];
        let (shared, mut bus) = shared_with_bus(&expectations);
        assert!(run(shared.acquire()).is_err());
        // The second caller gets the stored failure, which is no new one.
        assert!(run(shared.acquire()).is_err());
        bus.done();

        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("psu_init_failed"));
        assert_eq!(records[0].args[0], crate::PsuFailure::NoAcknowledge.code());
    }
}
