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
# derivation compiling ubos-webui sets, and the builder of the output
# rows of an image. Defined once here so the copies in checks.nix and
# the image modules cannot drift apart.
{
  pkgs,
  webuiDist,
  espToolchain,
  xtensaEspToolchain,
  patchedCrates,
  # Directory the workspace `[patch]` table points at, relative to the
  # repository root. A consumer that imports
  # this module and reaches these crates through a submodule has to say
  # so: its `[patch]` paths are prefixed, and a hook writing to the
  # unprefixed path would create a directory cargo never reads.
  patchesDir ? "patches",
}:
rec {
  ccVar = target: "CC_${builtins.replaceStrings [ "-" "." ] [ "_" "_" ] target}";

  # Shell-hook fragment that links each patched crate from the store to
  # ${patchesDir}/<crate>, where the workspace `[patch]` table reads it.
  # The directory is taken from the top of the checkout the shell stands
  # in or from its superproject, and only where the `Cargo.toml` names
  # it, so no link lands outside the workspace that reads it.
  linkPatchedCrates = ''
    ubosPatches=
    for ubosRoot in \
      "$(git rev-parse --show-toplevel 2>/dev/null)" \
      "$(git rev-parse --show-superproject-working-tree 2>/dev/null)"; do
      if [ -d "$ubosRoot/${patchesDir}" ] \
        && grep -qs '"${patchesDir}/' "$ubosRoot/Cargo.toml"; then
        ubosPatches=$ubosRoot/${patchesDir}
        break
      fi
    done
  ''
  + pkgs.lib.concatStrings (
    # A real directory at the path wins over the store tree, because it
    # is a local copy being worked on. A link that already names the
    # store path stays, because a relink moves the mtime of the
    # directory and cargo then re-runs every build script whose
    # `rerun-if-changed` names it.
    pkgs.lib.mapAttrsToList (name: drv: ''
      if [ -n "$ubosPatches" ] \
        && { [ ! -e "$ubosPatches/${name}" ] || [ -L "$ubosPatches/${name}" ]; } \
        && [ "$(readlink "$ubosPatches/${name}" 2>/dev/null)" != "${drv}" ]; then
        ln -sfnT ${drv} "$ubosPatches/${name}"
      fi
    '') patchedCrates
  )
  + ''
    unset ubosPatches ubosRoot
  '';

  armCc = target: {
    "${ccVar target}" = "${pkgs.gcc-arm-embedded}/bin/arm-none-eabi-gcc";
  };

  # One output row of nix/images.nix: the file of the extension `ext`
  # that the shell lines `cut` make from the ELF "$elf" at "$file". The
  # package cuts it from the unstamped ELF and runs `guard` on it, and
  # the copy app cuts it again from a copy that holds the version,
  # because a nix build cannot read the tags that make the version.
  mkRow =
    {
      name,
      ext,
      # The label the copy app prints.
      what,
      # The path of the unstamped ELF.
      elf,
      cut,
      runtimeInputs ? [ ],
      # The shell lines that check the file at the shell word `file`.
      guard ? _file: "",
    }:
    let
      pack = pkgs.writeShellApplication {
        name = "${name}-${ext}-pack";
        inherit runtimeInputs;
        text = ''
          elf="$1"
          file="$2"
        ''
        + cut;
      };
      file = ''"$out/${name}.${ext}"'';
    in
    {
      inherit
        name
        ext
        what
        elf
        ;
      pack = pkgs.lib.getExe pack;
      drv = pkgs.runCommand "${name}-${ext}" { } (
        ''
          mkdir -p "$out"
          ${pkgs.lib.getExe pack} ${elf} ${file}
        ''
        + guard file
      );
    };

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
