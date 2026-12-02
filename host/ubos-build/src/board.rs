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

//! The linker setup of a board: the memory layout and the hints.

use std::fs;
use std::path::PathBuf;

/// The linker layout every board keeps beside its manifest.
const MEMORY_X: &str = "memory.x";

/// Wire up the linker for a cortex-m board.
///
/// Call it first in a board's `main`, before the build id is stamped:
/// `linker_be_nice` re-enters the build script binary as the linker's
/// error-handling script and exits from there, so whatever a board does
/// before the call also runs on that path.
///
/// # Panics
///
/// Panics for the reasons [`copy_memory_x`] gives.
pub fn cortex_m_board() {
    linker_be_nice();
    copy_memory_x();

    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rustc-link-arg=-Tdefmt.x");
    println!("cargo:rerun-if-changed=build.rs");

    // `config.rs` reads `UBOS_FW_VERSION` through `option_env!`; cargo does
    // not track that input, so without this an override silently reuses a
    // stale version baked into the image.
    println!("cargo:rerun-if-env-changed=UBOS_FW_VERSION");
}

/// Copy the board's `memory.x` into `$OUT_DIR` and put that directory on
/// the linker search path, so `link.x` finds the board's layout rather
/// than the one its HAL would supply.
///
/// A caller that emits any other `rerun-if-changed` directive must name
/// `build.rs` as well, because the first such directive replaces cargo's
/// default of re-running on any change in the package.
///
/// # Panics
///
/// Panics when `OUT_DIR` is unset or the copy fails, both of which are
/// cargo's side of the contract rather than anything the board can
/// handle.
pub fn copy_memory_x() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("BUG: OUT_DIR not set by cargo"));
    fs::copy(MEMORY_X, out_dir.join(MEMORY_X)).expect("BUG: failed to copy memory.x to OUT_DIR");
    println!("cargo:rustc-link-search={}", out_dir.display());
    println!("cargo:rerun-if-changed={MEMORY_X}");
}

/// Install this build script as the linker's error-handling script, and
/// serve that role when the linker calls back into it.
///
/// The linker passes the failure kind and the symbol as arguments, and
/// the re-entered binary exits before cargo reads any directive from it.
fn linker_be_nice() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 {
        let kind = &args[1];
        let what = &args[2];

        match kind.as_str() {
            "undefined-symbol" => match what.as_str() {
                "_defmt_timestamp" => {
                    eprintln!();
                    eprintln!(
                        "defmt not found - make sure defmt.x is added as a \
                         linker script and you have included use defmt_rtt as _;"
                    );
                    eprintln!();
                }
                "_stack_start" => {
                    eprintln!();
                    eprintln!("Is the linker script link.x missing?");
                    eprintln!();
                }
                _ => (),
            },
            _ => {
                std::process::exit(1);
            }
        }

        std::process::exit(0);
    }

    // The build script binary exists at a known path during execution.
    println!(
        "cargo:rustc-link-arg=--error-handling-script={}",
        std::env::current_exe()
            .expect("BUG: failed to get build script path")
            .display()
    );
}
