# Architecture

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

This file holds the cross-crate law: the design principles and the
rules for how modules talk. It names no module API and no wire table.
Each crate's `//!` docs carry its own surface, `ubos-manager`'s docs
carry the stop contract, and `docs/STRUCTURE.md` carries the crate
map and the dependency direction.

## Design principles

1. **Tree-shaped ownership.** All long-lived module state lives under
   a single root constructed in `main.rs`. Sub-tasks borrow `'static`
   handles. No `Arc<Mutex<…>>` cycles between siblings.
2. **One writer per piece of state.** Multiple readers are fine. When
   two modules want to write the same thing, one owns it and the other
   sends commands.
3. **Three communication primitives.** `Watch<T>` for latest-wins
   broadcast, `Channel<T>` for queued events with one consumer, and
   `Signal<T>` for edge-triggered single-shot. Atomics are an
   implementation detail of `Watch` for `Copy` scalars. Do not expose
   an atomic across a crate boundary. Only the consumer of a `Channel`
   takes an entry from it, so a sender cannot drop the oldest entry of
   a full one, and no task can remove an entry by number. A queue that
   needs either is a plain type under a mutex, which is a blocking
   one while each operation on the queue is short. Such a queue is no
   fourth primitive: it is a private field of the state of one
   subsystem, and a task reaches it only through the handle or the
   runner of that subsystem.
4. **Handles, not statics.** Tasks must not talk to each other through
   ad hoc global statics. A handle is the one way that a task talks to a
   task of another crate, and it isolates the API of that crate.
   - **Scope.** A handle is for the communication between tasks and for
     nothing else. If another way is simpler, use that way. State that
     several tasks share and that has no task of its own, such as the
     core-1 park, is a plain type with private fields. The firmware owns
     it as a `static` in `main.rs` and passes a `&'static` reference at
     spawn time. Data that the boot writes once, before it shares the
     data, and that no task changes after that, such as the hardware
     identity, is a plain type with public fields. It is passed in the
     same way. `ubos-events` and `ubos-metrics` are logging, as `defmt`
     is, and helper libraries such as `ubos-auth` and `ubos-core` have no
     task, so these crates keep their global access.
   - **Shape.** Each subsystem that runs a task exposes one `…Handle`.
     The module owns its state in private statics. The handle holds no
     state, so it is a `Copy` token, and its methods are the API of the
     module. The config handle alone holds a value, a `&'static`
     reference to the mining info of the board, which no task changes.
     Consumers take the concrete handle, not a trait. Nothing outside
     the module reads or writes a static.
   - **Runner.** `Handle::take` returns the handle and a `Runner`. The
     runner is the right to run the task of the subsystem. It is not
     `Copy`, and the task function borrows it or takes it by value, so a
     firmware that gives it to one task cannot give it to a second. What
     only the task does is a method of the runner. The net state has
     several writers, so it returns a `Copy` `Publisher` for the writes,
     and the readers keep the `Handle`. The pool counters have no
     runner: the session tasks of the crate count in them directly, and
     the handle serves the readers. The sampling task of
     `ubos-temperature` has no state to read, so `take` of that crate
     returns a `Runner` alone.
   - **Where a handle is made.** A firmware takes each handle once at
     the start of `main`. It takes the handles of this repository
     through `Handles::take` of `ubos-firmware`, which takes the
     mining info of the board for the config handle to hold. It
     passes copies of the handles to the tasks that use them and gives
     each runner to its task. A task that reports on every subsystem,
     as a listener does, takes the whole set. `take` is the only constructor, and a
     second `take` panics where it runs. A take on a path that the boot
     does not reach panics when that path first runs. A `main` reads each
     handle of this repository as a field of the set, so a handle has
     one name from the take to the task. `Handles::take` cannot name a
     crate outside this repository. A subsystem of such a crate has a
     `Handle::take` of its own, which returns the handle and the runner
     as the rule above says, and the firmware calls it once in `main`.
   - **The PSU.** Its task is generic over the board's driver, which
     the handle is not, so the handle and the runner follow the same
     rule as the others.
   - **Tests.** A test takes the handles as a firmware does. A process
     can take a handle once, so each test that takes one runs in a forked
     process through `rusty-fork`. A test that only reads a handle may
     share the one copy that it took through a `OnceLock`. The cost of
     the fork is accepted, because a constructor that exists for tests
     would be a second way to make a handle.
