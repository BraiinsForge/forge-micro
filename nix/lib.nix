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

# Small helpers shared by more than one flake module: the
# `CC_<target>` env-var name cc-rs expects, the ARM cross-CC attrset
# every ARM crane derivation carries, the xtensa cross-build env of the
# esp devshell and of the Xtensa unit plans, the dashboard dist path every
# derivation compiling ubos-webui sets, and the build id the images set,
# because the sandbox has no .git for the build script to read, with the
# OTA version and the file stem that go with it. The
# gates and the dev shells leave the build id unset: a gate stamped with
# the commit would rebuild on every commit, and a dev build stamps
# itself from its checkout. Defined once here so the copies in checks.nix
# and the image modules cannot drift apart.
{
  pkgs,
  buildIdEnv,
  webuiDist,
  espToolchain,
  xtensaEspToolchain,
  patchedCrates,
  # Directory the workspace `[patch]` table points at, relative to the
  # repository root the shell is entered from. A consumer that imports
  # this module and reaches these crates through a submodule has to say
  # so: its `[patch]` paths are prefixed, and a hook writing to the
  # unprefixed path would create a directory cargo never reads.
  patchesDir ? "patches",
}:
rec {
  ccVar = target: "CC_${builtins.replaceStrings [ "-" "." ] [ "_" "_" ] target}";

  # Shell-hook fragment for every cargo-running dev shell. The
  # workspace `[patch]` table points at ${patchesDir}/<crate>, which the
  # repo no longer carries for the pinned-and-patched upstream crates;
  # symlink each materialized tree from the store into the working
  # tree so cargo resolves it. A real directory at the path is left
  # alone: it is either the not-yet-removed vendored tree on an older
  # commit or a local unpacked copy being hacked on, and both should
  # win over the store tree. The shells are entered from the
  # repository root by convention; elsewhere there is nothing to link.
  #
  # A link that already names this store path is left as it is, which
  # the last condition is for. `ln -sfnT` replaces a symlink whether or
  # not the target moved, and replacing an entry moves the mtime of the
  # directory holding it. Cargo reads that mtime for every
  # `rerun-if-changed` naming the directory, so an unconditional relink
  # re-runs those build scripts on each shell entry. A script that
  # stamps a build id from the wall clock then hands the crate a new
  # value with nothing edited, and the crate rebuilds every time.
  linkPatchedCrates = pkgs.lib.concatStrings (
    pkgs.lib.mapAttrsToList (name: drv: ''
      if [ -d "${patchesDir}" ] \
        && { [ ! -e "${patchesDir}/${name}" ] || [ -L "${patchesDir}/${name}" ]; } \
        && [ "$(readlink "${patchesDir}/${name}" 2>/dev/null)" != "${drv}" ]; then
        ln -sfnT ${drv} "${patchesDir}/${name}"
      fi
    '') patchedCrates
  );

  armCc = target: {
    "${ccVar target}" = "${pkgs.gcc-arm-embedded}/bin/arm-none-eabi-gcc";
  };

  inherit buildIdEnv;
  buildId =
    buildIdEnv.UBOS_BUILD_COMMIT
    + (if buildIdEnv.UBOS_BUILD_DIRTY == "" then "" else "-dirty")
    + "-"
    + buildIdEnv.UBOS_BUILD_STAMP;

  # The OTA version an image reports. A pure build gives 1, because the
  # sandbox strips the caller's environment; pass --impure to propagate
  # UBOS_FW_VERSION.
  fwVersion =
    let
      v = builtins.getEnv "UBOS_FW_VERSION";
    in
    if v == "" then "1" else v;

  # The name of a shipped file without its extension: the board, the OTA
  # version, and the build id the image reports, so a file and the board
  # running it show the same id.
  stem = name: "${name}-v${fwVersion}-${buildId}";

  # Points ubos-webui's build.rs at the hermetic Rsbuild output so the
  # crate check never runs `npm` in the offline sandbox. build.rs reads
  # the two prebuilt pages from this directory and gzips
  # them.
  webuiDistEnv = {
    UBOS_WEBUI_DIST = "${webuiDist}";
  };

  # The derivation itself, for the check that holds its input list
  # level with build.rs.
  inherit webuiDist;

  # The same variable on an interactive shell, so a `cargo build` in it
  # embeds the pages a check does and never runs `npm`; the header of
  # nix/shells.nix says why every Rust shell carries it. Written once
  # here because the pair's other flake hosts shells of its own and
  # wraps them with this.
  withWebuiDist = shell: shell.overrideAttrs (_: webuiDistEnv);

  # `tuicr` on an interactive shell, for a review of a diff in the
  # terminal. Written here for the reason `withWebuiDist` is.
  withTuicr =
    shell:
    shell.overrideAttrs (old: {
      nativeBuildInputs = (old.nativeBuildInputs or [ ]) ++ [ pkgs.tuicr ];
    });

  # Everything every interactive shell carries, as one wrapper. Both
  # flakes of the pair wrap their shells with it, so an addition here
  # reaches each of them.
  withShellTools = shell: withTuicr (withWebuiDist shell);

  # Xtensa cross-build env of the esp devshell and of the Xtensa target
  # in nix/esp.nix: rust-src for -Z build-std in the shell, the
  # espressif cross-gcc for the secp256k1-sys C build script, and
  # -mlongcalls so its memset/memcpy can be reached from text sections
  # beyond the xtensa call8 range. The switch tables setting repeats the
  # one in firmware/esp32s3/.cargo/config.toml, which says why the board
  # needs it. A plan runs cargo from the workspace root, where that file
  # is out of cargo's discovery path, so the value is stated here for
  # the image and the gates to build the layout the board's own config
  # builds.
  espCrossEnv = {
    ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM = "false";
    RUST_SRC_PATH = "${espToolchain}/lib/rustlib/src/rust/library";
    CC_xtensa_esp32s3_none_elf = "${xtensaEspToolchain}/bin/xtensa-esp32s3-elf-gcc";
    CFLAGS_xtensa_esp32s3_none_elf = "-mlongcalls";
  };

  # Linker rustflags for the esp32s3 target. A plan runs cargo from the
  # workspace root, so firmware/esp32s3/.cargo/config.toml is out of
  # cargo's discovery path; without -Tlinkall.x the linker uses default
  # section placement and secp256k1-sys's memset/memcpy calls overflow
  # the xtensa windowed-call range.
  espRustflags = {
    CARGO_TARGET_XTENSA_ESP32S3_NONE_ELF_RUSTFLAGS = "-Clink-arg=-Tlinkall.x -Clink-arg=-Tdefmt.x -Clink-arg=-nostartfiles";
  };
}
