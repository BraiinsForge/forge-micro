---
name: flash
description: Flash the firmware of this checkout to a board over a debug probe attached to this machine, read the boot log, and detach so the firmware keeps running. Use when asked to flash, program or load a board, to put the branch on a board on the desk, or to pick one probe when several are plugged in.
argument-hint: <crate> [probe serial]
allowed-tools: Bash, Read
---

Arguments of this run: `$ARGUMENTS`

One path puts firmware on a board: `cargo run --release` from the
directory of the crate, inside the dev shell of its family. The runner
of the crate flashes, resets the board and streams its defmt log. You
do not change the commands below: each is exact because a variation
of it has wedged a probe or left a session that could not be stopped.

`$S` is a directory of your own in the scratchpad.

## The crate, the shell and the probe

| Crate under `firmware/` | Shell | `cargo attach` |
|---|---|---|
| `rp2350`, `rp2040`, `bmm-pico` | `arm` | yes |
| `hashnode`, `forge-axe` | `arm` | no |
| `esp32s3` | `esp` | no |

- **One probe attached:** the runner selects it.
- **Several attached:** write `PROBE_SERIAL=<serial>` in front of
  `NO_COLOR=1` in the command of step 1, and the runner gives it to
  `probe-rs` as `--probe`. An export in a shell call of its own is
  gone by the next call. `probe-rs list` shows the serials.
- **A board with an OTA layout** needs its bootloader once, before
  the first application: "Build and dev loop" in `docs/OTA.md`.

## The loop

1. **Flash**, in the background, with exactly this:

   ```sh
   NO_COLOR=1 setsid env --default-signal=INT \
     nix develop .#<shell> -c bash -c \
     'cd firmware/<crate> && cargo run --release' > $S/flash.out 2>&1 &
   echo $! > $S/flash.sid
   ```

   `env --default-signal=INT` is not optional. A shell starts a
   background job with SIGINT ignored, the runner inherits that and
   bash cannot trap a signal it inherited as ignored, so without it
   the detach of step 3 does nothing. `$!` is the session ID only in
   a shell with no job control, which the Bash tool is: at a terminal
   `setsid` forks, so the block runs there under `bash -c`.
2. **Read the boot log from its file**, not from the live stream. The
   runner names it in `$S/flash.out`:

   ```sh
   log=$(sed -n 's/^probe-rs-runner: logging to //p' $S/flash.out)
   [ -n "$log" ] && grep -E 'boot: firmware |panic|ERROR' "$log"
   ```

   An empty `$log` is a build that still runs, and no failure.

   The file is under `logs/` of the checkout, named by the crate, the
   probe serial when one was given, and the time. An ARM board prints
   `boot: firmware <version>`. `esp32s3` prints no such line: grep for
   `waiting for dhcp` there, and that line stands for the banner in
   the steps below. Poll until the banner shows; a build comes
   first, so allow minutes. A session that is gone with no banner in
   the log is a failed build or flash: `pgrep -s "$(cat $S/flash.sid)"`
   prints nothing then. Report the tail of `flash.out` and stop.
3. **Detach** after the banner, with exactly this:

   ```sh
   pkill -INT -s "$(cat $S/flash.sid)" -x probe-rs-runner
   ```

   The runner forwards the signal to `probe-rs` and both exit; confirm
   with `pgrep -s "$(cat $S/flash.sid)"`, which prints nothing. The
   firmware keeps running.
4. **Report** the crate, the probe, the banner line and the path of
   the log. A flash with no banner is not reported as done.

To leave the log attached, skip step 3 and say so in the report. To
read the log of a board without a flash: `/attach`.

## The rules that bind you

- **SIGINT only.** Never SIGTERM or SIGKILL anything in the flash
  session, and never let a tool timeout do it for you: that is why
  step 1 runs in the background.
- **Never `probe-rs info` twice in a row on one probe.** That wedges a
  CMSIS-DAP probe, and the recovery is a hand replug. Do not run it at
  all: `probe-rs list` answers what a flash needs.
- **One session per probe.** `pgrep -a -x probe-rs` shows the probes
  this machine already drives. A flash that reports its probe busy is
  another session's board: stop, do not retry.
- **A silent run is a wedged probe, not a success.** No defmt output
  while the board runs on: "A wedged probe" in `docs/DEBUGGING.md`.
  Report it. Do not try to fix it.
- **From the crate directory.** A build from the workspace root
  selects the wrong target and fails.
