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
# nix/images.nix takes. The board is planned as its checks plan it, in
# nix/units.nix, with what an image alone carries: the build id and
# the firmware version.
{
  pkgs,
  units,
  # The Xtensa target of nix/esp.nix.
  espTarget,
  guards,
  helpers,
  # Workspace package names present in the tree; see nix/checks.nix. A
  # tree without the crate has no rows.
  members,
}:
let
  inherit (pkgs) lib;
  inherit (helpers) buildIdEnv fwVersion stem;

  name = "esp32s3";
  fee = import ./fee.nix;

  # The brand reaches ubos-webui through the plan, as it does for the
  # checks.
  plan = units.boardPlan {
    inherit name;
    target = espTarget;
    fee = fee.envFor (../firmware + "/${name}");
    env = buildIdEnv // {
      UBOS_FW_VERSION = fwVersion;
    };
  };

  # espflash converts the linked ELF into the esp-idf app-image format
  # the OTA endpoint writes into an ota_N slot. The size guard uses the
  # app-slot budget, which is what the REST handler enforces on the
  # upload for this board.
  image = pkgs.runCommand "${name}-image" { nativeBuildInputs = [ pkgs.espflash ]; } (
    ''
      mkdir -p "$out"
      # espflash reads/writes a user cache dir; keep it in the sandbox.
      export HOME="$TMPDIR"
      espflash save-image --chip esp32s3 --flash-size 8mb \
        ${plan}/bin/${name} \
        "$out/${stem name}.bin"
    ''
    + guards.imageGuard {
      inherit name;
      bin = ''"$out/${stem name}.bin"'';
      maxBytes = guards.esp32s3SlotBytes;
      budgetLabel = "OTA app slot";
    }
  );

  # The ELF the image is made from, under the stem of the image; see
  # `mkElf` in nix/rp-image.nix.
  elf = pkgs.runCommand "${name}-elf" { } ''
    mkdir -p "$out"
    cp ${plan}/bin/${name} "$out/${stem name}.elf"
  '';
in
lib.optionalAttrs (builtins.elem name members) {
  "${name}-image" = {
    drv = image;
    inherit name;
    ext = "bin";
    what = "image";
  };
  "${name}-elf" = {
    drv = elf;
    inherit name;
    ext = "elf";
    what = "ELF";
  };
}