5. **Pure core, thin shell.** Module decision logic lives in pure
   functions. The embassy task is an I/O wrapper.
6. **Glue lives in one place.** Subsystems do not know each other
   exist. They receive handles for whatever they need.
7. **Snapshots at boundaries, mutation inside.** Pass `Config`
   snapshots. Do not share a `Mutex<Config>`.
8. **Safety is separate from control.** The thermal safety trip is
   not the same module as the fan control loop.
9. **Typed units at module APIs.** `Frequency`, `Voltage`, `Power`,
   `Current`, `Efficiency`, `FanPwm`, `FanRpm`, `Temperature`,
   `ThermalConductance`, `Shares`, `Hashes`, `Difficulty`, and
   `Hashrate` are newtypes in `ubos-core`.
   `Ratio` is the one exception. It lives in `ubos-metrics`, because
   only a metric states a ratio.
10. **Uniform module template.** Every subsystem that runs a task
    follows the same skeleton: private `STATE_WATCH` and
    `COMMAND_CHANNEL` statics, a public `Command` enum with domain
    variants, a public `State` snapshot, a `Copy` handle, a runner, and
    one `run` task. The handle is the API. The statics are not. The
    commands of the PSU are the methods of its handle over a private
    `Command` enum. Cooling takes no command: it reads from the handle
    of the PSU whether the rail is cut and the power of the board, and from
    the handle of thermal the ambient temperature. A subsystem whose one
    command is a setting that replaces the last takes it through a method
    of its handle over a private `Watch`, and it has no `State` when no
    task reads one. `ubos-display` is no subsystem of this template: it
    has no state and takes no command, and its task draws on the panel
    of the board what the handles of the other subsystems say. Thermal
    takes readings where another module takes commands. Every producer submits each reading
    through the handle of thermal when it measures it: a source of
    `ubos-temperature`, and the actor of a chain for the die of a chip,
    and the PSU task for the sensor of a supply. All of them go to one
    private input channel, and no producer waits on it. Thermal takes a
    reading when it arrives and publishes on a timer of its own.
    `ubos-temperature` is no subsystem of this template: it has no state
    and takes no command, and its task samples the sensors of the board.
    It depends on `ubos-thermal`, and `ubos-thermal` reads no sensor. Its state is one private watch for each filtered
    temperature, one for the dangerous flag and one for the missing
    control temperature flag. The coolest, the mean and the hottest die
    of each chain are a private table of atomics and no
    watch, because no task waits for it: the thermal task writes the
    table, and the API and the tuner read it through the handle. The
    dies of each chain and the sensors of each hashboard are a peak
    that the thermal task owns: it folds each reading into the peak of
    its chain or its hashboard, and takes the coolest, the mean and the
    hottest of each on each tick. It holds that fold for three ticks,
    and it has two low-passes: one on the ambient temperature, and one
    on the hottest reading of the kind that the fan control follows. No
    other task reads the peak. The
    handle takes two commands, each through a private `Signal`: the
    acknowledge of the dangerous temperature flag, and the word of the
    miner that the rail is cut, which drops the dies of every chain.
    Mining keeps a second private watch beside `STATE_WATCH`. It
    carries the snapshot of the chains, which the
    API and the display read through the handle. The actor of each
    chain sends the entry of its chain when it starts, when it resets
    the chain, when it confirms a frequency, at each publish interval,
    when it parks and when it stops. The miner sends the entries of
    all chains once when it is built, and the entry of a chain when the
    presence of that chain changes. A third private watch carries the wall power
    that a power tuner plans for. The miner alone sends it, at each
    step under a power tuning and when it cuts the rail, and the API
    reads it through the handle.
