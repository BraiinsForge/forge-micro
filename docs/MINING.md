# ubos-mining backend (BM1370 hashboard)

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

`firmware/hashnode` drives a 4-chip BM1370 hashboard through the
workspace-shared `ubos/ubos-mining/` crate. This page covers how the
board wires the driver up.

## Topology

```
+----------------------+    UART1 (BM1370 serial, GPIO4/5)     +--------------+
| firmware/hashnode    |<------------------------------------->| 4-chip       |
|                      |    I2C1 (SIC45x PSU + sensors)        | BM1370       |
| chain_task  (core1) |<------------------------------------->| hashboard    |
| miner_task   (core0) |    GPIO32 (hashboard reset)           |              |
| psu_task             |<------------------------------------->|              |
+----------------------+    GPIO30 (SIC_EN rail gate)          +--------------+
```

The same backend code (the `ubos-mining` and `ubos-psu` crates) runs on the
`host-runner` against a Linux tty and `/dev/i2c-N`, which is how the
driver is exercised without a hashboard on the bench.

## Long-running tasks

`firmware/hashnode/src/mining.rs` spawns two tasks;
`firmware/hashnode/src/psu.rs` adds one more:

| Task | Owner | Role |
|------|-------|------|
| `chain_task` | `mining.rs` | Runs one `Chain`, which the board builds over one entry of its static `mining::CHAINS` array of `chain::Handle`. One task per hashboard chain: command dispatch, the reset pin, parser, in-flight work registry, and baud-rate switch. Pinned to Core 1 so embassy-net on Core 0 stays responsive. |
| `miner_task` | `mining.rs` | Drives `Miner::<T, _, CHAINS>::new(subsystems, MACHINE, chains, platform, mining).run(subsystems.config)` against the tuner `MinerConfig::tuning` selects from the firmware's tuner set `T`. Bring-up / teardown state machine: reset assert, wait until the scheduler would dispatch work, PSU up, reset release, per-chain enumeration, per-chain safe-boot configuration, start work, apply tuner plans, PSU off. |
| `psu_task` | `psu.rs` | Drives `ubos_psu::PowerSupply::run` with the PSU runner. Carries out the rail commands the other tasks send through the PSU handle, records the voltage each command sets, and reads the supply and publishes what it reads. The rustdoc of `PowerSupply::run` holds the order and the timing. |

The SIC45x rail is gated by the `SIC_EN` GPIO the `BoardPsu` owns, not by
a PMBus register, so there is no separate PSU-heartbeat task; only
`psu_task` drives `SIC_EN`, on the commands `miner_task` sends through
the PSU handle: high during bring-up, and low when mining stops.

`chain_task` and `miner_task` never return under normal operation.
`Miner::run` responds to `Handle::shutdown` with a rail cut.
STOP and SHUTDOWN interrupt the state machine, as the section on it says.
After STOP, the machine waits for the end of the stop or for `Handle::shutdown`.
The rustdoc of `Stopped` says what ends each stop.
The end of the stop restarts bring-up, while SHUTDOWN ends the machine. On
bare metal there is no `Handle::shutdown`, so if either task ever returns the
task idles for 60 s between log lines, keeping the rest of the firmware
(network, metrics, watchdog) alive so logs can be pulled.

## Chip driver and scheduler

The serial actor is generic over the chip driver and the work scheduler,
both injected at spawn:

- `ubos_asic::Bm13xxDriver::new(config::CHIP, config::BOARD.topology())`,
  where `config::CHIP` is `Chip::Bm1370`, supplies the BM13xx frame
  layouts and reset timing for the concrete chip.
- `ubos_mining::scheduler::RatioScheduler` distributes generated work
  across the configured pool slots by a clamped deficit counter;
  `run_pool_weights_watcher` keeps its weights in sync with config.
  A board with a fee slot names `FeeScheduler` instead, which wraps
  it and holds the board's last slot at the fee's share
  (`docs/DEVFEE.md`).
- `config::BOARD` (`&HashboardDescriptor`) carries the chip-neutral
  hashboard facts the actor and tuner need.
- The `defaults` field of `config::BOARD` (`HashboardDefaults`) is what
  the config task builds a new config from.

## Stop/start edges via `ubos-manager`

