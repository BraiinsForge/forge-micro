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

//! The version of the image, which a step after the build writes.
//!
//! The build does not know its version, so two builds of one source are
//! the same bytes. The image holds a symbol of a fixed size instead, and
//! a host tool writes the version of the tree in it before the image is
//! flashed or packed.

#[cfg(test)]
#[path = "tests/build_id.rs"]
mod tests;

/// The size of the symbol, and so the most bytes a build id has. A
/// shorter id ends at the first NUL.
pub const BUILD_ID_LEN: usize = 48;

/// What an image reports when no tool stamped it.
const UNSTAMPED: &str = "unstamped";

/// What an image reports when the stamped bytes are not text.
const INVALID: &str = "invalid";

/// What stands between the parts of a build id.
const SEPARATOR: char = '.';

/// The digits of the time of a stamp, `yymmddHHMMSS`.
const TIME_LEN: usize = 12;

/// The digits of the commit.
const COMMIT_LEN: usize = 7;

/// What follows the commit of a tree that held changes.
const DIRTY: &str = ".dirty";

/// The build id, under the symbol name a host tool finds in the ELF to
/// write the id and to read it back. The linker refuses a second
/// definition of the name, so an image holds one id.
#[used]
#[unsafe(export_name = "UBOS_BUILD_ID")]
static BUILD_ID_SYMBOL: [u8; BUILD_ID_LEN] = padded(UNSTAMPED);

/// `text` at the start of a symbol, and NUL in the bytes after it.
const fn padded(text: &str) -> [u8; BUILD_ID_LEN] {
    let mut symbol = [0; BUILD_ID_LEN];
    let (start, _) = symbol.split_at_mut(text.len());
    start.copy_from_slice(text.as_bytes());
    symbol
}

/// The text a symbol holds, which ends at its first NUL.
fn text(symbol: &[u8; BUILD_ID_LEN]) -> &str {
    let len = symbol
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(BUILD_ID_LEN);
    symbol
        .get(..len)
        .and_then(|bytes| core::str::from_utf8(bytes).ok())
        .unwrap_or(INVALID)
}

/// The build id of an image, and the parts of it that tell one image
/// from another, each short enough for the value of a metric label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildId {
    id: &'static str,
    release: &'static str,
    built: Option<&'static str>,
    commit: Option<&'static str>,
}

impl BuildId {
    /// The id and its parts. An id with no time and no commit, such as a
    /// release tag or the text of an image that nothing stamped, is the
    /// release whole.
    fn new(id: &'static str) -> Self {
        let Some((release, built, commit)) = split(id) else {
            return Self {
                id,
                release: id,
                built: None,
                commit: None,
            };
        };
        Self {
            id,
            release,
            built: Some(built),
            commit: Some(commit),
        }
    }

    /// The whole id, as `2026.12.rc.1.261210143015.9b41c07.dirty`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.id
    }

    /// The release tag the image was built from, as `2026.12.rc.1`.
    #[must_use]
    pub fn release(self) -> &'static str {
        self.release
    }

    /// The UTC time of the stamp, as `261210143015`. An image that its
    /// release tag names alone has none.
    #[must_use]
    pub fn built(self) -> Option<&'static str> {
        self.built
    }

    /// The first digits of the commit, with `.dirty` for a tree that held
    /// changes. An image that its release tag names alone has none.
    #[must_use]
    pub fn commit(self) -> Option<&'static str> {
        self.commit
    }
}

/// The release, the time and the commit of an id of the form
/// `<release>.<time>.<commit>[.dirty]`.
fn split(id: &str) -> Option<(&str, &str, &str)> {
    let clean = id.strip_suffix(DIRTY).unwrap_or(id);
    let (rest, hash) = clean.rsplit_once(SEPARATOR)?;
    let (release, built) = rest.rsplit_once(SEPARATOR)?;
    let is_hash = hash.len() == COMMIT_LEN && hash.bytes().all(|b| b.is_ascii_hexdigit());
    let is_time = built.len() == TIME_LEN && built.bytes().all(|b| b.is_ascii_digit());
    if !is_hash || !is_time {
        return None;
    }
    let (_, commit) = id.split_at_checked(rest.len() + SEPARATOR.len_utf8())?;
    Some((release, built, commit))
}

/// The build id of the running image.
#[must_use]
pub fn build_id() -> BuildId {
    let symbol: &'static [u8; BUILD_ID_LEN] = &BUILD_ID_SYMBOL;
    // The compiler knows the bytes it built the symbol with and would
    // read those, not the bytes a stamp wrote after the build. It cannot
    // know what a volatile read gives, so it reads the image.
    // SAFETY: the pointer is to a live local of the type that is read.
    let symbol = unsafe { core::ptr::read_volatile(&raw const symbol) };
    BuildId::new(text(symbol))
}
