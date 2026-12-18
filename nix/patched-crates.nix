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

# Upstream crates consumed through the workspace `[patch]` table as
# pinned pristine sources with local patch files applied, instead of
# vendored trees. The repo carries only the pin and the patches; nix
# materializes the patched tree at `patches/<crate>` for cargo — the
# dev shells symlink it into the working tree and nix/source.nix
# copies it into the cleaned check sources. The patch files live in
# `patches/` and keep the upstream license of the crate they patch.
{ pkgs }:
{
  # embassy-net-wiznet 0.3.0 with the read_frame hardening and the
  # RECV-interrupt drain rework applied in order; see the patch
  # preambles and the `[patch.crates-io]` comment in Cargo.toml for
  # why the base stays the crates.io release rather than a git rev of
  # the embassy workspace.
  embassy-net-wiznet = pkgs.applyPatches {
    name = "embassy-net-wiznet-0.3.0-patched";
    src = pkgs.fetchzip {
      name = "embassy-net-wiznet-0.3.0";
      url = "https://static.crates.io/crates/embassy-net-wiznet/embassy-net-wiznet-0.3.0.crate";
      extension = "tar.gz";
      hash = "sha256-EinaCoxc1IIotH9RHj9iBzpY0VDs/zm+C+nqHNp94E8=";
    };
    patches = [
      ../patches/embassy-net-wiznet-rx-frame-underflow.patch
      ../patches/embassy-net-wiznet-drain-rx-frames.patch
    ];
  };

  # smoltcp 0.13.1 with its generated configuration written in a fixed
  # order, so that two builds of it are the same crate, and with the
  # lints its feature set trips allowed; see the patch preambles.
  smoltcp = pkgs.applyPatches {
    name = "smoltcp-0.13.1-patched";
    src = pkgs.fetchzip {
      name = "smoltcp-0.13.1";
      url = "https://static.crates.io/crates/smoltcp/smoltcp-0.13.1.crate";
      extension = "tar.gz";
      hash = "sha256-WJ1jKfaxikG7LqWqfOrCvrd+Fwiv7Tk6HubUXCnDAmo=";
    };
    patches = [
      ../patches/smoltcp-sorted-config.patch
      ../patches/smoltcp-allow-feature-lints.patch
    ];
  };

  # riscv-macros 0.3.0 with its interrupt code generated in a fixed
  # order, so that two builds of a crate using it are the same crate;
  # see the patch preamble.
  riscv-macros = pkgs.applyPatches {
    name = "riscv-macros-0.3.0-patched";
    src = pkgs.fetchzip {
      name = "riscv-macros-0.3.0";
      url = "https://static.crates.io/crates/riscv-macros/riscv-macros-0.3.0.crate";
      extension = "tar.gz";
      hash = "sha256-xnv7ptM3qxKQuFblommnT98SmmVMXJ9wGap5JOTEHeQ=";
    };
    patches = [
      ../patches/riscv-macros-sorted-interrupts.patch
    ];
  };

  # edge-nal-embassy 0.9.1 with the idle timeout of a socket exposed,
  # which the HTTP server sets on each connection; see the patch
  # preamble.
  edge-nal-embassy = pkgs.applyPatches {
    name = "edge-nal-embassy-0.9.1-patched";
    src = pkgs.fetchzip {
      name = "edge-nal-embassy-0.9.1";
      url = "https://static.crates.io/crates/edge-nal-embassy/edge-nal-embassy-0.9.1.crate";
      extension = "tar.gz";
      hash = "sha256-f3kOyS25cbU06CIKuEFn31Pjja6UY6g62RwEAB+2c9I=";
    };
    patches = [
      ../patches/edge-nal-embassy-idle-timeout.patch
    ];
  };
}
