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

//! The five logging macros, each a call of the backend's macro of the
//! same name.

/// Logs a line at the info level, with the format syntax of the backend.
#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => { $crate::__backend::info!($($arg)*) };
}

/// Logs a line at the warn level, with the format syntax of the backend.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => { $crate::__backend::warn!($($arg)*) };
}

/// Logs a line at the error level, with the format syntax of the backend.
#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => { $crate::__backend::error!($($arg)*) };
}

/// Logs a line at the debug level, with the format syntax of the backend.
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => { $crate::__backend::debug!($($arg)*) };
}

/// Logs a line at the trace level, with the format syntax of the backend.
#[macro_export]
macro_rules! trace {
    ($($arg:tt)*) => { $crate::__backend::trace!($($arg)*) };
}
