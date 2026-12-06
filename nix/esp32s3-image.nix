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

# The production image and the ELF of the esp32s3, as the output rows
# `bundle` in nix/images.nix takes. The Xtensa build goes through crane
# and its own toolchain, so it shares no builder with the RP boards.
{
  pkgs,
  srcFor,
  espCraneLib,
  espCargoVendorDir,
  xtensaEspToolchain,
  guards,
  helpers,
  # Which brand each board ships, from nix/brands.nix. A shipped image
  # is the artifact that carries the brand to an operator, so it takes
  # UBOS_BRAND from the same table the checks read.
  brands,
  # Workspace package names present in the tree; see nix/checks.nix. A
  # tree without the crate has no rows.
  members,
}:
let
  inherit (pkgs) lib;
  inherit (helpers)
    buildIdEnv
    webuiDistEnv
    espCrossEnv
    espRustflags
    fwVersion
    stem
    ;

  name = "esp32s3";
  target = "xtensa-esp32s3-none-elf";
  # Where cargo leaves the linked ELF.
  elf = "target/${target}/release/${name}";
  fee = import ./fee.nix;

  # espflash converts the linked ELF into the esp-idf app-image format
  # the OTA endpoint writes into an ota_N slot. The size guard uses the
  # app-slot budget, which is what the REST handler enforces on the
  # upload for this board.
  image = espCraneLib.cargoBuild (
    espCrossEnv
    // espRustflags
    // {
      src = srcFor [ name ];
      cargoArtifacts = null;
      cargoVendorDir = espCargoVendorDir;
      cargoBuildCommand = "cargo build --release";
      cargoExtraArgs = "-p ${name}@0.1.0 --target ${target} -Z build-std=core";
      nativeBuildInputs = [
        xtensaEspToolchain
        pkgs.espflash
      ];
      UBOS_FW_VERSION = fwVersion;
      # The ELF goes to an output of its own, as `mkElf` in
      # nix/images.nix gives an RP board, so the image output holds the
      # one file its copy app reads.
      outputs = [
        "out"
        "elf"
      ];
      doInstallCargoArtifacts = false;
      installPhaseCommand = ''
        mkdir -p "$out"
        # espflash reads/writes a user cache dir; keep it in the sandbox.
        export HOME="$TMPDIR"
        espflash save-image --chip esp32s3 --flash-size 8mb \
          ${elf} \
          "$out/${stem name}.bin"
        mkdir -p "$elf"
        cp ${elf} "$elf/${stem name}.elf"
      ''
      + guards.imageGuard {
        inherit name;
        bin = ''"$out/${stem name}.bin"'';
        maxBytes = guards.esp32s3SlotBytes;
        budgetLabel = "OTA app slot";
      };
    }
    // buildIdEnv
    // brands.envFor name
    // fee.envFor (../firmware + "/${name}")
    // webuiDistEnv
  );
in
lib.optionalAttrs (builtins.elem name members) {
  "${name}-image" = {
    drv = image;
    inherit name;
    ext = "bin";
    what = "image";
  };
  "${name}-elf" = {
    drv = image.elf;
    inherit name;
    ext = "elf";
    what = "ELF";
  };
}
