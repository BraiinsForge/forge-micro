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
use core::convert::Infallible;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};

fn run<F: core::future::Future>(future: F) -> F::Output {
    use crate::clock::BlockOnMock as _;
    future.block_on_mock()
}

const ADDRESS: u8 = 0x40;

/// A bus whose part holds every transfer and never ends one.
struct Stuck;

impl ErrorType for Stuck {
    type Error = Infallible;
}

impl I2c for Stuck {
    async fn transaction(
        &mut self,
        _address: SevenBitAddress,
        _operations: &mut [Operation<'_>],
    ) -> Result<(), Infallible> {
        core::future::pending().await
    }
}

#[test]
fn transfer_of_a_healthy_bus_reaches_it_as_the_part_made_it() {
    let expectations = [
        Transaction::write(ADDRESS, vec![0x01, 0x02]),
        Transaction::write_read(ADDRESS, vec![0x03], vec![0x04]),
        Transaction::read(ADDRESS, vec![0x05]),
    ];
    let mock = Mock::new(&expectations);
    let mut bus = Bounded::new(mock.clone());
    let mut byte = [0];
    run(bus.write(ADDRESS, &[0x01, 0x02])).expect("BUG: the write failed");
    run(bus.write_read(ADDRESS, &[0x03], &mut byte)).expect("BUG: the write-read failed");
    assert_eq!(byte, [0x04]);
    run(bus.read(ADDRESS, &mut byte)).expect("BUG: the read failed");
    assert_eq!(byte, [0x05]);
    mock.clone().done();
}

#[test]
fn error_of_the_bus_keeps_its_kind() {
    let refused = ErrorKind::NoAcknowledge(embedded_hal_async::i2c::NoAcknowledgeSource::Address);
    let mock = Mock::new(&[Transaction::write(ADDRESS, vec![0x01]).with_error(refused)]);
    let mut bus = Bounded::new(mock.clone());
    let error = run(bus.write(ADDRESS, &[0x01])).expect_err("BUG: the refused write passed");
    assert!(!error.is_timeout());
    assert_eq!(embedded_hal_async::i2c::Error::kind(&error), refused);
    mock.clone().done();
}

#[test]
fn transfer_that_a_part_holds_ends_as_a_timeout() {
    let mut bus = Bounded::new(Stuck);
    let started = embassy_time::Instant::now();
    let error = run(bus.write(ADDRESS, &[0x01])).expect_err("BUG: the stuck write passed");
    assert!(error.is_timeout());
    assert_eq!(started.elapsed(), TRANSFER_TIMEOUT);
}

#[test]
fn timeout_of_a_transfer_is_the_timeout_of_a_command_and_of_an_event() {
    use ubos_events::Cause;

    let error = crate::Error::Bus(Timed::<Infallible>::Timeout);
    assert_eq!(
        crate::PsuFailure::from(&error).word(),
        crate::PsuFailure::Timeout.word()
    );
    assert!(matches!(error.reduce(), crate::Error::Timeout));
}
