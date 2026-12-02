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
# this holds the hosted members, which that refusal cannot see. A
# feature that a plan row passes to cargo is in no manifest, so this
# check does not see it.
#
# The check reads one workspace. A consumer of these crates has its own
# manifests, which can turn the feature on as well, so it runs this
# check over its own tree.
{
  pkgs,
  # The dependency walk over the manifests of the tree to hold; see
  # nix/crate-graph.nix.
  crateGraph,
}:
let
  inherit (pkgs) lib;

  feature = "test-util";
  found = crateGraph.enabledOutsideDev feature;
in
pkgs.runCommand "${feature}-dev-only" { } ''
  ${lib.concatMapStrings (pair: ''
    echo "${pair} turns on ${feature} outside the dev dependencies." >&2
  '') found}
  if [ ${toString (builtins.length found)} -ne 0 ]; then
    echo "Move the feature to a [dev-dependencies] line." >&2
  fi
  test ${toString (builtins.length found)} -eq 0
  touch $out
''
