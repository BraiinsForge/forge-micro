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

# micro-sv2 is a workspace of its own, so it builds and is borrowed
# without the rest of this tree, but it follows this tree's versions.
# Every registry or git crate its lockfile resolves must be at a version
# the root lockfile also holds, and a dependency both tables declare
# with a version must ask for the same one. The features of a
# dependency are not compared. The fix for a failure is `cargo update`
# in the workspace that is behind.
{
  pkgs,
  root,
}:
let
  inherit (pkgs) lib;
  readToml = path: builtins.fromTOML (builtins.readFile path);
  lockOf = path: (readToml path).package;
  rootVersions = lib.mapAttrs (_: map (pkg: pkg.version)) (
    builtins.groupBy (pkg: pkg.name) (lockOf (root + "/Cargo.lock"))
  );
  # A path crate has no `source`, and a crate the root lockfile lacks has
  # no version to follow.
  lockDrift =
    map
      (
        pkg:
        "${pkg.name} ${pkg.version} (the root lockfile has ${
          lib.concatStringsSep ", " rootVersions.${pkg.name}
        })"
      )
      (
        builtins.filter (
          pkg:
          pkg ? source && rootVersions ? ${pkg.name} && !builtins.elem pkg.version rootVersions.${pkg.name}
        ) (lockOf (root + "/micro-sv2/Cargo.lock"))
      );
  rootTable = (readToml (root + "/Cargo.toml")).workspace.dependencies;
  ownTable = (readToml (root + "/micro-sv2/Cargo.toml")).workspace.dependencies;
  versionOf = spec: if builtins.isString spec then spec else spec.version;
  # A path or git entry has no version to compare.
  hasVersion = spec: builtins.isString spec || spec ? version;
  tableDrift =
    map
      (
        name:
        "${name} asks for ${versionOf ownTable.${name}}, the root table for ${versionOf rootTable.${name}}"
      )
      (
        builtins.filter (
          name:
          rootTable ? ${name}
          && hasVersion ownTable.${name}
          && hasVersion rootTable.${name}
          && versionOf ownTable.${name} != versionOf rootTable.${name}
        ) (builtins.attrNames ownTable)
      );
  drift = lockDrift ++ tableDrift;
in
pkgs.runCommand "micro-sv2-alignment" { } ''
  ${lib.concatMapStrings (
    d: "echo ${lib.escapeShellArg "micro-sv2 does not follow the root workspace: ${d}"} >&2\n"
  ) drift}
  test ${toString (builtins.length drift)} -eq 0
  touch $out
''
