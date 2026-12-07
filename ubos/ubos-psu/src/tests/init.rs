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
use embedded_hal_async::i2c::I2c;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use rusty_fork::rusty_fork_test;

fn run<F: core::future::Future>(future: F) -> F::Output {
    use crate::clock::BlockOnMock as _;
    future.block_on_mock()
}

const ADDRESS: u8 = 0x40;
const INIT_WRITE: [u8; 2] = [0x00, 0x01];

/// An init of one write, so these tests read the gate and the init
/// sequence of no driver.
async fn init(bus: &mut Mock) -> Result<(), Error<ErrorKind>> {
    bus.write(ADDRESS, &INIT_WRITE).await.map_err(Error::Bus)
}

fn refused_write() -> [Transaction; 1] {
    [
        Transaction::write(ADDRESS, INIT_WRITE.to_vec()).with_error(ErrorKind::NoAcknowledge(
            embedded_hal_async::i2c::NoAcknowledgeSource::Address,
        )),
    ]
}

#[test]
fn ensure_runs_the_init_once_and_keeps_the_success() {
    // The mock holds one init sequence, so a second run of it would fail
    // here and not at `done` below.
    let mut bus = Mock::new(&[Transaction::write(ADDRESS, INIT_WRITE.to_vec())]);
    let mut gate = InitGate::new();
    assert!(!gate.is_initialized());
    run(gate.ensure(init(&mut bus))).expect("BUG: the init failed");
    run(gate.ensure(init(&mut bus))).expect("BUG: the kept success is an error");
    assert!(gate.is_initialized());
    bus.done();
}

#[test]
fn ensure_keeps_the_kind_of_a_failure() {
    let mut bus = Mock::new(&refused_write());
    let mut gate = InitGate::new();
    let first = run(gate.ensure(init(&mut bus)));
    assert!(matches!(first, Err(Error::Bus(_))));
    // The second call never reaches the bus and reports the kind that
    // the first attempt recorded.
    let second = run(gate.ensure(init(&mut bus)));
    assert!(matches!(
        second,
        Err(Error::InitFailed(ErrorKind::NoAcknowledge(_)))
    ));
    assert!(!gate.is_initialized());
    bus.done();
}

#[test]
fn ensure_runs_the_init_again_after_a_transfer_that_ran_out_of_time() {
    use crate::Timed;

    let mut gate = InitGate::new();
    let stuck = run(gate.ensure(async { Err(Error::Bus(Timed::<ErrorKind>::Timeout)) }));
    assert!(matches!(stuck, Err(Error::Bus(Timed::Timeout))));
    let answered: Result<(), Error<Timed<ErrorKind>>> = run(gate.ensure(async { Ok(()) }));
    answered.expect("BUG: the gate kept the transfer that ran out of time");
    assert!(gate.is_initialized());
}

rusty_fork_test! {
    #[test]
    fn a_failed_init_records_one_event_with_its_cause() {
        use ubos_events::{Cause, const_fnv1a, test_util};

        test_util::install();
        let mut bus = Mock::new(&refused_write());
        let mut gate = InitGate::new();
        assert!(run(gate.ensure(init(&mut bus))).is_err());
        // The second call gets the stored failure, which is no new one.
        assert!(run(gate.ensure(init(&mut bus))).is_err());
        bus.done();

        let records = test_util::records_after(0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, const_fnv1a("psu_init_failed"));
        assert_eq!(records[0].args[0], crate::PsuFailure::NoAcknowledge.code());
    }
}