`ubos_manager::run_manager` is the only caller of `MiningHandle::stop`
and `MiningHandle::start`. The crate docs of `ubos-manager` hold the
stop contract: the messages, the reason that each message asserts, and
the edges that stop and start mining.

`ubos-thermal` sends no message to the manager. `ubos-mining` stops by
itself on the dangerous temperature flag of `ubos-thermal`, and on its
missing PID temperature flag. The manager cannot start a machine that
one of these stops holds. See "The overheat stop" and "The missing
temperature stop" below.

### The pool gate

Pool reachability is not a stop reason. The miner gates itself: at
boot and after every rail cut it holds the chains in reset with the
rail off and publishes `MiningState::WaitingForPool` until the
scheduler would dispatch work. Availability comes from the work cells
of the `AsicSession`, as in `MULTIPOOL_DESIGN.md`: a torn-down
session clears its cell. The miner asks the chain 0 serial actor,
which owns the receivers and the scheduler; the question touches no
chip. It asks the scheduler because only the scheduler knows which
slots it serves: a job in the fee slot alone is not dispatchable, so
it neither starts the miner nor keeps it running. While mining, a run
in which the scheduler would dispatch nothing for `POOL_LOSS_GRACE`
cuts the rail and returns to the wait, so a pool outage shorter than
the grace is only a dispatch gap.

### The overheat stop

`ubos-thermal` is the only owner of the overheat state, which is its
dangerous temperature flag. What sets the flag and what clears it is
the module doc of `ubos/ubos-thermal/src/danger.rs`.
`Handle::is_dangerous()` reads the flag, and
`Handle::subscribe_dangerous()` returns a receiver of it. `ubos-mining`
stops while the flag is set.

The fan follows the rail during the stop, and the flag only while the
rail is on. `ubos-mining` cuts the rail on the flag. `ubos-cooling`
reads the cut from the PSU handle. It then keeps the fan at full
for `RAIL_OFF_HOLD`, and after that it runs the fan at the floor while
the flag is still set. The fan follows the control again when
`ubos-mining` starts to enable the rail. This is a decision: the
flag stays set until the operator acknowledges it, and a board with no
power makes no heat, so the hold carries the heat of the mining away
and the floor is enough for the time the board waits for the operator.

The operator acknowledges the flag with
`POST /api/system/thermal/clear`. The API calls `Handle::acknowledge()`
and then sends `Start` to the manager, so a stop that the operator
holds ends with the overheat stop.

A bare `POST /api/system/start` while the flag is set is refused with
409, because `Start` alone clears only the stop of the operator and
leaves mining stopped.

The web UI reads only the dominant reason. The API reports the flag as
`dangerousTemperature` in front of every reason that the manager
holds. `UserRequest` is reported only when the flag is clear and
nothing else holds the mask. The order of the reasons of the manager
is `PRIORITY` in `ubos/ubos-manager/src/stop.rs`, which
`StopReasons::dominant` walks.

### The missing temperature stop

`ubos-thermal` publishes the missing PID temperature flag. What sets
the flag and what clears it is the module doc of
`ubos/ubos-thermal/src/missing.rs`. The flag is no fault by itself,
and `ubos-mining` decides when it is one. The miner then stops with the
rail off and reports `MiningState::NoTemperature`.

The rustdoc of each crate holds its part of the rules:

| Rule | Item | File |
|------|------|------|
| The wait for the first temperature of a run | `AwaitTemperature` | `ubos/ubos-mining/src/miner/states.rs` |
| The states that stop when the flag becomes set | `MinerState::watches_temperature` | `ubos/ubos-mining/src/miner/machine.rs` |
| What ends the stop | `Stopped` | `ubos/ubos-mining/src/miner/states.rs` |
| The dies that thermal drops on a rail cut | `Handle::forget_chains` | `ubos/ubos-thermal/src/handle.rs` |
| What the fan does without a PID temperature | `NoMeasurement` | `ubos/ubos-cooling/src/machine.rs` |
| What the fan does while the stop holds the rail off | `Hold`, `Idle` | `ubos/ubos-cooling/src/machine.rs` |
| How the fan learns that the rail is off | `Handle::is_rail_cut` | `ubos/ubos-psu/src/supply.rs` |

