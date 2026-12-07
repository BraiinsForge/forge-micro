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

# The log filter a board ships. A board states `DEFMT_LOG` in the `[env]`
# of its own `.cargo/config.toml`, which a nix build does not read; see
# `boardPlan` in nix/units.nix.
{
  # The `DEFMT_LOG` a crate's cargo config states, as an env. A table
  # form, which cargo accepts, is refused by name, because a plan writes
  # each value of its env as a TOML string.
  envFor =
    crateDir:
    let
      file = crateDir + "/.cargo/config.toml";
      log = (builtins.fromTOML (builtins.readFile file)).env.DEFMT_LOG;
    in
    if builtins.isString log then
      { DEFMT_LOG = log; }
    else
      throw "DEFMT_LOG in ${toString file} must be a plain string";
}
