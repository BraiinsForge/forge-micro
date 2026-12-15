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

# Prints the version of the git tree that holds the working directory,
# from its release tags, for the step after the build that stamps an
# ELF. A nix build cannot read the tags of its tree, so that step runs
# outside nix. Packaged with writeShellApplication so shellcheck and the
# PATH deps come for free. The forms of a tag stand in front of the
# script, in a file of their own, so that every tool that checks a tag
# reads the same forms.
{
  writeShellApplication,
  git,
  coreutils,
}:
writeShellApplication {
  name = "tree-version";
  runtimeInputs = [
    git
    coreutils
  ];
  text = builtins.readFile ./forms.sh + builtins.readFile ./tree-version.sh;
}
