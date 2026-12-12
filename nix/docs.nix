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
# A row names one crate, its universe and its features. A universe on
# nix/units.nix builds the pages of each row as one doc unit, which
# reads the units of the other checks, and one derivation joins them
# with the search index. A universe on crane runs `cargo doc --no-deps`
# once for each row in one derivation. The site is one directory for
# each universe, joined by a front page.
#
# `doctest-host` in nix/checks.nix builds the doc tests.
{ pkgs }:
let
  inherit (pkgs) lib;

  rowFlags =
    row:
    lib.concatStringsSep " " (
      lib.optional (row.privateItems or false) "--document-private-items"
      ++ lib.optional (row.noDefaultFeatures or false) "--no-default-features"
      ++ lib.optional (row ? features) "--features ${lib.concatStringsSep "," row.features}"
    );

  # Rustdoc names the directory of a crate after its library, which
  # has underscores where the package has hyphens.
  libName = crate: builtins.replaceStrings [ "-" ] [ "_" ] crate;

  fee = import ./fee.nix;

  # A universe has the name of its target, and the host has this one.
  hostUniverse = "host";
  armV8 = "thumbv8m.main-none-eabihf";
  armV6 = "thumbv6m-none-eabi";
  xtensa = "xtensa-esp32s3-none-elf";

  crateNames = siteRows: lib.naturalSort (map (row: libName row.crate) siteRows);

  # The theme of a reader who chose none. `docs/site.css` and
  # `docs/theme.js` have the same default for the pages of `htmlPage`.
  defaultTheme = "dark";

  # The files that each page of `htmlPage` loads from the top of its site.
  pageFiles = [
    ./docs/site.css
    ./docs/theme.js
  ];

  # A page in the shell of `docs/page.html`. `root` is the path from the
  # page to the top of its site, and `nav` is the links of its header.
  htmlPage =
    {
      title,
      body,
      root ? "",
      nav ? "",
    }:
    pkgs.writeText "index.html" (
      builtins.replaceStrings
        [
          "@title@"
          "@root@"
          "@nav@"
          "@body@"
        ]
        [
          (lib.escapeXML title)
          root
          nav
          body
        ]
        (builtins.readFile ./docs/page.html)
    );

  linkList = links: ''
    <ul class="links">
    ${lib.concatMapStringsSep "\n" (
      link: ''<li><a href="${lib.escapeXML link.href}">${lib.escapeXML link.text}</a></li>''
    ) links}
    </ul>'';

  # The links to `crates` from a page that has `dir` before each of them.
  crateLinks =
    dir: crates:
    linkList (
      map (crate: {
        href = "${dir}${crate}/index.html";
        text = crate;
      }) crates
    );

  # Each universe of `siteRows` with its crates, and its directory under
  # `prefix`.
  targetsIn =
    prefix: siteRows:
    lib.mapAttrsToList (universe: universeRows: {
      name = universe;
      dir = "${prefix}${universe}";
      crates = crateNames universeRows;
    }) (lib.groupBy (row: row.universe) siteRows);

  # The page comes from the doc table, so a new target or a new guide
  # gets its link with no other change. A group is a `title` over the
  # `targets` of one tree.
  frontPage =
    { groups, sections }:
    htmlPage {
      title = "Documentation";
      body = ''
        ${lib.concatMapStringsSep "\n" (section: ''
          <section>
          <h2>${lib.escapeXML section.title}</h2>
          ${linkList section.links}
          </section>'') sections}
        ${lib.concatMapStringsSep "\n" (group: ''
          <section>
          <h2>${lib.escapeXML group.title}</h2>
          ${lib.concatMapStringsSep "\n" (target: ''
            <div class="target">
            <h3><a href="${target.dir}/index.html">${target.name}</a></h3>
            ${crateLinks "${target.dir}/" target.crates}
            </div>'') group.targets}
          </section>'') groups}
      '';
    };

  lycheeEnv = {
    nativeBuildInputs = [ pkgs.lychee ];
    # Lychee builds its HTTP client at the start, also when offline,
    # and the client refuses to start with no certificate store.
    SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
  };
