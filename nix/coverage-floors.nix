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

# The share of its own lines, in percent, that the tests of each coverage
# row have to reach; the `line-coverage-floors` check holds every row to
# it. A row is held to the target of its kind once it reaches it, and to
# its present coverage until then, so the number here only moves up, by
# the change that adds the tests.
let
  targets = {
    # A fault in these can damage a board or leave it unable to boot.
    board = 85;
    # Protocol and state logic, which runs whole on the host.
    logic = 80;
  };
  # Code around a socket, a file or a device, which a host test reaches
  # in small part. The CRAP gate alone holds these rows.
  glue = 0;
in
{
  inherit targets;

  floors = {
    ubos-asic = targets.board;
    ubos-cooling = targets.board;
    ubos-eeprom = targets.board;
    ubos-mining = targets.board;
    ubos-ota = targets.board;
    ubos-psu = targets.board;
    ubos-temperature = targets.board;
    ubos-thermal = targets.board;

    mining-protocol = targets.logic;
    snapshot = targets.logic;
    stratum-client = targets.logic;
    stratum-v1 = targets.logic;
    stratum-v2 = targets.logic;
    transitions = targets.logic;
    ubos-api = targets.logic;
    ubos-assets = targets.logic;
    ubos-auth = targets.logic;
    ubos-config = targets.logic;
    ubos-config-off = targets.logic;
    ubos-config-std = targets.logic;
    ubos-core = targets.logic;
    ubos-events = targets.logic;
    ubos-manager = targets.logic;

    ubos-machine = glue;
    ubos-mdns = glue;
    ubos-metrics = glue;
    ubos-net = glue;
    ubos-prometheus = glue;

    # Glue rows that have tests of their own. Each one is held to its
    # present coverage, so its tests cannot go away with no failed check.
    embedded-i2c-unix = 97;
    host-runner = 14;
    ubos-http = 72;
    ubos-screen = 76;
    ubos-webui = 99;
  };
}
