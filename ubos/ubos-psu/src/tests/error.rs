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

#[test]
fn error_init_failed_carries_kind() {
    let err: Error<core::convert::Infallible> =
        Error::InitFailed(embedded_hal_async::i2c::ErrorKind::Bus);
    match err {
        Error::InitFailed(kind) => {
            assert!(matches!(kind, embedded_hal_async::i2c::ErrorKind::Bus));
        }
        _ => panic!("BUG: variant mismatch"),
    }
}

// A reduced error keeps its variant, and a bus error keeps its kind.
#[test]
fn reduce_keeps_the_variant_and_the_bus_kind() {
    let flags = StatusFlags {
        overvoltage: true,
        ..StatusFlags::default()
    };
    assert!(matches!(
        Error::Bus(ErrorKind::ArbitrationLoss).reduce(),
        Error::Bus(ErrorKind::ArbitrationLoss)
    ));
    assert!(matches!(
        Error::<ErrorKind>::InitFailed(ErrorKind::Bus).reduce(),
        Error::InitFailed(ErrorKind::Bus)
    ));
    assert!(matches!(
        Error::<ErrorKind>::OutOfRange.reduce(),
        Error::OutOfRange
    ));
    assert!(matches!(
        Error::<ErrorKind>::Fault(flags).reduce(),
        Error::Fault(kept) if kept == flags
    ));
    assert!(matches!(
        Error::<ErrorKind>::Terminated.reduce(),
        Error::Terminated
    ));
    assert!(matches!(
        Error::<ErrorKind>::Timeout.reduce(),
        Error::Timeout
    ));
}

#[test]
fn failure_names_each_variant() {
    use embedded_hal_async::i2c::NoAcknowledgeSource;
    use ubos_events::Cause;

    let word = |error: Error<ErrorKind>| PsuFailure::from(&error).word();
    assert_eq!(word(Error::Bus(ErrorKind::ArbitrationLoss)), "bus");
    assert_eq!(
        word(Error::Bus(ErrorKind::NoAcknowledge(
            NoAcknowledgeSource::Address
        ))),
        "no_acknowledge"
    );
    assert_eq!(word(Error::InitFailed(ErrorKind::Bus)), "init_failed");
    assert_eq!(word(Error::OutOfRange), "out_of_range");
    assert_eq!(word(Error::Fault(StatusFlags::default())), "fault");
    assert_eq!(word(Error::Terminated), "terminated");
    assert_eq!(word(Error::Timeout), "timeout");
}