11. **One consumer per channel.** Exactly one task, `run`, drains each
    module's `COMMAND_CHANNEL` and owns that module's policy. Slow
    work delegates inside the module via a sibling `Signal` or worker
    future, never via a second public channel.
12. **Domain messages, not bit-manipulation.** Senders construct facts
    or intent, for example `OtaBegin` or `Stop`. The
    receiving module interprets. No public `Assert(Reason)` or
    `Clear(Reason)` scaffolding crosses a crate boundary.
13. **Concern separation is by module.** Configuration is a
    `ubos-config` concern, stop aggregation a `ubos-manager` concern,
    tuning a `ubos-mining` concern over the tuner trait in `ubos-tuner`.
    Control flows one way: config does not import the manager, and the
    manager does not import config.
14. **Ack is opt-in.** A fire-and-forget handle method queues a
    command and returns `()`. A handle method that must return a
    `Result` carries an internal `Signal<Result>` and a serialising
    `Mutex<()>`, with one call in flight per handle. Where a caller can
    be dropped while it waits, as the miner's PSU commands can, the
    command and its reply carry a sequence number, so the next caller
    discards a reply that answers the dropped one.

## Communication rules

All traffic between the tasks of different modules flows through
`…Handle` methods. The set of edges is the sum of the handle surfaces,
so the crate docs are the contract: a module that a handle does not
connect does not talk. One other edge exists: a shared type that the
firmware owns under principle 4. Its crate docs name every task that
holds it.

- **One writer per `STATE_WATCH`** — the module's own `run` task.
- **Only the manager writes `stop`/`start`.** Every other producer
  influences mining by sending a `Message` into the manager. The two
  temperature flags of `ubos-thermal` are the exception: `ubos-mining`
  reads the dangerous flag and the missing control temperature flag itself,
  as "The overheat stop" in `MINING.md` and "The missing temperature
  stop" in the rustdoc of `ubos_mining::miner` say. The message vocabulary is in
  `ubos-manager/src/message.rs`.
- **The API talks only to handles.** No handler reads another crate's
  atomics or statics.
- **The metrics push channel is the one sanctioned shared static.**
  Any layer can push into it through `Metric::push` or
  `Metric::try_push`, and there is
  exactly one consumer. The board declares the static, because the board
  states its depth, and only the store of `ubos-metrics` reaches it. The count of pushes that a full channel drops belongs
  to the channel. Only `ubos_metrics::metrics::dropped` reads it. A
  build without the `metrics` feature has no channel, and a push returns
  at once.
- **The event ring wakes the tasks that follow it.** `ubos_events::record`
  wakes each task that waits in `ubos_events::Reader::wait`. The wake
  carries no data. The task reads the records from the ring, which is
  logging under principle 4, so the task needs no handle. This is the
  one wake that crosses crates with no handle. The crate docs of
  `ubos-events` state how many tasks can wait and name each task that
  does.
- **`StopReasons` records intent; `MiningState` records lifecycle status.**
  The manager publishes the stop mask before the miner completes a stop.
  OTA sends `OtaBegin` to the manager and then waits for `Stopped`,
  `NoTemperature` or `ChainFailed` through
  `ubos_mining::Handle::wait_stopped`.
  The OTA engine separately parks all serial workers before flash writes.
- **Hardware settings stay with their owners.** Chain statistics expose
  each serial actor's confirmed frequency. The PSU exposes the shared
  rail setpoint. The miner does not copy these into lifecycle status.

## Reload and restart

Tasks observe configuration changes through `ConfigHandle` subscriptions.
Most tasks apply changes without a teardown.
The miner applies target edits within `miner.tuning` at the next policy step.
A change between `Fixed` and `Power` during initialization takes effect when work starts.
The same change during mining restarts mining after the current plan completes.

Stratum owns a TCP connection to a specific pool.
Its outer loop selects on a restart signal from `ubos-config`, drops the inner future,
and restarts with the new configuration snapshot.
