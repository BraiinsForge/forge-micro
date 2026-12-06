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

# Cargo runner shared by the boards: forwards to probe-rs-runner
# with the chip from $PROBE_RS_CHIP (each crate's .cargo/config.toml [env]
# sets it) and an optional --probe from $PROBE_SERIAL. Export
# $PROBE_SERIAL to pick one probe when several are plugged in; bare
# `cargo run` leaves it unset and auto-selects the only attached probe.
#
# This indirection exists because cargo's `--config` merges array values
# from the CLI with config.toml rather than replacing them, so an alias
# that set target.<triple>.runner=[...] concatenated its args with the
# base runner's and fed probe-rs two --chip flags.

chip="${PROBE_RS_CHIP:?PROBE_RS_CHIP must be set (see .cargo/config.toml [env])}"

# Default to `run` (flash + reset + monitor). The attach aliases set
# PROBE_RS_ACTION=attach so `cargo attach` streams defmt without flashing
# or resetting. Both take the same --chip/--probe/--log-format/ELF args.
args=("${PROBE_RS_ACTION:-run}" --chip "$chip")
if [ -n "${PROBE_SERIAL:-}" ]; then
  args+=(--probe "$PROBE_SERIAL")
fi
log_format=(--log-format "{t:>10} {f:<14} [{L}] {s}")

# `cargo run` appends the freshly built ELF as the first positional arg.
# PROBE_RS_ELF overrides it so `cargo attach` decodes defmt against the
# binary already on the board rather than this build's; mismatched symbol
# tables decode to garbage. Trailing args after `--` forward either way.
elf="${PROBE_RS_ELF:-$1}"
shift || true

# A build does not hold its version, so the ELF that goes to the board
# gets the version of the tree first. `attach` flashes nothing, so it
# leaves the file as it is. A file that PROBE_RS_ELF names is not this
# build, so it goes to the board with the version it holds.
if [ "${PROBE_RS_ACTION:-run}" = "run" ] && [ -z "${PROBE_RS_ELF:-}" ]; then
  version="$(tree-version)"
  stamp-id "$elf" "$version"
fi

exec probe-rs-runner "${args[@]}" "${log_format[@]}" "$elf" "$@"