A board whose chips measure the temperature has no reading while its
rail is off, so its stop does not end by itself. The operator ends it
with `POST /api/system/thermal/clear`. The API calls
`Handle::acknowledge()` and then sends `Start` to the manager. The
manager sends a start to the miner, and the start ends the stop. The
acknowledge does not move the missing flag.

The manager holds no stop reason for this stop. The API reports it as
`temperatureUnreadable` while the miner reports `NoTemperature`, behind
`dangerousTemperature` and in front of every reason of the manager. A
bare `POST /api/system/start` during the stop is refused with 409, as
during the overheat stop.

### The failed chain stop

A chain of the machine fails when the bring-up does not find it
present. An empty connector is a failed chain too, because it answers
with zero chips as a dead hashboard does.

`ubos-mining` then cuts the rail, stops, and reports
`MiningState::ChainFailed`. It records the event `chain_failed` for
each failed chain. The `ChainFailure` in the snapshot of the chain
holds the cause.

The rustdoc of `ubos-mining` holds the rules, in `ubos/ubos-mining/src/`:

| Rule | Item | File |
|------|------|------|
| Which chain is a failed chain | `chain::Handle::has_failed` | `chain/handle.rs` |
| What the miner does after a bring-up | `BringUp` | `miner/states.rs` |
| What the miner does when the config changes during a run | `Step` | `miner/states.rs` |
| What ends the stop | `Stopped::while_chain_failed` | `miner/states.rs` |

The stop does not end by itself. A start from the manager ends it,
and the miner then starts a new bring-up. The manager sends that start
for `POST /api/system/start` from the operator. It also sends one when
its last stop reason clears, for example after a firmware update that
did not complete. The manager holds no stop reason for this stop. The
API reports it as `chainFailed`, behind `dangerousTemperature` and in
front of `UserRequest`. Each other reason of the manager is reported in
front of it, because a start does not end that reason.

The stop reads only the result of the bring-up. A serial line that
reports its end gets no stop of its own, and that is a decision. The
serial port of a board has no end: a hashboard that fails during a run
becomes silent, and the firmware cannot tell a lost line from a dead
hashboard. A stop for the end of a line would thus run on no board.
The task of the chain still records `ChainFailure::LineLost` in the
snapshot of the chain, and the miner does not read it.

A bring-up that finds no chain is a different case. It keeps the
budget of `BRING_UP_CYCLES` and then parks the machine, so a machine
with one chain behaves the same with the stop and without it.

The config field `miner.allow_failed_chains` turns the stop off for a
chain that the bring-up did not find present. The machine then mines
with the chains that are present. The field is off in a new config and
in a stored config that converts up. The miner reads the field after
each bring-up and at each step of the tuner. It does not read the
field while it is stopped, so a stop that already holds the machine
still needs a start.

The mining command channel carries `Message::Stop` and `Message::Start`.
The active miner ignores redundant Start messages.
After Stop, the miner waits for Start or `Handle::shutdown`, and for the
dangerous temperature flag to clear if it is set.
A Start queued after Stop remains available to that wait.

Frequency, voltage, and algorithm edits do not travel the command channel.
`Miner::run` subscribes to the configuration handle that it receives.
The miner reads the latest frequency and voltage target before each policy step.
These edits do not restart mining or interrupt initialization.
The rustdoc of `StartWork` and of `Step` says when an algorithm change takes effect.
Other configuration changes do not restart mining.

## Mining state machine

One `Miner` owns the PSU rail and every chain of the machine.
`Miner::run` is a state machine on the `transitions` crate, and each state is a type.

The rustdoc of `ubos-mining` holds the rules of the machine.
Each rule is on the item that implements it.
The files are in `ubos/ubos-mining/src/`:

