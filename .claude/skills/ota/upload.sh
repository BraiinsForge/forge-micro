#!/usr/bin/env bash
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

# Sends a firmware image to a board over its REST API, one flash sector
# for each request, and waits for the ack of each. That is the pace the
# Ethernet chip of a board can take: the one-request route outruns it
# and takes an RP2350 board off the network, so this script does not
# offer it. The board restarts at once after the last ack, so that
# answer can be lost: the caller reads the result from the board and
# not from this exit code.
#
#   upload.sh <ip> <image>

set -euo pipefail

# A board keeps the default credentials until its operator changes
# them. A board that refuses them fails with the 401.
readonly CREDENTIALS="${OTA_CREDENTIALS:-root:root}"
readonly TIMEOUT_SECONDS=10
# One erase sector of the flash, which is the size of an OTA chunk.
readonly SECTOR_BYTES=4096
# An empty Expect header, because a curl that asks for `100 Continue`
# on a body of this size waits a second for an answer no board gives.
readonly NO_EXPECT='Expect:'
# The exit codes of curl for an answer that was cut short, for a peer
# that closed with no answer and for a read that failed. Each comes
# after the request is sent.
readonly CURL_PARTIAL_FILE=18
readonly CURL_EMPTY_REPLY=52
readonly CURL_RECV_ERROR=56
# The exit code of curl for a timeout. It covers a sector that did not
# leave too, and the count of the bytes that curl sent tells the two
# apart.
readonly CURL_TIMEOUT=28

err() {
  echo "upload.sh: $*" >&2
}

# Succeeds when curl ended with no answer to a request that it sent.
# Only that can mean a restart: an HTTP error is an answer, so the board
# refused the image, and a sector that was never sent restarts nothing.
#
#   answer_lost <curl status> <bytes that curl sent> <bytes of the sector>
answer_lost() {
  local status="$1" sent="$2" length="$3"
  case "${status}" in
    "${CURL_PARTIAL_FILE}" | "${CURL_EMPTY_REPLY}" | "${CURL_RECV_ERROR}")
      return 0
      ;;
  esac
  (( status == CURL_TIMEOUT && sent == length ))
}

main() {
  if (( $# != 2 )); then
    err "usage: upload.sh <ip> <image>"
    exit 2
  fi
  local url="http://$1/api/system/OTA/chunk"
  local file="$2"
  if [[ ! -r "${file}" ]]; then
    err "cannot read ${file}"
    exit 1
  fi
  local size offset=0 length reply ack status
  local -a final
  # -L, because dd reads through a symlink and the size must be that
  # of the same file.
  size="$(stat -L -c %s "${file}")"
  if (( size == 0 )); then
    err "${file} is empty"
    exit 1
  fi
  while (( offset < size )); do
    length=$(( size - offset < SECTOR_BYTES
      ? size - offset : SECTOR_BYTES ))
    final=()
    if (( offset + length == size )); then
      final=(--header 'X-OTA-Final: 1')
    fi
    status=0
    reply="$(dd if="${file}" bs="${SECTOR_BYTES}" \
        skip="$(( offset / SECTOR_BYTES ))" count=1 status=none \
      | curl --silent --show-error --fail-with-body \
        --max-time "${TIMEOUT_SECONDS}" --user "${CREDENTIALS}" \
        --request POST --header 'Content-Type: application/octet-stream' \
        --header "${NO_EXPECT}" \
        --header "X-OTA-Offset: ${offset}" "${final[@]}" \
        --write-out '\n%{size_upload}' \
        --data-binary @- "${url}")" || status=$?
    ack="${reply%$'\n'*}"
    if (( status != 0 )); then
      if (( ${#final[@]} > 0 )) \
          && answer_lost "${status}" "${reply##*$'\n'}" "${length}"; then
        echo "no answer to the last sector, read the board: ${ack}"
        return 0
      fi
      err "the sector at ${offset} of ${size} failed: ${ack}"
      exit 1
    fi
    offset=$(( offset + length ))
  done
  echo "${ack} after ${size} bytes"
}

main "$@"
