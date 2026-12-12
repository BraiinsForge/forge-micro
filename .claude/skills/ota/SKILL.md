---
name: ota
description: Update the firmware of a running board over the network — build the image of this checkout with the version of its tree, send it sector by sector to the OTA endpoint of the board, and prove from the board that the new image runs and confirmed itself. Use when asked to OTA, update or upgrade a board over the network or without a probe.
argument-hint: <ip> [crate]
allowed-tools: Bash, Read
---

Arguments of this run: `$ARGUMENTS`

An OTA update replaces the firmware of a board and restarts it. The
contract is `docs/OTA.md`: the layout of the flash, the swap, the
rollback and what survives an update. `upload.sh`, next to this file,
is the only sanctioned sender.

**This changes the board.** If the new image does not come back, the
recovery is a probe flash with `/flash`. A board with no probe in
reach gets an update only when the user named it for one.

`$S` is a directory of your own in the scratchpad. A shell call keeps
no function of the call before it, so each call that uses `api` starts
with this line:

```sh
api() { curl -sS --fail-with-body --max-time 10 -u "${OTA_CREDENTIALS:-root:root}" "http://<ip>/api/$1" && echo; }
```

## Which boards

`api info | jq .ota` must be an object. A board where it is `null`
has no OTA. The route below is proven on the `rp2350` crate, whose
slot is `ACTIVE`. Say so in the report when the board is another one.

## The loop

1. **Read the state before.**

   ```sh
   api info > $S/info-before.json
   api config > $S/config-before.json
   jq '.ota' $S/info-before.json
   ```

   `.ota.phase` must be `"idle"` or `"error"`. An upload that failed
   leaves `"error"`, and the next upload clears it. Note `.build`,
   which is the version that runs, and `.ota.maxImageBytes`.
2. **Build the image** of this checkout. Its version holds the time
   of the stamp, so each run gives a version that no board runs, and
   the proof is a text that changed:

   ```sh
   nix run --option allow-unsafe-native-code-during-evaluation true \
     .#<crate>-image
   ```

   The app writes `build/<brand>-<crate>-<version>.bin` and prints its
   path. `<version>` is what the board reports as `build` after the
   update: "Build and dev loop" in `docs/OTA.md` gives its form. A
   package that `nix build` makes reports `unstamped`, so it proves
   nothing. The file must be under `maxImageBytes`.
3. **Send it.**

   ```sh
   .claude/skills/ota/upload.sh <ip> build/<file>.bin
   ```

   The script sends one 4 KiB sector for each request and waits for
   each ack. `rp2350` took 567 KB in 18 s. The board restarts at once
   after the last sector, so the last answer is usually lost and the
   script says so. That is not a failure.

   The script does not send a sector twice. A run that fails before
   the last sector is run again from the start, with no wait: the
   board can still show `"uploading"` for up to 60 s, and the first
   sector replaces that session.
4. **Prove it from the board.** Each `.ota` value is of `api info`:
   the `ota` object of `api system/info` has no phase, no error and
   no reset reason.

   | Proof | Where | When |
   |---|---|---|
   | mining stopped for the upload | `api system/events/catalog` gives the `code` of the entry whose `fmt` is `Mining stopped: OTA update`, and `api system/events` holds a `warn` record with that `code` | after the restart, on a board that keeps its events over a warm reset. On another board the row is not read |
   | the board restarted | `api system/info`: the uptime starts again from 0 | within 20 s of the last sector |
   | the new image runs | `.build` is `<version>` of the file name | after the restart |
   | the image confirmed itself | `.ota.phase` `"idle"`, `.ota.lastError` 0, `.ota.resetReason` `"clean"`, with `.build` still the new version | more than 8 s after the restart, because each value is the same on an image that is swapped back later |
   | the old image is kept | `.ota.hasPreviousImage` true | after the restart |
   | the config survived | `api config` equals `$S/config-before.json` | after the restart |

5. **Report** the version before and after, the build id, and each
   row of the table with the value that backs it. A row you did not
   read is not reported as held.

## When the board does not come back

If the board does not answer 60 s after the last sector, it did not
come back. Do not send the image again. Attach its log with `/attach`,
save what it shows, and recover with `/flash`.

The image on the board is not a cargo build, so `/attach` needs its
ELF. Run `.#<crate>-elf` with the command of step 2, which writes
the `.elf` file into `build/` beside the image. Give that file to
`/attach` as `PROBE_RS_ELF`. A log that is still garbage means that
the old image runs.

An image that starts and does not confirm itself within 8 s is swapped
back by the bootloader. The board then runs the old version again, and
`.ota.resetReason` is `"watchdogTimeout"`. Report that as a failed
update, with the log.

## The rules that bind you

- **Only the sector route.** `upload.sh` has no call for the
  one-request route, `POST /api/system/OTA`, and you compose none. On
  `rp2350` it took the board off the network 11 s into the upload,
  twice. The sector route is the one the web UI uses.
- **One update at a time**, and never while `.ota.phase` is
  `"uploading"` or `"rebooting"`. The one exception is the rerun of
  step 3, over the session that your own failed run left.
- **A board is not downgraded by accident.** The image is of this
  checkout unless the user asked for another one.
- **The result comes from the board**, not from the exit code of the
  script.
