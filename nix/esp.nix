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

# ESP32-S3 build universe: the pinned esp-rs Xtensa rust toolchain,
# the crosstool-NG xtensa GCC for C deps, the crane instance and
# vendored dependency set built on them, and the rollback-enabled
# ESP-IDF second-stage bootloader. The esp devshell builds with the
# same toolchain.
{
  pkgs,
  crane,
  system,
  nixpkgs-esp-dev,
  # The one rust version nix/toolchains.nix pins. The esp-rs release
  # below is a build of it.
  rustVersion,
}:
rec {
  # Xtensa-LX7 Rust toolchain for the ESP32-S3. Upstream rustc does
  # not ship xtensa-esp32s3-none-elf; esp-rs publishes pre-built
  # artifacts at github.com/esp-rs/rust-build. Running espup inside
  # a Nix build is non-deterministic, so flake checks fetch the
  # release tarballs directly with pinned hashes.
  #
  # esp-rs names a release after the rust version it builds, with a
  # build counter appended, so the version here is the pinned one plus
  # that counter and not a second copy of it. A rust bump in
  # nix/toolchains.nix moves this toolchain with it, and needs the
  # counter of the matching esp-rs release and fresh hashes:
  #   nix-prefetch-url <rust tarball url>
  #   nix-prefetch-url <rust-src tarball url>
  #   nix hash convert --to sri --hash-algo sha256 <each base32>
  # The --unpack flag is intentionally omitted; fetchurl verifies
  # the compressed tarball directly.
  # Update the hashes below and retest both flake checks and the
  # esp devshell in the same commit.
  espBuild = "0";
  espToolchainVersion = "${rustVersion}.${espBuild}";

  espToolchain = pkgs.stdenv.mkDerivation {
    pname = "esp-rust-xtensa";
    version = espToolchainVersion;

    srcs = [
      (pkgs.fetchurl {
        url = "https://github.com/esp-rs/rust-build/releases/download/v${espToolchainVersion}/rust-${espToolchainVersion}-x86_64-unknown-linux-gnu.tar.xz";
        hash = "sha256-Wp+tPi+ELdcnGeR+ONWNdt+44mB0xkEIPgLX9mo0Cgw=";
      })
      (pkgs.fetchurl {
        url = "https://github.com/esp-rs/rust-build/releases/download/v${espToolchainVersion}/rust-src-${espToolchainVersion}.tar.xz";
        hash = "sha256-vsSi59kUwjc5H53aH1MJddkv2m+xWzx8zDBTyxFvnU4=";
      })
    ];

    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [
      pkgs.stdenv.cc.cc
      pkgs.zlib
    ];

    sourceRoot = ".";
    dontStrip = true;

    # Both tarballs unpack to directories named rust-nightly-*
    # regardless of the release version, because esp-rs builds
    # from the upstream rust master branch.
    installPhase = ''
      runHook preInstall
      for dir in rust-nightly-x86_64-unknown-linux-gnu rust-src-nightly; do
        patchShebangs "$dir/install.sh"
        "$dir/install.sh" \
          --destdir=$out --prefix="" --disable-ldconfig \
          --without=rust-docs-json-preview,rust-docs
      done
      runHook postInstall
    '';
  };

  espCraneLib = (crane.mkLib pkgs).overrideToolchain espToolchain;

  espTarget = "xtensa-esp32s3-none-elf";

  # `core` and `compiler_builtins` for the Xtensa target, which no
  # release of the toolchain ships, built once so nix/units.nix plans
  # the target as it plans one that has them. The release profile of
  # the workspace links with fat LTO, so the libraries hold bitcode,
  # and they take the optimisation level, the codegen units and the
  # debug level of that profile, read from the manifest so those three
  # cannot drift from it.
  workspaceRelease = (pkgs.lib.importTOML ../Cargo.toml).profile.release;
  espCore = pkgs.stdenv.mkDerivation {
    name = "esp-rust-core-${espToolchainVersion}";
    dontUnpack = true;
    # The strip of this machine does not read an Xtensa library.
    dontFixup = true;
    nativeBuildInputs = [ espToolchain ];
    # The toolchain takes `-Z` flags only as a nightly.
    RUSTC_BOOTSTRAP = "1";
    RUSTFLAGS = "-Cembed-bitcode=yes";
    CARGO_PROFILE_RELEASE_OPT_LEVEL = toString workspaceRelease.opt-level;
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = toString workspaceRelease.codegen-units;
    CARGO_PROFILE_RELEASE_DEBUG = toString workspaceRelease.debug;
    buildPhase = ''
      # Cargo resolves the lock file of the whole standard library.
      export CARGO_HOME="$TMPDIR/cargo-home"
      mkdir -p "$CARGO_HOME"
      cp ${
        espCraneLib.vendorMultipleCargoDeps {
          cargoLockList = [ "${espToolchain}/lib/rustlib/src/rust/library/Cargo.lock" ];
        }
      }/config.toml "$CARGO_HOME/config.toml"
      mkdir -p empty/src
      printf '[package]\nname = "empty"\nversion = "0.0.0"\nedition = "2021"\n' > empty/Cargo.toml
      printf '#![no_std]\n' > empty/src/lib.rs
      cargo build --manifest-path empty/Cargo.toml --release --offline \
        -Z build-std=core --target ${espTarget}
    '';
    # This cargo keeps the metadata of a library in a file beside it.
    installPhase = ''
      lib="$out/lib/rustlib/${espTarget}/lib"
      mkdir -p "$lib"
      find empty/target/${espTarget}/release \
        \( -name 'libcore-*.rlib' -o -name 'libcore-*.rmeta' \
        -o -name 'libcompiler_builtins-*.rlib' -o -name 'libcompiler_builtins-*.rmeta' \) \
        -exec cp {} "$lib/" \;
      test -n "$(find "$lib" -name 'libcore-*.rlib')"
    '';
  };

  # The toolchain with `espCore` in its sysroot, for nix/units.nix. A
  # compiler finds its sysroot beside the library that it loads, which
  # a link does not move, so each compiler is told this one.
  espUnitToolchain = pkgs.runCommand "esp-rust-xtensa-units-${espToolchainVersion}" { } ''
    mkdir -p "$out/bin" "$out/lib/rustlib"
    for entry in ${espToolchain}/lib/*; do
      [ "$entry" = ${espToolchain}/lib/rustlib ] || ln -s "$entry" "$out/lib/"
    done
    ln -s ${espToolchain}/lib/rustlib/* "$out/lib/rustlib/"
    ln -s ${espCore}/lib/rustlib/${espTarget} "$out/lib/rustlib/"
    for tool in ${espToolchain}/bin/*; do
      name=''${tool##*/}
      case $name in
        rustc | rustdoc | clippy-driver)
          printf '#!${pkgs.runtimeShell}\nexec %s "$@" --sysroot %s\n' "$tool" "$out" > "$out/bin/$name"
          chmod +x "$out/bin/$name"
          ;;
        *) ln -s "$tool" "$out/bin/" ;;
      esac
    done
  '';

  # The Xtensa board target of nix/units.nix, from `espCrossEnv` and
  # `espRustflags` of nix/lib.nix. nixpkgs has no Xtensa platform, and a
  # plan takes no C compiler from its package set, so the bare-metal
  # platform of another architecture stands in for the set.
  espUnitTarget =
    { espCrossEnv, espRustflags }:
    {
      base = pkgs.lib.systems.examples.riscv32-embedded;
      stdenv = cross: cross.stdenvNoCC;
      toolchain = espUnitToolchain;
      linker = espCrossEnv.CC_xtensa_esp32s3_none_elf;
      rustflags = pkgs.lib.splitString " " espRustflags.CARGO_TARGET_XTENSA_ESP32S3_NONE_ELF_RUSTFLAGS;
      # The firmware crate has the name of the PAC crate of its chip.
      packages.esp32s3 = "esp32s3@0.1.0";
      crateOverrides = {
        secp256k1-sys = {
          env = {
            inherit (espCrossEnv) CC_xtensa_esp32s3_none_elf CFLAGS_xtensa_esp32s3_none_elf;
          };
          optional = true;
        };
        esp-hal = {
          env = {
            inherit (espCrossEnv) ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM;
          };
          optional = true;
        };
      };
    };

  # Xtensa GCC toolchain for `secp256k1-sys` and any other C
  # dependency in the esp32s3 build. `secp256k1-sys` arrives via
  # the unconditional `ii-sv2` dep. Nixpkgs doesn't ship
  # `xtensa-esp-elf-gcc`, so it is fetched as a release tarball.
  # Hashes paired with the URL; bump both when upgrading to a newer
  # espressif/crosstool-NG release.
  xtensaEspToolchain = pkgs.stdenv.mkDerivation {
    pname = "xtensa-esp-elf";
    version = "16.2.0_20261109";

    src = pkgs.fetchurl {
      url = "https://github.com/espressif/crosstool-NG/releases/download/esp-16.2.0_20261109/xtensa-esp-elf-16.2.0_20261109-x86_64-linux-gnu.tar.xz";
      hash = "sha256-CFCY0C1Wx7LIlCzLPJNLYQrbV6pbaH4/wfxOJrjy/kA=";
    };

    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [
      pkgs.stdenv.cc.cc
      pkgs.zlib
    ];

    sourceRoot = "xtensa-esp-elf";
    dontStrip = true;

    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -r . "$out"
      runHook postInstall
    '';
  };

  # build-std=core pulls sysroot crates like proc_macro and std
  # that have their own Cargo.lock outside our tree. Vendor both
  # so the Xtensa clippy checks resolve without network access.
  espCargoVendorDir = espCraneLib.vendorMultipleCargoDeps {
    cargoLockList = [
      ../Cargo.lock
      "${espToolchain}/lib/rustlib/src/rust/library/Cargo.lock"
    ];
  };

  # Second-stage bootloader for the esp32s3 board, compiled from the
  # minimal ESP-IDF stub in firmware/esp32s3-bootloader. ESP-IDF ships
  # no Rust bootloader for Xtensa, and the bootloader bundled by
  # espflash/probe-rs has CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE off, so
  # the OTA PendingVerify auto-revert never fires. We build our own with
  # rollback on and flash it via `probe-rs run --idf-bootloader`.
  esp32s3Bootloader = pkgs.stdenv.mkDerivation {
    pname = "esp32s3-bootloader";
    version = "5.5.2";
    src = ../firmware/esp32s3-bootloader;
    # esp-idf-xtensa carries a setup-hook that exports IDF_PATH and
    # puts idf.py plus the xtensa toolchain on PATH. It covers the whole
    # Xtensa family: esp32/s2/s3; the per-chip esp-idf-esp32s3 it
    # replaces is deprecated as of ESP-IDF 6.0.
    nativeBuildInputs = [ nixpkgs-esp-dev.packages.${system}.esp-idf-xtensa ];
    dontConfigure = true;
    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR"
      cp -r "$src" project
      chmod -R u+w project
      cd project
      idf.py set-target esp32s3
      idf.py bootloader
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp build/bootloader/bootloader.bin "$out/"
      runHook postInstall
    '';
  };
}
