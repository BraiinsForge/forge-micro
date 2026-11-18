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

use core::future::Future;
use core::pin::pin;
use core::task::{Context, Poll, Waker};

use embedded_hal_async::i2c::Error as _;
use embedded_hal_async::i2c::{I2c as _, Operation};

use super::*;

#[test]
fn open_nonexistent_returns_error() {
    let result = I2c::open("/dev/i2c-does-not-exist");
    assert!(result.is_err());
}

#[test]
fn error_kind_maps_io_to_other() {
    let error = Error::Io(io::Error::from(io::ErrorKind::PermissionDenied));
    assert!(matches!(
        error.kind(),
        embedded_hal_async::i2c::ErrorKind::Other
    ));
}

/// Runs one transaction to its end.
///
/// The transfer is a blocking ioctl with no suspension point, so a
/// single poll completes it and the tests need no executor.
fn transact(bus: &mut I2c, operations: &mut [Operation<'_>]) -> Result<(), Error> {
    let future = pin!(bus.transaction(0x48, operations));
    match future.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("the transaction suspended"),
    }
}

/// Opens a character device that accepts the open and refuses the I2C
/// ioctl, which stands in for a bus the kernel reports an error on.
fn open_null() -> I2c {
    I2c::open("/dev/null").expect("/dev/null opens for reading and writing")
}

#[test]
fn transaction_refuses_more_operations_than_the_message_array_holds() {
    let mut bus = open_null();
    let mut buffers = [[0u8; 1]; MAX_MSGS + 1];
    let mut operations: Vec<Operation<'_>> = buffers
        .iter_mut()
        .map(|buffer| Operation::Read(buffer))
        .collect();

    let Err(Error::Io(error)) = transact(&mut bus, &mut operations) else {
        panic!("an oversized transaction was accepted");
    };

    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn transaction_reports_the_kernel_error_of_a_refused_transfer() {
    let mut bus = open_null();
    let mut read_buffer = [0xA5u8; 2];
    let mut operations = [Operation::Write(&[0x00]), Operation::Read(&mut read_buffer)];

    let Err(Error::Io(error)) = transact(&mut bus, &mut operations) else {
        panic!("a device without I2C support accepted the transfer");
    };

    assert_eq!(error.raw_os_error(), Some(libc::ENOTTY));
    assert_eq!(read_buffer, [0xA5; 2]);
}

#[test]
fn open_refuses_a_path_with_a_nul_byte() {
    let Err(error) = I2c::open("/dev/i2c\0-0") else {
        panic!("a path with a NUL byte was opened");
    };

    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn error_displays_and_exposes_the_wrapped_io_error() {
    let error = Error::from(io::Error::from_raw_os_error(libc::ENXIO));

    assert!(error.to_string().starts_with("i2c io: "));
    let source = std::error::Error::source(&error).expect("the io error is the source");
    let source = source
        .downcast_ref::<io::Error>()
        .expect("the source is the io error");
    assert_eq!(source.raw_os_error(), Some(libc::ENXIO));
}
