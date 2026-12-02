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

# A crate opens its helpers to the tests of another crate behind a
# feature named `test-util`, and the feature makes them public, so a
# table other than the dev one would put them in what the crate ships.
# Each crate with the feature refuses a bare-metal target itself, and
# this holds the hosted members, which that refusal cannot see. It
# holds each such crate to the refusal too, which is one line that
# nothing else makes a new crate copy. A plan row or a cargo command
# line can turn the feature on with no manifest in the way, so the
# build files of the tree must not name it as a feature.
#
# The check reads one workspace. A consumer of these crates has its own
# manifests, which can turn the feature on as well, so it runs this
# check over its own tree.
{
  pkgs,
  # The dependency walk over the manifests of the tree to hold; see
  # nix/crate-graph.nix.
  crateGraph,
  # The tree those manifests are in, with its nix sources.
  root,
}:
let
  inherit (pkgs) lib;

  feature = "test-util";
  refusal = ''#[cfg(all(feature = "${feature}", target_os = "none"))]'';
  found = crateGraph.enabledOutsideDev feature;
  # A crate with no `src/lib.rs` has no refusal that this can read.
  refuses =
    dir:
    let
      libRs = root + "/${dir}/src/lib.rs";
    in
    builtins.pathExists libRs && lib.hasInfix refusal (builtins.readFile libRs);
  open = builtins.filter (dir: !refuses dir) (crateGraph.declaring feature);

  # The feature as a plan row or a cargo command line spells it: in
  # quotes, after the `/` of a dependency, or in the list after the flag.
  listed = "[A-Za-z0-9_/?-]+[ ,]";
  passed = ''(["'/,]|(--features[ =]|-F ?)["']?(${listed})*)${feature}(["', ]|$)'';
  # The file types that hold a cargo command line: a nix source, a cargo
  # alias, a CI job and a script.
  buildExts = [
    "nix"
    "toml"
    "yml"
    "yaml"
    "sh"
  ];
  # Every such file of the tree, because a list of directories would
  # miss the next one that builds a crate. A manifest names the feature
  # to declare it, and the graph above reads it.
  buildFiles = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.fileFilter (
      file: file.name != "Cargo.toml" && builtins.any file.hasExt buildExts
    ) root;
  };
in
pkgs.runCommand "${feature}-dev-only" { } ''
  ${lib.concatMapStrings (pair: ''
    echo "${pair} turns on ${feature} outside the dev dependencies." >&2
  '') found}
  if [ ${toString (builtins.length found)} -ne 0 ]; then
    echo "Move the feature to a [dev-dependencies] line." >&2
  fi
  ${lib.concatMapStrings (dir: ''
    echo "${dir}/src/lib.rs does not refuse ${feature} for a bare-metal target." >&2
  '') open}
  if [ ${toString (builtins.length open)} -ne 0 ]; then
    echo "Put a compile_error! under this line:" ${lib.escapeShellArg refusal} >&2
  fi
  # This file is the one that names the feature, to hold the others.
  if (cd ${buildFiles} && grep -rnE --exclude=${feature}.nix ${lib.escapeShellArg passed}) >&2; then
    echo "A build file must not pass ${feature} to cargo." >&2
    exit 1
  fi
  test ${toString (builtins.length found + builtins.length open)} -eq 0
  touch $out
''
