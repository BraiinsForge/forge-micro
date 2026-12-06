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

# Shared shell guards for firmware images.
#
# Every shipped binary must fit its OTA slot budget and must not bake
# in a pool worker. POOL_USER overrides the empty default at build
# time; a developer uses POOL_USER=braiinstest to test mining. A pure
# nix build strips POOL_USER from the sandbox, so the default empty
# worker is always used and a worker cannot leak; the POOL_USER guard
# only bites on an `--impure` build that forwarded it, where it fails
# the build before such an artifact escapes. Rendering the guard from
# one function keeps the per-board copies from drifting apart.
{ }:
rec {
  # Maximum flash bytes allowed before CI fails the size guard.
  # The value is the embassy-boot ACTIVE partition budget. The 2 MiB
  # flash is split into a 128 KiB bootloader, a 4 KiB state word, an
  # 8 KiB config store at the tail, and the remaining 1908 KiB shared
  # 50/50 between the ACTIVE and DFU slots (ACTIVE 952 KiB, DFU one
  # page larger at 956 KiB; see firmware/rp2350-bootloader/memory.x).
  # rp2350 and bmm-pico reuse the rp2350-bootloader with this
  # layout, and rp2040 mirrors it, so an image over 952 KiB does
  # not fit the slot.
  # The kibibyte count is the source of truth. The ota-image-limit
  # check greps both source files for "<slotMaxKiB> * 1024" so a drift
  # in OTA_MAX_IMAGE_BYTES (ubos/ubos-api/src/system.rs) or
  # OTA_MAX_DEFAULT (ubos/ubos-webui/web/components/ConfigSystem.tsx)
  # fails CI.
  slotMaxKiB = 952;
  slotMaxBytes = slotMaxKiB * 1024;

  # esp32s3 OTA app-slot budget. The 8 MiB flash is partitioned into
  # two equal 3 MiB app slots (ota_0/ota_1 in the board's partition
  # table), so the image the OTA endpoint writes into the inactive
  # slot may be up to 3 MiB — larger than the RP ACTIVE budget. Keep
  # in sync with Ota::MAX_IMAGE_BYTES in
  # firmware/esp32s3/src/config.rs.
  esp32s3SlotKiB = 3 * 1024;
  esp32s3SlotBytes = esp32s3SlotKiB * 1024;

  # Render the slot-size and pool-worker guard for one binary.
  # `bin` is a shell word naming the file to inspect; quote it at the
  # call site if it is a variable reference. A null `maxBytes` skips
  # the size check for boards that are not OTA targets. `cleanup` is
  # prepended to each failing exit, e.g. to remove a temp file.
  imageGuard =
    {
      name,
      bin,
      maxBytes ? null,
      budgetLabel ? "slot limit",
      cleanup ? "",
    }:
    (
      if maxBytes == null then
        ""
      else
        ''
          size=$(wc -c < ${bin})
          echo "${name} image size: $size bytes / ${toString maxBytes} bytes (${budgetLabel})"
          if [ "$size" -gt "${toString maxBytes}" ]; then
            echo "ERROR: ${name} release image ($size bytes) exceeds the" \
                 "${toString maxBytes}-byte ${budgetLabel}. See docs/OTA.md."
            ${cleanup}exit 1
          fi
        ''
    )
    + ''
      if [ -n "''${POOL_USER:-}" ]; then
        echo "ERROR: POOL_USER is set; a shipped image must not bake a pool worker."
        ${cleanup}exit 1
      fi
      if grep -qa "braiinstest" ${bin}; then
        echo "ERROR: ${name} image contains the test pool worker 'braiinstest'; it must not ship."
        ${cleanup}exit 1
      fi
    '';
}
