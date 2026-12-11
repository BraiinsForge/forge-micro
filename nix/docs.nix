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

# The doc table and the builder of the site.
#
# `cargo doc` cannot cover the workspace in one run, because the crates
# pin different targets and one run unites the features of all of them.
# A row names one crate, its universe and its features, and one
# derivation per universe runs `cargo doc --no-deps` once for each row.
# Rustdoc of stable writes one directory and one search index for each
# target, so the site is one directory for each universe, joined by a
# front page.
#
# `doctest-host` in nix/checks.nix builds the doc tests.
{ pkgs }:
let
  inherit (pkgs) lib;

  rowFlags =
    row:
    lib.concatStringsSep " " (
      lib.optional (row.noDefaultFeatures or false) "--no-default-features"
      ++ lib.optional (row ? features) "--features ${lib.concatStringsSep "," row.features}"
    );

  # Rustdoc names the directory of a crate after its library, which
  # has underscores where the package has hyphens.
  libName = crate: builtins.replaceStrings [ "-" ] [ "_" ] crate;

  fee = import ./fee.nix;

  # A universe has the name of its target, and the host has this one.
  hostUniverse = "host";
in
rec {
  inherit hostUniverse;

  # The kinds of row, each one run of `cargo doc`. A row names its
  # `crate` and its `universe`, and takes `env`, the environment the
  # build reads, `features` and `noDefaultFeatures`.
  #
  # `hostEnv` is what the host builds of the tree read.
  rowKinds =
    { hostEnv }:
    {
      # The fee is on, as in every other host gate; see nix/fee.nix.
      host = crate: {
        universe = hostUniverse;
        inherit crate;
        env = hostEnv // fee.on;
      };
    };

  # The rows of the open tree, from the kinds of `rowKinds`.
  openRows =
    { host }:
    map host [
      "ubos-ota"
      "ubos-led"
      "ubos-http"
      "ubos-auth"
      "ubos-build"
      "ubos-metrics"
      "ubos-mdns"
      "ubos-net"
      "ubos-psu"
      "snapshot"
      "ubos-eeprom"
      "ubos-assets"
      "assets-image"
      "embedded-i2c-unix"
      "ubos-mining"
      "mining-protocol"
      "ubos-asic"
      "ubos-tuner"
      "stratum-v1"
      "stratum-v2"
      "transitions"
      "stratum-client"
      "ubos-temperature"
      "ubos-display"
      "ubos-logging"
      "embassy-net-afpacket"
      "embedded-serial-unix"
      "serial-baudrate"
      "ubos-machine"
      "ubos-main-host"
      "ubos-webui"
      "ubos-thermal"
      "ubos-cooling"
      "ubos-manager"
      "host-runner"
    ]
    ++ [
      (host "ubos-core" // { features = [ "schema" ]; })
      (host "ubos-api" // { features = [ "schema" ]; })
      (host "ubos-prometheus" // { features = [ "gzip" ]; })
      (
        host "ubos-config"
        // {
          features = [
            "std"
            "schema"
          ];
        }
      )
      (host "ubos-events" // { features = [ "std" ]; })
    ];

  # The site: one directory for each universe, and a front page that
  # links the crates of each. `universes` maps a target, or
  # `hostUniverse`, to `craneLib`, `cargoArgs`, `env` and
  # `nativeBuildInputs`.
  mkSite =
    {
      src,
      rows,
      universes,
    }:
    let
      rowsOf = name: lib.filter (row: row.universe == name) rows;
      docsOf =
        name: u:
        let
          docRows = rowsOf name;
          isHost = name == hostUniverse;
          outDir = if isHost then "target/doc" else "target/${name}/doc";
          targetFlags = lib.optionalString (!isHost) "--target ${name}";
          run = lib.concatMapStringsSep "\n" (row: ''
            (
              ${lib.concatStringsSep "\n" (
                lib.mapAttrsToList (k: v: "export ${k}=${lib.escapeShellArg v}") (row.env or { })
              )}
              cd ${row.dir or "."}
              cargo doc --no-deps -p ${row.crate} ${targetFlags} ${u.cargoArgs or ""} ${rowFlags row}
            )
          '') docRows;
        in
        u.craneLib.mkCargoDerivation (
          {
            inherit src;
            pname = "ubos-doc";
            version = "0";
            pnameSuffix = "-${name}";
            cargoArtifacts = null;
            doInstallCargoArtifacts = false;
            # The libraries still warn, so the lints stop at a warning.
            RUSTDOCFLAGS = "--cap-lints warn";
            buildPhaseCargoCommand = ''
              export CARGO_TARGET_DIR="$PWD/target"
              ${run}
            '';
            installPhaseCommand = ''
              cp -r ${outDir} "$out"
            '';
          }
          // lib.optionalAttrs (u ? env) u.env
          // lib.optionalAttrs (u ? nativeBuildInputs) { inherit (u) nativeBuildInputs; }
        );
      built = lib.filterAttrs (name: _: rowsOf name != [ ]) universes;
      parts = lib.mapAttrs docsOf built;
      page =
        title: items:
        pkgs.writeText "index.html" ''
          <!doctype html>
          <meta charset="utf-8">
          <title>${title}</title>
          <h1>${title}</h1>
          <ul>
          ${lib.concatMapStringsSep "\n" (item: ''<li><a href="${item}/index.html">${item}</a></li>'') items}
          </ul>
        '';
      # Rustdoc of stable writes no page that lists the crates, and its
      # own pages link to one.
      cratesOf = name: page name (lib.naturalSort (map (row: libName row.crate) (rowsOf name)));
    in
    pkgs.runCommand "ubos-docs" { } ''
      mkdir -p "$out"
      cp ${page "Crates" (lib.attrNames built)} "$out/index.html"
      ${lib.concatStringsSep "\n" (
        lib.mapAttrsToList (name: drv: ''
          cp -r --no-preserve=mode ${drv} "$out/${name}"
          cp ${cratesOf name} "$out/${name}/index.html"
        '') parts
      )}
    '';

  # The rows and the site of the open tree. Both flakes of the pair call
  # it, so the open site has one recipe.
  openSite =
    {
      srcFor,
      craneLib,
      webuiHostEnv,
    }:
    let
      rows = openRows (rowKinds {
        hostEnv = webuiHostEnv;
      });
    in
    {
      inherit rows;
      site = mkSite {
        src = srcFor (map (row: row.crate) rows);
        inherit rows;
        universes.${hostUniverse} = {
          inherit craneLib;
        };
      };
    };
}
