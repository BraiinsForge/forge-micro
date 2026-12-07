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

# The production images of the RP boards with their ELFs, bootloader
# ELFs and combined BOOTSEL UF2 images, as the output rows nix/images.nix
# takes.
{
  pkgs,
  units,
  guards,
  helpers,
  # Workspace package names present in the tree; see nix/checks.nix.
  # `armOutputs` gates the outputs of a board on them.
  members,
  # The directory that holds the crate of each board. A flake outside
  # this tree names its own, with its own `armBoards`.
  firmwareDir ? ../firmware,
  # The units and the members of the workspace that holds the bootloader
  # crates. A flake outside this tree has its boards in another
  # workspace than the bootloaders it reuses.
  bootloaders ? {
    inherit units members;
  },
  # The RP boards, each with the crate of its bootloader and the UF2
  # family of its chip. The rp2350-bootloader is built with the rp235xa
  # feature but touches no GPIO, so the binary also runs on the RP2350B
  # of the hashnode and the forge-axe.
  armBoards ? [
    {
      name = "rp2350";
      target = "thumbv8m.main-none-eabihf";
      bootloader = "rp2350-bootloader";
      family = "rp2350-arm-s";
    }
    {
      name = "bmm-pico";
      target = "thumbv8m.main-none-eabihf";
      bootloader = "rp2350-bootloader";
      family = "rp2350-arm-s";
    }
    {
      name = "rp2040";
      target = "thumbv6m-none-eabi";
      bootloader = "rp2040-bootloader";
      family = "rp2040";
    }
    {
      name = "hashnode";
      target = "thumbv8m.main-none-eabihf";
      bootloader = "rp2350-bootloader";
      family = "rp2350-arm-s";
    }
    {
      name = "forge-axe";
      target = "thumbv8m.main-none-eabihf";
      bootloader = "rp2350-bootloader";
      family = "rp2350-arm-s";
    }
  ],
}:
let
  inherit (pkgs) lib;
  hasCrate = name: builtins.elem name members;

  # The fee state each image ships, read from the board's own cargo
  # config; see nix/fee.nix.
  fee = import ./fee.nix;
  feeEnv = name: fee.envFor (firmwareDir + "/${name}");
  inherit (helpers) buildIdEnv fwVersion stem;

  # The release build of one board, with the ELF at `bin/<name>`.
  # Cargo plans from the flake root, so the per-crate .cargo/config.toml
  # and the test POOL_USER it bakes on some boards are not read.
  #
  # That same fact is why the brand arrives in the environment. A board
  # declares its brand in the file this build does not read, so nothing
  # but `brands.envFor` puts it here, and `brand-declaration` in
  # nix/checks.nix gates the two against each other.
  mkPlan =
    {
      name,
      target,
      # The `[env]` lines of the board's own cargo config that its image
      # keeps; see `boardPlan` in nix/units.nix.
      workspaceEnv ? { },
    }:
    units.boardPlan {
      inherit name target workspaceEnv;
      fee = feeEnv name;
      env = buildIdEnv // {
        UBOS_FW_VERSION = fwVersion;
      };
    };

  # Production ARM firmware image: the board's release ELF objcopied into
  # $out, with the build-<name> guards run on the artifact that ships.
  # The guard proves the worker stayed out.
  mkArmImage =
    {
      name,
      plan,
    }:
    pkgs.runCommand "${name}-image" { nativeBuildInputs = [ pkgs.gcc-arm-embedded ]; } (
      ''
        mkdir -p "$out"
        arm-none-eabi-objcopy -O binary ${plan}/bin/${name} "$out/${stem name}.bin"
      ''
      + guards.imageGuard {
        inherit name;
        bin = ''"$out/${stem name}.bin"'';
        maxBytes = guards.slotMaxBytes;
      }
    );

  # The ELF the image is cut from, under the stem of the image. The
  # `defmt` log of a board decodes only against the ELF of its own build.
  mkElf =
    {
      name,
      plan,
    }:
    pkgs.runCommand "${name}-elf" { } (
      ''
        mkdir -p "$out"
        cp ${plan}/bin/${name} "$out/${stem name}.elf"
      ''
      + guards.imageGuard {
        inherit name;
        bin = ''"$out/${stem name}.elf"'';
      }
    );

  # Bootloader ELF builder. The bootloader occupies flash offset
  # 0x10000000 and carries the image-def the bootrom validates. The
  # combined UF2 derivations bundle this ELF with the app binary so
  # the image is drag-droppable via the BOOTSEL mass-storage
  # interface.
  mkBootloaderElf =
    {
      name,
      target,
    }:
    pkgs.runCommand "${name}-elf" { } ''
      mkdir -p "$out"
      cp ${bootloaders.units.boardPlan { inherit name target; }}/bin/${name} "$out/boot.elf"
    '';

  # Build a combined BOOTSEL UF2 image from a raw app binary and a
  # bootloader ELF. The bootloader covers offset 0x10000000, the
  # offset-0 region the bootrom validates; the app binary is placed at
  # 0x10021000, the ACTIVE partition. picotool combines the two
  # single-region UF2 files into one transfer that spans both flash
  # regions, because the bootrom reboots once a transfer is complete
  # and would never write a second one.
  mkCombinedUf2 =
    {
      name,
      appBin,
      bootElf,
      family,
    }:
    pkgs.runCommand "${name}-uf2" { nativeBuildInputs = [ pkgs.picotool ]; } ''
      mkdir -p "$out"
      out_uf2="$out/${stem name}.uf2"
      picotool uf2 convert ${bootElf}/boot.elf boot.uf2
      picotool uf2 convert ${appBin} -t bin app.uf2 -o 0x10021000 --family ${family}
      picotool uf2 combine boot.uf2 app.uf2 "$out_uf2"
      echo "${name} combined UF2 (bootloader + app v${fwVersion}):"
      picotool info "$out_uf2" || true
    '';

  # The output rows of one RP board; see `outputs` in nix/images.nix. The
  # image and the ELF need the board to be a member, and the UF2 needs its
  # bootloader crate too.
  armOutputs =
    {
      name,
      target,
      bootloader,
      family,
      workspaceEnv ? { },
    }:
    let
      plan = mkPlan { inherit name target workspaceEnv; };
      image = mkArmImage { inherit name plan; };
      uf2 = mkCombinedUf2 {
        inherit name family;
        appBin = "${image}/${stem name}.bin";
        bootElf = mkBootloaderElf {
          name = bootloader;
          inherit target;
        };
      };
    in
    lib.optionalAttrs (hasCrate name) (
      {
        "${name}-image" = {
          drv = image;
          inherit name;
          ext = "bin";
          what = "image";
        };
        "${name}-elf" = {
          drv = mkElf { inherit name plan; };
          inherit name;
          ext = "elf";
          what = "ELF";
        };
      }
      // lib.optionalAttrs (builtins.elem bootloader bootloaders.members) {
        "${name}-uf2" = {
          drv = uf2;
          inherit name;
          ext = "uf2";
          what = "UF2";
        };
      }
    );
in
{
  # For the rows of a board that takes the plan and the ELF of an RP
  # board and cuts its other files itself.
  inherit mkPlan mkElf;

  outputs = lib.mergeAttrsList (map armOutputs armBoards);
}
