---
name: attach
description: Stream the defmt log of a board that is already running, over a debug probe attached to this machine, without flashing or resetting it, then detach. Use when asked to attach to a board, to read or watch its log, or to see what a running board prints.
argument-hint: <crate> [probe serial]
allowed-tools: Bash, Read
---

Arguments of this run: `$ARGUMENTS`

`cargo attach` connects to a running board and streams its defmt log.
It does not flash and it does not reset, so the log starts where the
board is now: the boot banner is not in it. `/flash` holds the probe
selection and the rules of a probe session, and they bind here too.

`$S` is a directory of your own in the scratchpad.

## Which crates

The alias is in the `.cargo/config.toml` of the crates whose runner is
`probe-rs-board-run`: `rp2350`, `rp2040` and `bmm-pico`. The other
crates have a runner that only flashes, so their log comes from the
flash session of `/flash`, left attached.

## The ELF must be the one on the board

defmt sends indexes, and the ELF turns them into text. `cargo attach`
builds the crate first and decodes with that build, so:

- **Same source and profile as the flash:** a board flashed with
  `cargo run --release` is attached with `cargo attach --release`,
  from the same commit.
- **Another firmware on the board:** write `PROBE_RS_ELF=<path>` in
  front of `NO_COLOR=1` in the command of step 1, with the ELF of that
  firmware. An export in a shell call of its own is gone by the next
  call. The path is absolute, because the runner starts in the
  directory of the crate. The build still runs and is not used.

Text that reads as garbage, or a decoder error at once, is a wrong
ELF, not a fault of the board.

## The loop

1. **Attach**, in the background, with exactly this:

   ```sh
   NO_COLOR=1 setsid env --default-signal=INT \
     nix develop .#arm -c bash -c \
     'cd firmware/<crate> && cargo attach --release' > $S/attach.out 2>&1 &
   echo $! > $S/attach.sid
   ```

2. **Read the log from its file**, which the runner names:

   ```sh
   log=$(sed -n 's/^probe-rs-runner: logging to //p' $S/attach.out)
   [ -n "$log" ] && tail -n 40 "$log"
   ```

   An empty `$log` is a build that still runs, and no failure. A
   session that is gone before you detach it is a failed build or
   attach: `pgrep -s "$(cat $S/attach.sid)"` prints nothing then.
   Report the tail of `attach.out` and stop.

   A quiet board prints nothing for a while. Wait for the line you
   came for, with a limit that you state in the report.
3. **Detach**, with exactly this, and confirm that the session is
   gone as `/flash` does:

   ```sh
   pkill -INT -s "$(cat $S/attach.sid)" -x probe-rs-runner
   ```

4. **Report** what the log showed and the path of the file.

## The rules that bind you

- **SIGINT only**, and the session runs in the background, for the
  reasons `/flash` gives.
- **One session per probe.** A board with a flash session still
  attached already has its log in a file: read that file, and do not
  attach a second time.
- **An attach is not a measurement.** A log that streams costs the
  board time. Detach before you read a rate or a timing from its API.
