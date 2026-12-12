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

# The bare-metal Rust miner firmware workspace flake.
#
# Why: each board needs a specific Rust target and, for the ESP32-S3,
# an Xtensa toolchain that is not in nixpkgs. This flake pins both so
# a clean checkout compiles without manual rustup or espup setup.
#
# What: the outputs below wire per-board toolchains, cleaned sources,
# the per-crate checks, firmware images, and the interactive dev
# shells together. Each block is a thin import of a nix/ module and
# names the module it comes from; see nix/shells.nix for the dev
# shells and the `nix develop .#arm` entry point. The `lib.modules`
# output at the bottom re-exports those modules for a downstream repo
# that builds its own workspace against these crates.
{
  description = "Bare-metal Rust miner firmware workspace";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
    rostnix = {
      url = "github:draganm/rostnix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # ESP-IDF packaged for Nix; used only to build the esp32s3 second-stage
    # bootloader with rollback enabled. No esp-rs prebuilt rollback bootloader
    # exists, so we compile our own. It intentionally does NOT follow our
    # nixpkgs: its esp-idf derivation pins python310, which nixos-unstable has
    # dropped, so it must keep its own locked nixpkgs.
    nixpkgs-esp-dev.url = "github:mirrexagon/nixpkgs-esp-dev";
    # Vendored SV2 library workspace (micro-sv2/). It is its own flake with
    # its own locked inputs, kept independent so it still builds standalone
    # and stays borrowable; ubos gates it by composing its checks below
    # rather than re-deriving crane builds. Deliberately not `follows`ed onto
    # our nixpkgs: it pins its own release branch and builds as upstream tested.
    micro-sv2.url = "path:./micro-sv2";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      rust-overlay,
      crane,
      nixpkgs-esp-dev,
      micro-sv2,
      rostnix,
    }@inputs:
    let
      # The parts of the build id an image carries, handed to ubos-build's
      # build script through UBOS_BUILD_COMMIT, UBOS_BUILD_DIRTY and
      # UBOS_BUILD_STAMP, because the sandbox has no .git to read. They
      # are 12 characters of the revision, a marker that is set for a
      # dirty tree, and the last-modified time in UTC. The id they make
      # is the form a dev build stamps.
      buildIdEnv =
        let
          rev = self.rev or self.dirtyRev or null;
        in
        {
          UBOS_BUILD_COMMIT = if rev == null then "nogit" else builtins.substring 0 12 rev;
          UBOS_BUILD_DIRTY = if self ? dirtyRev then "1" else "";
          UBOS_BUILD_STAMP = builtins.substring 2 12 self.lastModifiedDate;
        };

      # probe-rs tooling: the patched build and the overlay exposing
      # it plus the probe-rs-runner wrapper. A downstream repo
      # carrying its own silicon-support series re-imports this
      # module with `extraPatches`; see the `lib.modules` output
      # below.
      probeRs = import ./nix/probe-rs.nix { };
      probeRsOverlay = probeRs.overlay;

      perSystem =
        system:
        let
          overlays = [
            (import rust-overlay)
            probeRsOverlay
          ];
          pkgs = import nixpkgs {
            inherit system overlays;
          };

          # Rust toolchains and the crane instances built on them; see
          # nix/toolchains.nix for the per-universe rationale.
          toolchains = import ./nix/toolchains.nix {
            inherit
              pkgs
              nixpkgs
              system
              crane
              ;
          };
          inherit (toolchains)
            bmmCc
            rustVersion
            craneLib
            bmmCraneLib
            ;

          # ESP32-S3 build universe for the esp32s3 board: the Xtensa
          # toolchain, its crane instance, and the second-stage
          # bootloader. See nix/esp.nix.
          esp = import ./nix/esp.nix {
            inherit pkgs system rustVersion;
            inherit (inputs) crane nixpkgs-esp-dev;
          };
          inherit (esp)
            espToolchain
            espCraneLib
            espCargoVendorDir
            xtensaEspToolchain
            esp32s3Bootloader
            ;

          # Pinned upstream crates with local patch files applied; the
          # workspace `[patch]` table resolves them at patches/<crate>.
          # See nix/patched-crates.nix.
          patchedCrates = import ./nix/patched-crates.nix { inherit pkgs; };

          # Cleaned source trees for the crane builds. See nix/source.nix.
          sources = import ./nix/source.nix {
            inherit pkgs craneLib patchedCrates;
          };
          inherit (sources) src srcFor crateGraph;

          # Workspace package names present in this tree, from crate-graph.
          # The checks and images modules gate every firmware crate on its
          # membership, so a tree carrying a subset of the boards evaluates
          # with those gates absent instead of dangling on missing sources.
          members = sources.crateGraph.members;

          # Slot-size and pool-worker guard text, rendered from one
          # function so the per-board copies cannot drift apart, and the
          # slot budgets the guards hold an image to. See nix/guards.nix.
          guards = import ./nix/guards.nix { };

          # Which brand each board ships; see nix/brands.nix. Both trees
          # of the pair read this table, and the internal repository
          # passes the submodule prefix so no brand directory is
          # duplicated.
          brands = import ./nix/brands.nix {
            inherit (pkgs) lib;
            root = ./.;
          };

          # The gate that holds a board's cargo brand declaration and the
          # table above together. Shared with the internal repository, the
          # same way board-parity is. See nix/brand-gates.nix.
          brandGates = import ./nix/brand-gates.nix {
            inherit (pkgs) lib;
            inherit pkgs brands;
            root = ./.;
          };

          # The board-skeleton parity gate, emitted per tree. Both repos of
          # the pair import this module, so the shared task names have one
          # copy. See nix/board-parity.nix.
          boardParity = import ./nix/board-parity.nix { inherit pkgs; };

          # Hermetic Preact/Rsbuild dashboard build for ubos-webui,
          # threaded through nix/lib.nix into the checks as
          # UBOS_WEBUI_DIST. See nix/webui.nix.
          webuiDist = pkgs.callPackage ./nix/webui.nix { };

          # Cross-CC and webui build-env helpers shared by the checks,
          # images, and shells modules. See nix/lib.nix.
          helpers = import ./nix/lib.nix {
            inherit
              pkgs
              buildIdEnv
              webuiDist
              espToolchain
              xtensaEspToolchain
              patchedCrates
              ;
          };

          # The build-script environment of ubos-webui: the hermetic dist
          # and the brand, the one a board ships or the default for a host
          # build. Every site that compiles ubos-webui goes through one of
          # these, so a new site cannot forget the brand.
          webuiEnv = name: helpers.webuiDistEnv // brands.envFor name;
          webuiHostEnv = helpers.webuiDistEnv // brands.defaultEnv;

          units = import ./nix/units.nix {
            inherit (toolchains) hostRustToolchain rustToolchain;
            inherit
              pkgs
              nixpkgs
              rostnix
              src
              webuiEnv
              webuiHostEnv
              ;
            extraTargets.${esp.espTarget} = esp.espUnitTarget {
              inherit (helpers) espCrossEnv espRustflags;
            };
          };

          deps = import ./nix/deps.nix {
            inherit (sources) patchedCratesOverlay;
            inherit
              src
              helpers
              bmmCraneLib
              espCraneLib
              espCargoVendorDir
              xtensaEspToolchain
              bmmCc
              ;
          };

          inherit (guards) slotMaxKiB slotMaxBytes esp32s3SlotBytes;

          # The doc table and the site built from it; see nix/docs.nix.
          docs = import ./nix/docs.nix { inherit pkgs; };
          openDocs = docs.openSite {
            root = ./.;
            inherit
              srcFor
              units
              craneLib
              espCraneLib
              espCargoVendorDir
              xtensaEspToolchain
              helpers
              webuiEnv
              webuiHostEnv
              ;
          };

          # The output rows of the RP boards; see nix/rp-image.nix.
          rpImage = import ./nix/rp-image.nix {
            inherit
              pkgs
              units
              guards
              helpers
              members
              ;
          };

          # The output rows of the esp32s3; see nix/esp32s3-image.nix.
          esp32s3Image = import ./nix/esp32s3-image.nix {
            inherit
              pkgs
              srcFor
              espCraneLib
              espCargoVendorDir
              xtensaEspToolchain
              guards
              helpers
              brands
              members
              ;
          };

          # The packages and the `nix run` copy apps of every board; see
          # nix/images.nix for the UBOS_FW_VERSION usage.
          images = import ./nix/images.nix {
            inherit pkgs helpers;
            outputs = rpImage.outputs // esp32s3Image;
          };

        in
        {
          # Per-crate gates and static guards; see nix/checks.nix for the
          # tables and generators. Each firmware crate is checked under
          # its default feature set only.
          checks =
            import ./nix/checks.nix {
              inherit (sources) patchedCratesOverlay;
              inherit
                units
                webuiEnv
                webuiHostEnv
                pkgs
                src
                srcFor
                deps
                craneLib
                bmmCraneLib
                espCraneLib
                bmmCc
                espToolchain
                xtensaEspToolchain
                espCargoVendorDir
                esp32s3Bootloader
                guards
                boardParity
                helpers
                rustVersion
                slotMaxKiB
                slotMaxBytes
                brandGates
                brands
                esp32s3SlotBytes
                members
                crateGraph
                ;
            }
            # Vendored micro-sv2 is its own workspace the root crane build does
            # not cover, so gate it by re-exporting its flake's checks. The
            # clippy- prefix routes to ci-clippy; micro-sv2-formatting is named
            # in nix/ci.nix's ci-format set; the rest fall into ci-check.
            // {
              "clippy-micro-sv2" = micro-sv2.checks.${system}.clippy;
              "micro-sv2-test" = micro-sv2.checks.${system}.test;
              "micro-sv2-formatting" = micro-sv2.checks.${system}.formatting;
            }
            # The doc checks; see `checks` in nix/docs.nix.
            // docs.checks {
              root = ./.;
              inherit members;
              inherit (openDocs) rows site;
              exclude = [ "micro-sv2" ];
            }
            # The CI jobs against the output rows; see nix/images.nix.
            // {
              firmware-jobs = images.jobsCheck ./.gitlab/ci/firmware.yml;
            };

          # Interactive development shells; see nix/shells.nix.
          devShells = import ./nix/shells.nix {
            inherit
              pkgs
              toolchains
              helpers
              esp
              ;
          };

          # Production firmware images and combined BOOTSEL UF2 images;
          # see nix/images.nix for the UBOS_FW_VERSION build instructions.
          packages =
            images.packages
            // {
              # GC-root anchor for the armv5tel-musl gcc for the BMM
              # miniminer, which cache.nixos.org does not carry.
              # `nix build .#cross-toolchains` pins the whole closure so
              # nix-collect-garbage keeps it. The Xtensa pair is anchored
              # with it: both are release tarballs no binary cache carries.
              # The rust toolchains substitute from the rust-overlay cache
              # and need no anchor.
              cross-toolchains = pkgs.linkFarm "ubos-cross-toolchains" {
                bmm-cc = bmmCc;
                esp-rust = espToolchain;
                esp-cc = xtensaEspToolchain;
              };

              # The esp32s3 second-stage bootloader; see nix/esp.nix.
              esp32s3-bootloader = esp32s3Bootloader;

              docs = openDocs.site;
            }
            # The CI stage groups partitioning `checks`; see nix/ci.nix.
            // import ./nix/ci.nix {
              inherit pkgs;
              checks = self.checks.${system};
            };

          # Copy apps: `nix run .#<image>` writes the built image or UF2
          # into the repo's build/ directory. See nix/images.nix.
          #
          # `nix run .#gate` is the deterministic gate: every check of
          # this tree, and of any submodule carrying a flake, in one
          # observable run. See nix/gate.nix. It discovers what to gate
          # from the checkout, so the same command serves this repo
          # standalone and a checkout that nests it.
          #
          # `nix run .#gitlint` lints the branch commits of every tree
          # the same way, each against its own review base. See
          # nix/gitlint.nix.
          apps = images.apps // {
            gate = import ./nix/gate.nix { inherit pkgs system; };
            gitlint = import ./nix/gitlint.nix { inherit pkgs; };
          };

          # `nix fmt` entry point, matching the nixfmt check in
          # nix/checks.nix.
          formatter = pkgs.nixfmt;
        };

      # What a Mac gets: the shells nix/shells.nix gives that system, and
      # the formatter and the commit lint a commit made there needs. The
      # other outputs of `perSystem` stay on Linux: the Xtensa toolchains
      # are x86_64-linux tarballs, and the runners that gate are Linux.
      mac = perSystem "aarch64-darwin";
    in
    nixpkgs.lib.recursiveUpdate (flake-utils.lib.eachSystem [ "x86_64-linux" ] perSystem) {
      devShells.aarch64-darwin = mac.devShells;
      formatter.aarch64-darwin = mac.formatter;
      apps.aarch64-darwin = {
        inherit (mac.apps) gitlint;
      };
    }
    // {
      # Reusable wiring for a downstream repo that consumes this one as
      # a flake input and builds a workspace of its own against these
      # crates. Exporting the modules rather than letting the consumer
      # copy them is what keeps the two trees' toolchain pins, source
      # filters, dependency bags, and CI grouping from drifting apart;
      # every module already takes its inputs as explicit arguments, so
      # nothing here is a wrapper.
      #
      # `source`, `crate-graph` and `brands` take a `root`, so a consumer
      # points them at its own tree; `brands` takes a path prefix as well,
      # because the brand directories stay in this tree and a consumer
      # reaches them through the submodule.
      # `patched-crates` deliberately does not:
      # the patch files live here, and its whole job is to materialize
      # the pins this repo's `[patch]` table resolves against.
      lib.modules = {
        board-parity = ./nix/board-parity.nix;
        brand-gates = ./nix/brand-gates.nix;
        brands = ./nix/brands.nix;
        ci = ./nix/ci.nix;
        crate-graph = ./nix/crate-graph.nix;
        crate-roots = ./nix/crate-roots.nix;
        deps = ./nix/deps.nix;
        gate = ./nix/gate.nix;
        guards = ./nix/guards.nix;
        helpers = ./nix/lib.nix;
        instruction-paths = ./nix/instruction-paths.nix;
        layers = ./nix/layers.nix;
        patched-crates = ./nix/patched-crates.nix;
        probe-rs = ./nix/probe-rs.nix;
        source = ./nix/source.nix;
        test-util = ./nix/test-util.nix;
        toolchains = ./nix/toolchains.nix;
        units = ./nix/units.nix;
      };

      # The probe-rs overlay as this repo instantiates it. A consumer
      # carrying its own silicon-support series imports `lib.modules
      # .probe-rs` with `extraPatches` and uses the overlay that comes
      # back instead of this one.
      overlays.probe-rs = probeRsOverlay;
    };
}