| Rule | Item | File |
|------|------|------|
| The order of the states | `MinerState` | `miner/machine.rs` |
| The work of one state and the states that follow it | The type of the state and its `successors!` list | `miner/states.rs` |
| How SHUTDOWN and STOP interrupt a state | `Miner::race` | `miner/machine.rs` |
| The grace that an interrupted plan gets | `INTERRUPT_TIMEOUT` | `miner/machine.rs` |
| The transitions that cut the rail | `MinerState::powers_rail` and `MinerState::cuts_rail_on_entry` | `miner/machine.rs` |
| The lifecycle status that the API reads | `MinerState::mining_state` | `miner/machine.rs` |
| What ends a stop | `Stopped` | `miner/states.rs` |
| The stop for a failed chain | `BringUp` and `Step` | `miner/states.rs` |
| The budget of failed plans | `PLAN_FAILURE_BUDGET` | `miner/states.rs` |
| The budget of bring-up cycles that find no chain | `BRING_UP_CYCLES` | `miner.rs` |
| The loss of the pool | `PoolWatch` | `miner/pool.rs` |
| The wait for the first temperature of a run | `AwaitTemperature` | `miner/states.rs` |
| The states that stop when the temperature is lost | `MinerState::watches_temperature` | `miner/machine.rs` |

### Policy and hardware boundary

`ubos-tuner` defines the shared `Tuner`, `Readings`, and `Plan` types.
The fixed and power policies stay in `ubos-mining::tuner::fixed` and `ubos-mining::tuner::power_ramp`.
Each returns commands and a delay without hardware access or asynchronous waits.
An empty plan leaves the operating point unchanged and schedules another step.
It does not signal completion to the mining loop.

Each serial actor records its chain's frequency after a successful command.
The PSU task records the voltage a successful PSU command sets.
The plan executor first lowers frequencies, then changes the rail, then raises frequencies.

The firmware names the tuner set as the `T` of `Miner` and the third argument of `miner_task!`.
The miniminer boards and the host runner name `Tuners`, which serves both the fixed and the power-ramp policy.
The hashnode and the Forge Axe name `FixedTuner` alone: nobody has measured what they may draw, so they offer no power target.
The loop drives all connectors through `MachineTuner<CHAINS>`.
Each present chain supplies its frequency, chip count, hottest temperature, and smoothed hashrate.
Absent and faulted connectors have `None` entries in `Readings::chains`.
The miner also supplies the PSU snapshot, the last confirmed voltage command, and the configured dangerous die temperature.
`Readings::voltage` comes directly from the PSU record.
Telemetry can lag or show voltage droop.

What the platform reports beyond `Readings` arrives as the set's `PlatformReadings`.
The firmware passes the function that reads them as the fourth argument of `miner_task!`.
The miner calls it once per step and passes the result to the tuner, which reads nothing itself.
Both shared policies take `()`, and the three-argument form of the macro supplies it.

The set lists the tuners it offers in `MachineTuner::TUNERS`: each one's name, the `Tuning` variant it reads, and whether a power tuner reads the efficiency.
The firmware passes the list to `MachineDescriptor::bounds`, so the config accepts only a tuning one of these tuners reads, and the mining form shows only these tuners and the fields they read.
The machine states the other ranges: the PSU descriptor holds the input-power range a power target may ask for, and the voltage range runs from the lowest output of the PSU to the rail ceiling of the hashboard.
The frequency range is the chip's own.
A new config starts on the `DefaultTuning` the firmware passes to `HashboardDescriptor::mining_info`.
At boot, a stored tuning outside the accepted ranges is clamped into them, and one that no listed tuner reads is replaced by the default tuning; the rest of the stored config is kept.

## Chain presence

A machine can have more hashboard connectors than boards, so enumeration
is a question for each chain. `Miner` resets and enumerates every chain at
the same time, each over its own UART. It records the result in the
`ChainStats` of that chain as a `ChainPresence`.

The rustdoc of `ubos-mining` holds the rules, in `ubos/ubos-mining/src/`:

| Rule | Item | File |
|------|------|------|
| What each presence means | `ChainPresence` | `stats/presence.rs` |
| The retry budget and what the miner does with each answer | `transition` and `ENUMERATE_ATTEMPTS` | `chain/presence.rs` |
| What one bring-up attempt does | `chain::Handle::bring_up` | `chain/handle.rs` |
| The wait between two attempts | `RETRY_SETTLE` | `chain/handle.rs` |

Only a bring-up where no chain becomes present cuts the rail and starts
another cycle. One absent or faulted chain stops the machine, unless
the config allows a failed chain. See "The failed chain stop".

