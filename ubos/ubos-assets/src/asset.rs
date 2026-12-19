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

//! The assets a partition holds, each named by one file name in the archive.

/// What an asset is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Asset {
    /// The logo in the header of the web pages.
    WebLogo,
    /// The icon of the browser tab.
    Favicon,
    /// A logo for the display, which the firmware stores and does not show.
    DisplayLogo,
}

impl Asset {
    /// Every asset, in the order the image tool writes them to the archive.
    pub const ALL: [Self; 3] = [Self::WebLogo, Self::Favicon, Self::DisplayLogo];

    /// The one file name in the archive that holds the asset, so the board
    /// and the image tool agree on it.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::WebLogo => "logo.svg",
            Self::Favicon => "icon.png",
            Self::DisplayLogo => "display.png",
        }
    }

    /// How the bytes of the asset are encoded.
    #[must_use]
    pub const fn format(self) -> Format {
        match self {
            Self::WebLogo => Format::Svg,
            Self::Favicon | Self::DisplayLogo => Format::Png,
        }
    }
}

/// How the bytes of an asset are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Format {
    /// SVG text, which the browser renders.
    Svg,
    /// A binary PNG bitmap.
    Png,
}