in
rec {
  inherit hostUniverse armV8;

  # The three kinds of row, each one run of `cargo doc`. A row names
  # its `crate` and its `universe`, and takes `dir`, the directory the
  # run starts in, `env`, the environment the build reads, `features`,
  # `noDefaultFeatures`, `privateItems`, which shows the private items,
  # `spec`, which names the package where its name is ambiguous, and
  # `workspaceEnv`, which is that of `boardPlan` in nix/units.nix.
  #
  # `hostEnv` is what the host builds of the tree read, `boardEnv`
  # gives the environment of one board, and `boardFee` the fee state of
  # its checks, which a universe on nix/units.nix plans the board in.
  rowKinds =
    {
      hostEnv,
      boardEnv,
      boardFee,
    }:
    {
      # The fee is on, as in every other host gate; see nix/fee.nix.
      host = crate: {
        universe = hostUniverse;
        inherit crate;
        env = hostEnv // fee.on;
      };
      # A firmware binary runs in the directory of its crate, so cargo
      # reads the config of the board, and it shows its private items,
      # because nothing else documents it.
      board = universe: crate: {
        inherit universe crate;
        dir = "firmware/${crate}";
        env = boardEnv crate;
        fee = boardFee crate;
        privateItems = true;
      };
      library = universe: crate: {
        inherit universe crate;
        env = fee.on;
      };
    };

  # The rows of the open tree, from the kinds of `rowKinds`.
  openRows =
    {
      host,
      board,
      library,
    }:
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
    ++ map (board armV8) [
      "forge-axe"
      "bmm-pico"
      "rp2350"
      "hashnode"
      "rp2350-bootloader"
    ]
    ++ map (board armV6) [
      "rp2040"
      "rp2040-bootloader"
    ]
    ++ map (library armV8) [
      "rp235x-sha256"
      "ubos-firmware"
    ]
    ++ map (library xtensa) [
      "esp32s3-tsens"
      "ubos-esp32"
    ]
    ++ [
      (host "ubos-core" // { features = [ "schema" ]; })
      (host "ubos-api" // { features = [ "schema" ]; })
      # The features of `clippy-ubos-prometheus-gzip`, as each row has
      # those of a clippy check, so its doc unit reads the units of
      # that check.
      (
        host "ubos-prometheus"
        // {
          noDefaultFeatures = true;
          features = [ "gzip" ];
        }
      )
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
      # The rp235xa half, which is the half the site documents.
      (
        library armV8 "ubos-rp"
        // {
          features = [
            "rp235x"
            "embassy-rp/rp235xa"
            "embassy-rp/imagedef-none"
          ];
        }
      )
      (library armV8 "rp-bootloader" // { features = [ "embassy-rp/rp235xa" ]; })
      # The firmware crate shares its name with the PAC crate.
      (board xtensa "esp32s3" // { spec = "esp32s3@0.1.0"; })
    ];

  # The check that every member has a row, so a new crate cannot stay
  # out of the site. It is a derivation, so a missing row fails this one
  # check and the others still evaluate.
  rowsCheck =
    { members, rows }:
    let
      covered = map (row: row.crate) rows;
      missing = lib.subtractLists covered members;
    in
    pkgs.runCommand "doc-rows" { } ''
      ${lib.optionalString (missing != [ ]) ''
        echo "no doc row for: ${lib.concatStringsSep " " missing}" >&2
        exit 1
      ''}
      touch "$out"
    '';

  # The site: one directory for each universe, and a front page that
  # links the crates of each. `universes` maps a target, or
  # `hostUniverse`, to `plan`, which gives the plan of nix/units.nix
  # for a row and for what the row says of its docs, or to `craneLib`,
  # `cargoArgs`, `cargoVendorDir`, `env` and `nativeBuildInputs`. `sites` names the sites of other trees, each
  # with its `rows`, its `sections` and its built `site`, which the
  # front page links beside the universes. A section is a `title` over
  # `links`, each an `href` and its `text`, and `guidesOf` makes one.
  #
  # A universe documents its own rows alone, and rustdoc writes a link
  # into another crate only when the directory of that crate exists. So
  # each universe gets a link to the pages and to the sources of every
  # crate that another universe or another site documents.
  mkSite =
    {
      src,
      rows,
      universes,
      sites ? { },
      sections ? [ ],
    }:
    let
      rowsOf = name: lib.filter (row: row.universe == name) rows;
      # The universe that documents each crate, from the top of the site.
      homesIn =
        prefix: siteRows:
        lib.listToAttrs (
          map (row: lib.nameValuePair (libName row.crate) "${prefix}${row.universe}") siteRows
        );
      homes = lib.concatMapAttrs (name: other: homesIn "${name}/" other.rows) sites // homesIn "" rows;
      foreignOf = name: removeAttrs homes (map (row: libName row.crate) (rowsOf name));
      docsOf =
        name: u:
        let
          docRows = rowsOf name;
          foreignDirs = lib.concatMapStringsSep " " (crate: "${outDir}/${crate}") (
            lib.attrNames (foreignOf name)
          );
          isHost = name == hostUniverse;
          outDir = if isHost then "target/doc" else "target/${name}/doc";
          targetFlags = lib.optionalString (!isHost) "--target ${name}";
          run = lib.concatMapStringsSep "\n" (row: ''
            (
              ${lib.concatStringsSep "\n" (
                lib.mapAttrsToList (k: v: "export ${k}=${lib.escapeShellArg v}") (row.env or { })
              )}
              cd ${row.dir or "."}
              cargo doc --no-deps -p ${row.spec or row.crate} ${targetFlags} ${u.cargoArgs or ""} ${rowFlags row}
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
            RUSTDOCFLAGS = "-D warnings --default-theme ${defaultTheme}";
            buildPhaseCargoCommand = ''
              export CARGO_TARGET_DIR="$PWD/target"
              # Rustdoc links a crate of another row only when the directory
              # of that crate exists, so each one exists before the first row.
              mkdir -p ${
                lib.concatMapStringsSep " " (row: "${outDir}/${libName row.crate}") docRows
              } ${foreignDirs}
              ${run}
              ${lib.optionalString (foreignDirs != "") ''
                # The site puts a link in the place of each of these.
                rmdir ${foreignDirs} || {
                  echo "A crate of this universe wrote into the directory of a crate that another universe documents." >&2
                  exit 1
                }
              ''}
            '';
            installPhaseCommand = ''
              cp -r ${outDir} "$out"
            '';
          }
          // lib.optionalAttrs (u ? env) u.env
          // lib.optionalAttrs (u ? cargoVendorDir) { inherit (u) cargoVendorDir; }
          // lib.optionalAttrs (u ? nativeBuildInputs) { inherit (u) nativeBuildInputs; }
        );
      # What a row says of its docs to its plan. Each crate of the site
      # is a sibling, because the site puts a link to the crates of the
      # other universes in the directory of this one, and rustdoc
      # writes a relative address of another kind wrongly.
      docOf = name: row: {
        flags = [
          "-D"
          "warnings"
          "--default-theme"
          defaultTheme
        ]
        ++ lib.optional (row.privateItems or false) "--document-private-items";
        siblings = lib.attrNames homes;
      };
      # The pages of the doc units of a universe, with the search index
      # and the shared files that rustdoc writes from the data of each.
      # Stable rustdoc takes the option for that data only with
      # `RUSTC_BOOTSTRAP`.
      joinOf =
        name: u:
        let
          plans = map (row: u.plan row (docOf name row)) (rowsOf name);
          docUnits = lib.concatMap (plan: lib.attrValues plan.docs) plans;
        in
        pkgs.runCommand "ubos-doc-${name}" { RUSTC_BOOTSTRAP = "1"; } ''
          mkdir "$out"
          ${lib.concatMapStrings (unit: ''
            cp -r --no-preserve=mode ${unit}/doc/. "$out"
          '') docUnits}
          ${(lib.head plans).rustc}/bin/rustdoc -Z unstable-options -o "$out" \
            --default-theme ${defaultTheme} \
            ${lib.concatMapStringsSep " " (unit: "--read-doc-meta-dir ${unit}/meta") docUnits}
        '';
      built = lib.filterAttrs (name: _: rowsOf name != [ ]) universes;
      parts = lib.mapAttrs (name: u: if u ? plan then joinOf name u else docsOf name u) built;
      # Rustdoc of stable writes no page that lists the crates, and its
      # own pages link to one.
      cratesOf =
        name:
        htmlPage {
          title = name;
          root = "../";
          nav = ''<a href="../index.html">All targets</a>'';
          body = ''
            <section>
            ${crateLinks "" (crateNames (rowsOf name))}
            </section>
          '';
        };
      front = frontPage {
        groups = [
          {
            title = "Crates";
            targets = targetsIn "" rows;
          }
        ]
        ++ lib.mapAttrsToList (name: other: {
          title = "Crates of the ${name} tree";
          targets = targetsIn "${name}/" other.rows;
        }) sites;
        sections = sections ++ lib.concatMap (other: other.sections) (lib.attrValues sites);
      };
      # A row of a universe that is not built would leave its crate out
      # of the site while `rowsCheck` counts the crate as covered.
      strays = map (row: row.crate) (lib.filter (row: !(universes ? ${row.universe})) rows);
      clashes = lib.intersectLists (lib.attrNames sites) (lib.attrNames built);
    in
    assert lib.assertMsg (
      strays == [ ]
    ) "These doc rows name a universe that the site does not have: ${lib.concatStringsSep " " strays}";
    # Each one is a directory at the top of the site.
    assert lib.assertMsg (
      clashes == [ ]
    ) "A site and a universe have the same name: ${lib.concatStringsSep " " clashes}";
    pkgs.runCommand "ubos-docs" { } ''
      mkdir -p "$out"
      cp ${front} "$out/index.html"
      ${lib.concatMapStringsSep "\n" (file: ''cp ${file} "$out/${baseNameOf file}"'') pageFiles}
      ${lib.concatStringsSep "\n" (
        lib.mapAttrsToList (name: other: ''cp -r ${other.site} "$out/${name}"'') sites
      )}
      ${lib.concatStringsSep "\n" (
        lib.mapAttrsToList (name: drv: ''
          cp -r --no-preserve=mode ${drv} "$out/${name}"
          cp ${cratesOf name} "$out/${name}/index.html"
          ${lib.concatStringsSep "\n" (
            lib.mapAttrsToList (crate: home: ''
              ln -s "../${home}/${crate}" "$out/${name}/${crate}"
              ln -s "../../${home}/src/${crate}" "$out/${name}/src/${crate}"
            '') (foreignOf name)
          )}
        '') parts
      )}
    '';

  # A section of guides for the front page: the markdown files of `dir`,
  # each a link under `base`, the address that shows `dir`.
  guidesOf =
    {
      title,
      base,
      dir,
    }:
    {
      inherit title;
      links =
        map
          (file: {
            href = "${base}/${file}";
            text = file;
          })
          (
            lib.naturalSort (
              lib.attrNames (
                lib.filterAttrs (name: type: type == "regular" && lib.hasSuffix ".md" name) (builtins.readDir dir)
              )
            )
          );
    };

  # A universe of an ARM target, which builds the C of `secp256k1-sys`
  # with the arm-none-eabi gcc.
  armUniverse =
    { craneLib, helpers }:
    target: {
      inherit craneLib;
      env = helpers.armCc target;
      nativeBuildInputs = [ pkgs.gcc-arm-embedded ];
    };

  # The host universe on `units`, the plans of nix/units.nix. The fee is
  # on, as in every other host gate, and no test is planned, because a
  # doc unit reads none.
  hostDocs = units: {
    plan =
      row: doc:
      units.hostPlan {
        inherit (row) crate;
        features = row.features or [ ];
        noDefaultFeatures = row.noDefaultFeatures or false;
        fee = fee.on;
        tests = false;
        inherit doc;
      };
  };

  # The universe of a board target on `units`. A row is planned as its
  # clippy check plans it, in the release profile and with the fee of
  # the check, so its doc unit reads the units of that check.
  boardDocs = units: target: {
    plan =
      row: doc:
      units.boardPlan {
        name = row.crate;
        inherit target doc;
        features = row.features or [ ];
        noDefaultFeatures = row.noDefaultFeatures or false;
        workspaceEnv = row.workspaceEnv or { };
        fee = row.fee or { };
      };
  };

  # The rows and the site of the open tree, from the tree at `root`.
  # Both flakes of the pair call it, so the open site has one recipe.
  openSite =
    {
      root,
      srcFor,
      units,
      craneLib,
      espCraneLib,
      espCargoVendorDir,
      xtensaEspToolchain,
      helpers,
      webuiEnv,
      webuiHostEnv,
    }:
    let
      rows = openRows (rowKinds {
        hostEnv = webuiHostEnv;
        boardEnv = name: webuiEnv name // boardFee name;
        inherit boardFee;
      });
      boardFee = name: fee.envFor (root + "/firmware/${name}");
      sections = [
        (guidesOf {
          title = "Guides across crates";
          base = "https://gitlab.ii.zone/bos/ubos/ubos-main/-/blob/master/docs";
          dir = root + "/docs";
        })
      ];
    in
    {
      inherit rows sections;
      site = mkSite {
        src = srcFor (map (row: row.crate) rows);
        inherit rows sections;
        universes = lib.genAttrs [ armV8 armV6 ] (boardDocs units) // {
          ${hostUniverse} = hostDocs units;
          ${xtensa} = {
            craneLib = espCraneLib;
            cargoArgs = "-Z build-std=core";
            cargoVendorDir = espCargoVendorDir;
            env = helpers.espCrossEnv // helpers.espRustflags;
            nativeBuildInputs = [ xtensaEspToolchain ];
          };
        };
      };
    };

  # The link check over the markdown of `root`, offline, so it reads the
  # links between files and no URL. `exclude` names the trees under
  # `root` that another flake checks. It reads no page of the site, so a
  # change of markdown alone builds no docs.
  linksCheck =
    { root, exclude }:
    pkgs.runCommand "links" lycheeEnv ''
      # The HTML of `root` is the templates of the dashboard, and the
      # instruction files are in hidden directories.
      lychee --offline --no-progress --hidden --extensions md \
        ${
          # Lychee reads an excluded path as a pattern over the whole
          # path, so each one is anchored at `root`.
          lib.concatMapStringsSep " " (
            path: "--exclude-path ${lib.escapeShellArg "^${lib.escapeRegex "${root}/${path}/"}"}"
          ) exclude
        } \
        ${root}
      touch "$out"
    '';

  # The same check over the pages of `site`.
  siteLinksCheck =
    site:
    pkgs.runCommand "doc-links" lycheeEnv ''
      lychee --offline --no-progress ${site}
      touch "$out"
    '';

  # The doc checks of one tree: the site builds with no warning, every
  # member has a row, and no link of the markdown or of the site is
  # broken. Both flakes of the pair take them from here, so the two
  # trees are gated alike.
  checks =
    {
      root,
      members,
      rows,
      site,
      exclude,
    }:
    {
      doc = site;
      doc-rows = rowsCheck { inherit members rows; };
      links = linksCheck { inherit root exclude; };
      doc-links = siteLinksCheck site;
    };
}