The temperature read is part of the budget because the first die of a
chain is what starts that chain in the thermal task, which reads no
presence and knows a chain from its dies alone. A failed bring-up step
keeps the rule that a chain the tuner sees has one reading of its own
behind it. How the task measures the silence of a chain and when it
forgets a chain is the module doc of
`ubos/ubos-thermal/src/chain.rs`.

A stop depends on the dies too. A rail cut ends the dies of every
chain, so a board whose chips are its thermometer becomes silent when
it stops. That silence is no fault, because a stopped board has
nothing powered. `ubos-mining` therefore reads the missing readings
as a fault only in `StartWork`, `Step` and `Settle`, after
`AwaitTemperature` saw a reading. The stop that follows ends the
readings of such a board, so it does not end by itself. See "The
missing temperature stop".

### Tolerance ends at bring-up

The config field `miner.allow_failed_chains` lets the machine mine
without a chain that the bring-up did not find present. That tolerance
is a property of enumeration and of nothing after it. A
chain is written as `Present`, `Absent` or `Faulted` only by the
bring-up loop and by the rail cut, so once the machine is mining there
is no path that moves a chain out of the ramp. Two runtime faults
therefore take the whole machine down, with the field on or off:

- **A chain that reported a die and goes silent.** The thermal task
  takes no dies while such a chain is silent for its budget. The chip
  filter then becomes empty. If the cooling PID follows the chips,
  thermal sets the missing PID temperature flag, and `ubos-mining`
  cuts the rail and stops. The other chains hash and stop with it,
  because an unread die is the greater risk. A chain that never
  reported a die is not watched.

  The stop stays until the operator clears it. See "The missing
  temperature stop" above.
- **A present chain that refuses a ramp step.** The plan executor
  reports the first error, so the miner cuts the rail and retries the
  whole bring-up. A persistent frequency-command failure therefore
  stops the other chains too.

Giving the miner a way to demote a chain after bring-up is the work
this needs, and it is not done.

The PSU rail is shared, but each chain has its own frequency record and plan entry.
Both policies move all present chains toward one frequency.
The fastest chain limits the shared voltage along the `V^2 * f` curve.
The executor ignores plan entries for absent and faulted connectors.

## I2C bus sharing

`firmware/hashnode/src/psu.rs` builds `BoardPsu` over an `I2cDevice`
carved from the shared I2C1 bus and owns the `SIC_EN` (GPIO30) pin. The
I2C1 bus mutex (`Bus`) is owned by `main`, so the temperature sensors
take an additional `I2cDevice` handle from the same mutex. A
`NoopRawMutex` is enough because every I2C consumer (PSU, temperature)
runs on the Core 0 executor; `chain_task` runs on Core 1 but never
touches I2C. If a future I2C consumer moves to Core 1, bump it to
`CriticalSectionRawMutex`.

## UART baud-rate switching

The BM1370 boots at one baud rate and the host bumps it after init. Each
`Chain` owns one full-duplex instance, and the board wraps its `BufferedUart` as one
`MinerUart` implementing `serial_baudrate::BaudRate`. The wrapper
delegates to embassy-rp's `BufferedUart::set_baudrate` rather than
poking divisor registers directly; that path runs the full PL011
reconfigure dance (disable, 15-baud settle, restore) a bare register
write would skip. A zero baud rate is rejected once in the actor, since
the setter divides by the rate and would otherwise panic.

## Multiple chains and the core-1 park

A board owns a static array of `chain::Handle`, one for each hashboard
chain. `chain::Handle::table()` builds the array, and it gives each handle
the index of its chain and the chain count of the board. Sibling chains
split the version mask by these two values, so they never hash identical
headers. Each handle holds the `ChainStats` of its chain.

The board builds one `Chain` for each handle with `Chain::new`, and
`chain_task` owns it. The `Chain` holds the UART, the reset pin, the chip
driver, the scheduler and the work in flight. It tracks and publishes the hashrate,
the share count and the desync bytes of its chain. It receives the `Park`
of the board in `run`, and it joins that park while it runs.

The miner holds the handle of each chain and commands the reset pin
through it. The `Reset` state and the rail cut wait
`ENTER_RESET_TIMEOUT` for each chain to enter reset and then go on,
because a chain whose task is parked, busy or ended answers late or
never. The rail cut is the safety path, so it then drops the rail.

