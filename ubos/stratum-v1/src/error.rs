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

//! Parse and encode error types.

/// A reason why one line from the pool gives no [`Rpc`](crate::Rpc).
#[derive(Debug)]
pub enum ParseError<'a> {
    /// The line, or one value in it, is not the JSON that the message needs.
    Json(serde_json_core::de::Error),
    /// The line names a method that this client does not handle. The value
    /// is the method name, borrowed from the line.
    UnknownMethod(&'a str),
    /// A field or an array element that the message needs is absent or has
    /// no usable value. The value is the name of that field.
    MissingField(&'static str),
    /// The line has neither an `id` nor a `method`, or a response has
    /// neither a result nor an error.
    InvalidShape,
    /// The line buffer is full and holds no newline.
    LineTooLong,
}

impl From<serde_json_core::de::Error> for ParseError<'_> {
    fn from(error: serde_json_core::de::Error) -> Self {
        ParseError::Json(error)
    }
}

/// A reason why an encoder wrote no request.
#[derive(Debug)]
pub enum EncodeError {
    /// The buffer cannot hold the request and its newline.
    BufferFull,
}
