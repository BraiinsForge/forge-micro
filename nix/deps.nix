# Copyright (C) 2026  Braiins Systems s.r.o.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.
#
# Braiins Systems s.r.o. reserves the right to grant any party a license
# to this program, or any part thereof, under any terms, and such a grant
# shall be considered distinct from the grant above.

# Shared dependency artifacts for the check cargo builds as a whole on
# crane: the bmm cross check of host-runner for its musl target. Without
# reused artifacts it recompiles the full dependency graph.
{
  src,
  patchedCratesOverlay,
  helpers,
  bmmCraneLib,
  bmmCc,
}:
let
  # A check-only bag: dependencies are `cargo check`ed, never linked.
  # crane stubs every path crate in the source, the pinned-and-patched
  # upstream crates among them, and a registry crate that depends on
  # one then compiles against an empty library. The overlay puts the
  # real patched trees back after the stubbing.
  checkBag =
    lib: extra:
    lib.buildDepsOnly (
      {
        inherit src;
        extraDummyScript = patchedCratesOverlay;
        doCheck = false;
        cargoBuildCommand = "true";
      }
      // extra
    );

in
rec {
  bmmArtifacts = checkBag bmmCraneLib (
    {
      cargoExtraArgs = "-p host-runner --target arm-unknown-linux-musleabi";
      # ubos-webui's build.rs runs as part of host-runner's dependency
      # closure, so it needs the hermetic dist too.
      nativeBuildInputs = [
        bmmCc
      ];
      CARGO_TARGET_ARM_UNKNOWN_LINUX_MUSLEABI_LINKER = "${bmmCc}/bin/armv5tel-unknown-linux-musleabi-gcc";
      ${helpers.ccVar "arm-unknown-linux-musleabi"} = "${bmmCc}/bin/armv5tel-unknown-linux-musleabi-gcc";
    }
    // helpers.webuiDistEnv
  );

}
