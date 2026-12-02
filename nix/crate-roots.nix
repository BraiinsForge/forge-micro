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

# The gate on the shape of a crate root; the rule is in
# .claude/rules/firmware.md. Both trees of the pair run it, so it lives
# here and each tree calls it with its own root, the way
# nix/instruction-paths.nix is shared: two copies of one rule drift.
{
  pkgs,
  # The tree whose crate roots are read.
  root,
  # The fewest crate roots the scan must reach, so that a scan that
  # reads nothing fails rather than passes.
  minRoots,
  # The `find` path patterns of the vendored crates, which keep the
  # shape of their upstream. Each tree names its own, because a
  # consumer tree reaches the ones of this tree one level down and
  # holds first-party crates under the same directory names.
  vendored,
}:
let
  # An item at the top level: a type, a function, a constant, a static,
  # an `impl` or a `macro_rules!`, behind any visibility and qualifiers.
  # A `mod` declaration, a `use` and a macro call such as the event
  # block match nothing here, and they are what a root keeps.
  item = ''^(pub(\([^)]*\))? +)?((async|const|unsafe|extern( +"[^"]*")?) +)*(fn|struct|enum|union|trait|type|const|static|impl|macro_rules!)([ <]|$)'';
  # A module or an `extern` block with a body: the items inside it are
  # indented, so `item` does not see them.
  block = ''^(pub(\([^)]*\))? +)?(unsafe +)?(mod +[A-Za-z0-9_]+|extern( +"[^"]*")?) *\{'';
  excludes = pkgs.lib.concatMapStringsSep " " (
    pattern: "-not -path ${pkgs.lib.escapeShellArg pattern}"
  ) vendored;
in
pkgs.runCommand "crate-roots" { } ''
  cd ${root}
  find . -path '*/src/lib.rs' ${excludes} | sort > "$TMPDIR/roots"
  mapfile -t roots < "$TMPDIR/roots"
  if [ "''${#roots[@]}" -lt ${toString minRoots} ]; then
    echo "crate-roots: the scan found ''${#roots[@]} crate roots, fewer than ${toString minRoots}." >&2
    exit 1
  fi
  # grep answers 1 for no match, and anything above that is a fault of
  # the scan, which must not read as a clean tree.
  status=0
  grep -nE ${pkgs.lib.escapeShellArg "${item}|${block}"} "''${roots[@]}" || status=$?
  if [ "$status" -eq 0 ]; then
    echo "crate-roots: each line above is an item in a crate root." >&2
    echo "Move the item to a module, and keep its path with a pub use line." >&2
    exit 1
  fi
  if [ "$status" -ne 1 ]; then
    echo "crate-roots: grep failed with status $status, so the scan read nothing." >&2
    exit 1
  fi
  touch $out
''
