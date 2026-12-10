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
# nix/units.nix, so the image is cut from the ELF that the checks build.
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
  inherit (helpers) mkRow;

  name = "esp32s3";
  fee = import ./fee.nix;

  # The brand reaches ubos-webui through the plan, as it does for the
  # checks.
  plan = units.boardPlan {
    inherit name;
    target = espTarget;
    fee = fee.envFor (../firmware + "/${name}");
  };
  elf = "${plan}/bin/${name}";
in
lib.optionalAttrs (builtins.elem name members) {
  # espflash converts the ELF into the esp-idf app-image format the OTA
  # endpoint writes into an ota_N slot, and its checksum covers the
  # stamped bytes. The size guard uses the app-slot budget, which is
  # what the REST handler enforces on the upload for this board.
  "${name}-image" = mkRow {
    inherit name elf;
    ext = "bin";
    what = "image";
    runtimeInputs = [ pkgs.espflash ];
    # espflash writes a user cache directory, and neither the sandbox
    # nor a stamp may write in the home of the user.
    cut = ''
      HOME="$(mktemp -d)" espflash save-image --chip esp32s3 \
        --flash-size 8mb "$elf" "$file"
    '';
    guard =
      file:
      guards.imageGuard {
        inherit name;
        bin = file;
        maxBytes = guards.esp32s3SlotBytes;
        budgetLabel = "OTA app slot";
      };
  };
  "${name}-elf" = mkRow {
    inherit name elf;
    ext = "elf";
    what = "ELF";
    cut = ''
      install -m644 "$elf" "$file"
    '';
  };
}
