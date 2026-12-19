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

//! Front-panel descriptors.

/// An LCD controller that a front panel can carry. The name is the whole
/// fact of the machine: `ubos-display` holds how to drive each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LcdController {
    /// The ST7365P.
    St7365p,
}

/// The front panel of a machine.
#[derive(Clone, Copy)]
pub struct FrontPanelDescriptor {
    /// The LCD controller that the front panel carries.
    pub lcd: LcdController,
}

/// The Forge Axe front panel.
pub const FRONT_PANEL_FORGE_AXE: FrontPanelDescriptor = FrontPanelDescriptor {
    lcd: LcdController::St7365p,
};