A consumer outside the miner reads the chains as a snapshot, through
`Handle::chains`. `GET /api/info` carries a `chains` array with one entry
for each chain, so a single-chain board reports one entry and never a
phantom chain. The Hashboards card of the dashboard renders this array.

A flash write that needs exclusive access to the chip UARTs calls
`request` on the board's `Park` and waits for `is_parked`, which is
`true` only once every live chain's actor has parked. Each actor's park
loop yields to the embassy executor on every iteration instead of
busy-spinning, so on a board with more than one chain pinned to the same
core, every actor gets a turn to reach its own park point.

## Logging facade

`ubos-mining`, `ubos-psu`, and `ubos-logging` use `ubos_logging::{info, warn,
error}` rather than `defmt::*!` or `log::*!` directly. The
`ubos-logging` macro facade expands to defmt under firmware feature
flags and to `log` under the host build. The same source compiles for
both targets and the host build installs `env_logger`.

## Fan PWM and tachometers

Code: `firmware/hashnode/src/fan.rs` for the board, and
`ubos/ubos-rp/src/pio_tach.rs` for the tachometer program that the RP
boards share.

Three PWM channels drive the fan headers at 25 kHz, the rate that the
Intel 4-wire fan specification gives. `PWM_SLICE5` channel A is GPIO10
and channel B is GPIO11. `PWM_SLICE9` channel B is GPIO43 on the
`FAN_CONTROL` header. Every channel runs the same duty, so all fans track
together.

An inverter sits between the RP2350 pad and the fan, so `set_pwm` inverts
the commanded duty. A higher requested percent drives a lower GPIO duty.
A duty and RPM sweep on hardware confirmed this.

Five connectors have a tachometer: GPIO24, GPIO25, GPIO23, GPIO38 and
GPIO44. None of these is a channel B of a PWM slice, so the slice edge
counter cannot count them. Each tach drives one PIO state machine, and
the state machine measures the period between two pulses in hardware.

A PIO block sees one window of 32 GPIOs. GPIO38 and GPIO44 sit above
GPIO31, so the tachs split across the two blocks. `PIO0` takes GPIO23,
GPIO24 and GPIO25, and `PIO1` takes GPIO38 and GPIO44. embassy-rp does
not apply the window offset to the `jmp pin` of a state machine, so the
driver corrects that register for `PIO1` by hand. Otherwise the program
on `PIO1` never sees an edge.

The tach RC network charges through a 4.7 kΩ pull-up, so the signal
rises slowly through the input threshold and chatters. The PIO program
accepts an edge only after the line stays high for 31 consecutive
samples, about 31 µs. That window is longer than a chatter pulse and
much shorter than half a real tach period.

The pulses per revolution belong to the board, and the shared module
takes them as a parameter. The hashnode fans give two pulses per
revolution, so `RPM = 60 × pio_hz / (ticks × cycles_per_tick × 2)`.
`BoardTach` drains the latest period for each fan on every control tick
and publishes one labelled `fan_rpm` series per connector. An
empty connector reads 0 rpm.

## Temperature sensors

Code: `firmware/hashnode/src/main.rs` binds
`ubos_temperature::SensorArray` to the board's I2C1 bus from the
`ubos_machine::HASHNODE` sensor table.

The hashboard carries a TMP461 sensor and two TMP102 sensors on the
shared I2C1 bus. The TMP461 remote channel reads the ASIC die. The
TMP461 local channel and the two TMP102 sensors read the hashboard.
The overheat stop judges each kind of reading against its own threshold:
a die reading against `dangerous_chip_temp`, and a hashboard reading
against `dangerous_hashboard_temp`. A limit
that the operator turned off is `null` in the config, and it judges
nothing. See "The overheat stop". `BFMX4_HASHBOARD` in `ubos-machine` gives the
factory value of both thresholds.

## Host parity

`host-runner` activates the same backend against a Linux tty (chip
serial) and `/dev/i2c-N` (PSU) via `UBOS_I2C_BUS`. Without the env var
the runner skips the spawn so the rest of the tasks (network, stratum,
metrics, HTTP) still come up when no hashboard is wired in.
