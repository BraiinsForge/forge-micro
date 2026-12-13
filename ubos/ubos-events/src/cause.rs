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

/// A fault reason that an event records as one byte and the catalog shows
/// as a word.
///
/// Declared by [`cause!`](crate::cause), which numbers the words from zero
/// in declaration order. The words of a cause only grow at the end, because
/// a record written by older firmware stores the number.
pub trait Cause: Copy {
    /// The word of each value, indexed by its number.
    const WORDS: &'static [&'static str];

    /// The number a record stores for this value.
    fn code(self) -> u8;

    /// The word of this value.
    fn word(self) -> &'static str {
        Self::WORDS[usize::from(self.code())]
    }
}

/// Returns `true` if every word is non-empty and holds only lower-case
/// letters, digits and `_`, so the catalog needs no JSON escape for it, and
/// a cause has no more values than a byte can number.
#[must_use]
pub const fn words_valid(words: &[&str]) -> bool {
    if words.is_empty() || words.len() > 256 {
        return false;
    }
    let mut word = 0;
    while word < words.len() {
        let bytes = words[word].as_bytes();
        if bytes.is_empty() {
            return false;
        }
        let mut index = 0;
        while index < bytes.len() {
            let byte = bytes[index];
            if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_') {
                return false;
            }
            index += 1;
        }
        word += 1;
    }
    true
}

/// Declares a cause enum for an event argument.
///
/// ```rust
/// ubos_events::cause! {
///     /// Why an update failed.
///     pub enum OtaCause {
///         /// The image failed its check.
///         Verify = "verify",
///         Image = "image",
///     }
/// }
/// assert_eq!(<OtaCause as ubos_events::Cause>::word(OtaCause::Image), "image");
/// ```
///
/// The words hold lower-case letters, digits and `_`, which the build
/// checks. The enum and its variants take doc comments and other
/// attributes, and the macro adds the word to the doc of each variant.
/// The macro implements [`Cause`].
#[macro_export]
macro_rules! cause {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $( $(#[$variant_meta:meta])* $variant:ident = $word:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        $vis enum $name {
            $(
                $(#[$variant_meta])*
                #[doc = concat!("Recorded as the word `", $word, "`.")]
                $variant
            ),+
        }

        impl $crate::Cause for $name {
            const WORDS: &'static [&'static str] = &[ $( $word ),+ ];

            fn code(self) -> u8 {
                self as u8
            }
        }

        const _: () = assert!(
            $crate::words_valid(<$name as $crate::Cause>::WORDS),
            "cause words must be lower-case letters, digits or `_`, at most 256"
        );
    };
}

#[cfg(test)]
#[path = "tests/cause.rs"]
mod tests;
