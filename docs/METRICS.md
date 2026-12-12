# Metrics

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

Each firmware built with the `metrics` feature exposes a Prometheus
text endpoint on `http://<board-ip>:<Prometheus::PORT>/`. A Prometheus
server scrapes it on an interval.

## Endpoint model

Code: `ubos/ubos-metrics/src/metrics.rs`, `ubos/ubos-metrics/src/store.rs`,
`ubos/ubos-metrics/src/render.rs`, `ubos/ubos-metrics/src/value.rs`,
`ubos/ubos-prometheus/src/lib.rs`.

Any async context pushes a `Metric` value into the channel of the board with
`Metric::push`, which waits while the channel is full, or
`Metric::try_push`, which drops the sample instead and adds one to the
count that `ubos_metrics::metrics::dropped` reads. The count is 0 in a
build without the `metrics` feature. The value of a
`Metric` is a typed unit from `ubos_core::units`, a
`ubos_metrics::value::Ratio`, a flag or a count. See "Units" below. A
push site builds the `Metric` with the `metric!` macro. See "Names"
below.

The kind of the metric selects the call:

- A sample uses `Metric::try_push`. A task that pushes a sample never
  waits for the ingest task. The next push replaces a dropped sample.
- A constant uses `Metric::push`, which waits. A constant never
  expires and no ticker pushes it again, so a dropped constant stays
  lost. A count is the exception. Its next push carries the full count,
  so it can use `Metric::try_push`. A constant that a ticker also sends
  is the second exception, because the next interval sends it again.
- `Metric::try_push` does not yield, so the ingest task cannot run
  during a burst. A loop that pushes more than one series for each
  chain calls `ubos_metrics::metrics::yield_to_ingest` after each chain. A
  publisher that yields can run again before the ingest task, so the
  channel holds up to two chains of each publisher at once.

Each board declares
one `MetricsStatics` with `metrics_statics!`, which holds the channel,
the series map and the response buffer. `serve_all!` sizes it from the
`MAX_METRICS`, `METRICS_RESPONSE_BYTES` and `METRICS_CHANNEL_DEPTH`
constants in the board's `config.rs`. `spawn_metrics_ingest!` installs
the channel, and every push goes to the installed channel. A push
before the install is dropped and counted, so a board installs before
it starts a task that pushes. The `run_ingest` task is the only reader
of the channel and the only writer of the map. It
drains the channel and upserts by name and label set. On each TCP
connection, the scrape service of `ubos-prometheus` asks the store to render.
The store renders every series that has not expired in Prometheus
exposition format 0.0.4, and it reads only the map. The caller gives it
the NTP epoch offset, so the store has no clock of its own.

`ubos-metrics` is a leaf. It has the metric types, the store and the
render. It pushes no series of another module, and it reads no state of
another module. It also calculates no value and holds no state of
another module. The module that owns a state calculates it, holds it and
pushes it. See "State series".

These rules bind every push site:

- The crate that makes a value pushes it, immediately after it makes
  the value.
- No task and no function exists only to export a value of another
  crate.
- `ubos-metrics` exports only its own series, which the table of
  "State series" lists under the store.
- If a value changes too fast for a push on each change, its owner
  pushes it on a ticker. A count of shares is one example.

A publisher pushes a series when its value changes. This is the
preferred way to publish a series. The publisher makes the series a
constant with `Metric::constant`, so the store keeps the last value and
the series does not expire between two changes. See "Expiry".

A publisher uses a ticker only when the value changes too fast for a
push on each change. A count of shares and a count of HTTP requests are
two examples. The ticker pushes the value on an interval, as a state
series or as a measured series with a TTL. See "State series".

Every push of a measured series is one sample of one value, and it
carries the time of the push. A sample says nothing about the value
between two pushes, so a measured series holds no value and is no
state. A driver pushes each reading when it takes the reading, and the
TTL ends the series of a chip that stops.

The stored time is monotonic milliseconds since boot. The exposition
adds the NTP epoch offset at scrape time and renders an absolute
Unix-epoch timestamp. The exposition omits the timestamp of a constant
series, of a state series, and of every series while NTP has not synced.
Prometheus then stamps the sample at scrape time.

### State series

A state series has a TTL and no timestamp. Its owner exports the state
on its own ticker, because the state changes too fast for a push on
each change. Call `Metric::state` with
`Metrics::ttl_of` the push interval to make one. Prometheus stamps each sample at
scrape time, and it marks the series stale when the series leaves the
exposition. The TTL frees the slot in the store when the owner stops. A
state that changes seldom has no ticker. Its owner pushes it as a
constant on each change.

| Kind | Timestamp | TTL | Use |
|------|-----------|-----|-----|
| measurement, `ttl` or the default | yes | interval times 3 | a value that was sampled at a known time |
| state, `state` | no | interval times 3 | a state that changes too fast for a push on each change |
| constant, `constant` | no | none | a value that its owner pushes on each change, or a fact that does not change |

The last call of `ttl`, `state` and `constant` wins.

Each series below has one owner, and the owner pushes it.

| Series | Owner | Push |
|--------|-------|------|
| `uptime_seconds` | `ubos-net`, `ubos/ubos-net/src/net.rs` | each second, a state with a TTL of 3 seconds |
| `ntp_synced` | `ubos-net`, `ubos/ubos-net/src/net.rs` | the same ticker. The value is 1 after the first NTP sync. |
| `http_requests{port}` | `ubos-http`, `ubos/ubos-http/src/requests.rs` | each second, a state with a TTL of 3 seconds |
| `events_recorded{severity}` | `ubos-events`, `ubos/ubos-events/src/counts.rs` | a constant, at each record of the severity |
| `metrics_dropped` | the store, `run_ingest` | a constant, written after each receive when the count changed |

`ubos-net` owns the clock. Its `run_ntp_sync` task joins the export loop
to the sync loop, so the series exist before the DHCP lease does, and no
board has a spawn line for them.

`ubos-http` serves every request, so it counts each one once. A pool has
one counter, and `serve_http_pool!` declares it. The first worker of the
pool joins the export loop to its accept loop. The label `port` names the
listener, and the requests of the metrics port are counted too. A request
count is at most one interval old at a scrape.

`events_recorded` is the number of records that the event ring wrote
since boot, for each value `info`, `warn` and `error` of the label
`severity`. `ubos-events` pushes the count of a severity at each record
of that severity. A ring that survived a warm reset holds records of the
boot before, and the counts do not include them. Do not compare the sum
of the three series with the `seq` of a record.

A record before the install of the store pushes nothing. The next record
of that severity carries the full count, and it repairs a dropped push
the same way. A severity with no record after the install has no series.
The push comes after the ring releases its lock, so interrupts are not
off during it. Two cores that record at the same time can then push
their counts in the wrong order, and the next record of that severity
repairs that too.
The three series keep three slots of the map for the whole run.

`metrics_dropped` is the number of pushes that `Metric::try_push` lost
to a full channel since boot, and of pushes before the install. A push through the channel cannot carry it,
because the channel is full when the count changes. The ingest task
writes it as 0 before its first receive, so the series has a slot before
the map can fill. A value above 0 shows that the
`METRICS_CHANNEL_DEPTH` of the board is too small for the longest stall
of the ingest task. Each push that the channel holds costs one `Metric`
of RAM.

### Expiry

A series leaves the exposition when its publisher stops pushing it. The
render hides a series when the age of its sample is more than its TTL.
The age is the monotonic time now minus the time of the sample. The map
keeps the entry until a push finds the map full. That push removes every
expired entry first. The expiry does not depend on NTP, so it works
before the first sync.

A measured series has a TTL. A series without its own TTL uses
`Metrics::DEFAULT_TTL`, which is 180 seconds. This is three times the
slowest push interval of 60 seconds, so two lost samples in a row do
not remove a series. A publisher with its own rate calls
`Metric::ttl` with `Metrics::ttl_of` its push interval, which is the
interval times `Metrics::TTL_INTERVALS`.
`Metric::ttl` rounds up to whole seconds.

A state series has a TTL too, and it frees its slot the same way. See
"State series".

A constant series never expires and has no timestamp. Prometheus stamps
it at scrape time. Call `Metric::constant` to make one, and push it
with `push`, so the channel never drops it. A count can use `try_push`.
See "Endpoint model". The last call of `ttl`, `state` and `constant`
wins.

`metric!` reads the clock, and `constant` then drops the time. A site
that cannot read the clock, such as an interrupt handler, writes
`metric!(constant "events_recorded", count)`, which builds the constant
with `Metric::constant_of` and reads no clock.

Prometheus does not mark a sample stale when it has an explicit
timestamp and then disappears. The series stays visible until five
minutes after its last timestamp. A TTL below five minutes does not
shorten this. The TTL matters for a series before the first NTP sync,
for a reader that is not Prometheus, and for the size of the exposition.

Every response, including 404 and 405, carries
`Access-Control-Allow-Origin: *` so the dashboard on port 80 can read
the endpoint cross-origin for the state snapshot download and sees the
real HTTP status of an error instead of an opaque CORS failure. The
wildcard is safe because the listener is unauthenticated, and it
requires the browser to fetch without credentials.

### Constants

A constant of the store is in `ubos/ubos-metrics/src/consts.rs`, and
`METRIC_LINE_BYTES` is in `ubos/ubos-metrics/src/metrics.rs`. A
constant of the board is in the `config.rs` of the board. The code
holds each value.

| Constant | Owner | What it sets |
|----------|-------|--------------|
| `Metrics::MAX_LABELS` | store | The labels that one series can carry. |
| `Metrics::TTL_INTERVALS` | store | The pushes in a row that a series can miss before it expires. |
| `Metrics::SLOWEST_PUSH_INTERVAL` | store | The longest push interval of a publisher that states no TTL. |
| `Metrics::DEFAULT_TTL` | store | The TTL of a measured series that states none. It is `Metrics::ttl_of` the slowest push interval. |
| `METRIC_LINE_BYTES` | store | The bytes of the longest line of a scrape. |
| `MAX_METRICS` | board | The series that the map holds. It must be a power of two. |
| `METRICS_RESPONSE_BYTES` | board | The bytes of the buffer of one scrape. It is `MAX_METRICS` times `METRIC_LINE_BYTES`. |
| `METRICS_CHANNEL_DEPTH` | board | The pushes that the channel holds until the ingest task runs. |

A publisher with its own rate states two constants beside its push
site. The first constant is its push interval. The second constant is
its TTL, which is `Metrics::ttl_of` that interval. Each constant has a
doc comment that names the bound it keeps.

## The `metrics` feature

Code: `ubos/ubos-firmware/src/serve.rs`, `ubos/ubos-metrics/src/lib.rs`,
`ubos/ubos-prometheus/src/lib.rs`.

The cargo feature `metrics` keeps the store in a firmware image. Each
board declares it as `metrics = ["ubos-firmware/metrics"]` and lists it
in its default features, so every image has the store, except the
`rp2040` and `esp32s3` images. With the store, the RAM that stays for
the stack of those boards is smaller than the stack that they use at
boot. The feature is temporary. It leaves the tree when the store moves to external RAM.

A board with too little RAM can build without the feature. The command
names the other default features of the board again:

```sh
cargo build --release --no-default-features --features display
```

That image has no channel, no series map, no render buffer and no
ingest task. It does not listen on the metrics port, and it does not
advertise `_prometheus` over mDNS. `Metric::push` and
`Metric::try_push` return at once, so no push site has a `cfg`. A push
site still builds its labels, so the feature saves RAM and not time.

The REST API, the display, the chain table, the hashrate estimator and
the CPU counters do not read the store. They work the same in both
builds. The state snapshot download of the web UI reads the metrics
port, and it records a failed collection for that section.

The macros of `ubos-firmware` follow the feature, so a board source
has no `cfg`. `serve_all!` declares the store and its listener through
`serve_metrics_items!` and `serve_metrics_start!`, which a board never
calls. A board spawns the ingest task with
`spawn_metrics_ingest!` and builds its mDNS list with `mdns_services!`.
The board budget in `MAX_METRICS`, `METRICS_RESPONSE_BYTES`,
`METRICS_CHANNEL_DEPTH` and
`metrics_http_pool` stays in both builds and has no effect without the
feature.

The `board-metrics-feature` check fails when the defaults of a board
manifest do not turn the feature on, and it skips the `rp2040` and the
`esp32s3`. The checks `clippy-rp2040`, `build-rp2040`, `clippy-esp32s3`
and `build-esp32s3` gate the build without the store, because that is
the default build of those boards. The RAM that the store costs is in the size budget
of [BOARDS.md](BOARDS.md).

## CPU busy ratio

Code: `ubos/ubos-rp/src/cpu_idle.rs`, `ubos/ubos-rp/src/cpu_load.rs`,
`ubos/ubos-rp/src/executor.rs`, `ubos/ubos-esp32/src/cpu_idle.rs`,
`ubos/ubos-esp32/src/cpu_load.rs`.

Each board brackets its executor's idle wait with `Instant::now()` and
adds the elapsed ticks to the per-core slot through `record_idle`. Each
platform crate holds its own slots and its own `CpuSampler`, which
compares each slot with the wall-clock ticks. The `cpu_load_task!` of
the platform crate pushes
the busy ticks over the elapsed ticks as `cpu_busy_ratio`, labelled
`cpu="0"`, `cpu="1"`, ..., up to the per-board active-core count. The
value is a `Ratio` in thousandths, and the math uses integers only. The
ratio is 0 when no time elapsed between two samples.

Two seams exist depending on the runtime:

- On Cortex-M boards, `ubos_rp::executor::run_cortex_m_executor` drives
  `raw::Executor::poll()` under `#[cortex_m_rt::entry]` and brackets
  `cortex_m::asm::wfe()` with `Instant::now()` reads.
- On the ESP32-S3, `esp_rtos::embassy::Executor::run_with_callbacks`
  exposes `before_poll` and `on_idle` hooks; `on_idle` records the entry
  instant and `before_poll` accumulates the delta on the following
  iteration.

### Caveats

Interrupt handlers that wake the wait instruction run before the second
`Instant::now()` and are accounted as idle. The metric is a coarse
executor-level load indicator, not a true busy-cycle count.

On multicore boards the cortex-m thread-mode pender issues `sev`, which
sets the global event register on every core. A wake on one core
unblocks the other core's `wfe` even when that core has no work, so a
quiet core's idle counter is undercounted whenever a busy core makes
progress.

The result is clamped to `0.0..=1.0` to defend against accounting skew.
The division uses integers. The metric is a coarse ratio rather than a
precise count.

### Origin

The technique of driving `raw::Executor::poll()` manually and bracketing
`wfe` with `Instant::now()` reads is from Giacomo Caironi's "Measuring
CPU usage with Rust Embassy"
(<https://www.giacomocaironi.dev/posts/measuring-cpu-usage-with-rust-embassy/>,
reference impl at <https://gitlab.com/giacomocaironi/embassy-cpu-usage>).

## Names

Code: `ubos/ubos-metrics/src/name.rs`, `ubos/ubos-metrics/src/catalog.rs`.

A push site builds its metric with the `metric!` macro and adds each
label with `Metric::label`:

```rust
metric!("frequency_hertz", stats.frequency)
    .label(HASHBOARD_LABEL, chain)
    .push()
    .await;
```

A count and a flag have no unit type in `ubos_core::units`. A push site
wraps a count in `Count` and a flag in `Flag`. Both types are in
`ubos_metrics::value`:

```rust
metric!("pool_reconnects", Count(reconnects))
metric!("hashboard_present", Flag(present))
```

The macro checks the name when the crate is compiled. `Name::new` is the
check. It refuses a name that breaks one of these rules:

- A name has lowercase letters, digits and single underscores only.
- A name does not start with `board_`. It starts with `hashboard_` only
  if the hashboard is the noun of the series, as in `hashboard_present`.
- A name does not end in a scaled unit such as `_mv` or `_percent`.
- A name of a typed unit ends in the suffix of that unit: `_celsius`,
  `_volts`, `_watts`, `_amperes`, `_hertz`, `_ratio`, `_shares`,
  `_hashes`, `_difficulty`, `_hps` or `_wpc`.
- A name of a count, a flag, a fan duty or a fan speed ends in none of
  these suffixes.

The `nix` check `metric-constructor` refuses a direct call of
`Metric::new` or `Name::new` outside `ubos-metrics`, because such a call
can skip the check.

A name that one site pushes is a literal at that site. `catalog.rs`
holds each name and each label that more than one site uses.

The `hashboard` label is the index of the hashboard, from 0. It is the
chain index of the REST API. The `pool` label is the index of the pool
slot, from 0. A counter has no `_total` suffix.

## Voltage

Code: `ubos/ubos-psu/src/supply.rs`,
`ubos/ubos-mining/src/chain.rs`,
`ubos/ubos-thermal/src/chain.rs`.

`psu_set_voltage_volts` is the voltage the supply landed the last
commanded hashboard rail on, which is the request rounded to the supply's
step.
`psu_voltage_volts` is a physical reading of that rail. Its `type` label
is `psu` for the supply's own readback and `feedback` for a
separate monitor on the rail, and a board that has both exports one series
for each. A zero value on a board without a voltage sensor means
unavailable.
`chip_voltage_volts` is the on-die core voltage of one chip. The chain
reads it through the chip driver and pushes it when the chip answers.
There is no unlabelled miner voltage series: the confirmed setpoint is
`psu_set_voltage_volts` and it has no duplicate.

## Supply power and status

Code: `ubos/ubos-psu/src/supply.rs`.

`psu_power_watts` is the power of the supply. Its `type` label is
`input` or `output`. A sum over `type` adds the input to the output, so
a query selects one type. The PSU task reads the two one after the
other, a third of a second apart, so a query that subtracts one from the
other joins the values of two moments.

`tuner_power_target_watts` is the input power that a power tuning plans
for, after the miner scaled it to the present chains. The code is in
`ubos/ubos-mining/src/control.rs`. The series reads 0 while no power
tuning runs: under a fixed tuning, and while the rail is cut. A panel
compares it with `psu_power_watts{type="input"}`.

`psu_status{flag="..."}` carries one series for each status flag of the
supply: `current_limit`, `thermal_shutdown`, `overvoltage` and
`undervoltage`. A series reads 1 while the supply raises its flag.

## Miner lifecycle

`miner_state{state="..."}` carries one series per `MiningState`,
spelled as `MiningState::as_api_str` does; the current state reads 1
and the others 0. The miner pushes every series as a constant at each
change of its state, so no series exists before its first state.
`miner_state{state="running"}` becomes 1 after present chains start
to receive work.
`miner_state{state="noTemperature"}` reads 1 while the miner holds the
rail off because the PID temperature is missing. See "The missing
temperature stop" in the rustdoc of `ubos_mining::miner`.
`miner_state{state="chainFailed"}` reads 1 while the miner holds the
rail off because a chain failed. See "The failed chain stop" in
the rustdoc of `ubos_mining::miner`.
OTA waits for the `Stopped` state, the `NoTemperature` state or the
`ChainFailed` state of the miner, independent of this metric.

## Board temperature

Code: `ubos/ubos-thermal/src/metrics.rs`,
`ubos/ubos-thermal/src/chain.rs`, `ubos/ubos-temperature/src/array.rs`,
`ubos/ubos-temperature/src/temp_sensor.rs`,
`ubos/ubos-temperature/src/source.rs`.

The series in this section carry a temperature. One more is the
temperature the cooling PID follows, under "Cooling and fans".

Each kind of reading has a series name of its own, and
`ubos_thermal::Thermal::run` writes the series of every reading. If the
channel is full, a write drops that sample.

A board gives `ubos_temperature::run` one `ReadingSource`, which is a pair
of sources when the board has two. The task of `ubos-temperature` samples
the source at its start and on each `ubos_thermal::SAMPLE_INTERVAL`.
Every producer submits through
`ubos_thermal::Handle::submit`, and thermal writes the series of a
reading when it takes it. How thermal filters the readings and reduces
the dies of the chains is the crate doc of
`ubos/ubos-thermal/src/lib.rs`. On each tick thermal writes the
hottest and the mean die of each chain as
`chain_hottest_chip_temperature_celsius{hashboard="0"}` and
`chain_mean_chip_temperature_celsius{hashboard="0"}`.

- `ubos_temperature::SensorArray` submits the readings of its
  sensors on every sample.
- The actor of a chain submits the reading of a chip at the moment
  its driver returns it, through the same `submit`. No producer waits for
  thermal. If the input channel of thermal is
  full, that reading is dropped, and the chip submits again on its next
  turn.
- The PSU task reads the sensor of a supply that has one, and submits
  each reading as `TempSource::Psu`, which is
  `psu_temperature_celsius`, through the same `submit`.
- A board that measures the air around it names a source for that
  sensor. The source submits the reading of `TempSource::Ambient`, which
  is `ambient_temperature_celsius`. The reading is for the operator and
  the metrics. It gates no stop and drives no fan.
- A board whose MCU has an internal thermometer names a source for it.
  The source submits the reading of `TempSource::Mcu`, which is
  `mcu_temperature_celsius`. The esp32s3 is the one such board.

The sources measure different hardware. Under load a control board is
tens of degrees cooler than a hashboard, and the air is cooler again.

The task of `ubos-temperature` samples every source on each sample, also when the hashboard rail is down. See
"The overheat stop" in `docs/MINING.md`.

No series marks a held value. A read that returns nothing writes
nothing, so the series keeps the last written value until its TTL
passes. A consumer that must tell a held value from a fresh one reads
`/api/system/temperature` instead. That endpoint reports `null` for a
kind that has no reading inside the window of the thermal filter.

### Reading series

Each reading that a sensor takes has its own series. The name tells
what the reading measures, and the labels tell where it comes from:

| Reading | Series |
|---------|--------|
| Hashboard | `pcb_temperature_celsius{hashboard="0",id="0x48"}` |
| Chip | `chip_temperature_celsius{hashboard="0",chip_addr="5"}` |
| Ambient | `ambient_temperature_celsius` |
| Control board | `control_board_temperature_celsius` |
| PSU | `psu_temperature_celsius` |
| MCU die | `mcu_temperature_celsius` |

The value is the reading that the sensor measured, with no offset.
Only hashboard and chip readings have a `hashboard` label.
`id` is the I2C address of the sensor that took the reading. Only a
hashboard series carries it.
`chip_addr` is the index of the chip on its hashboard. The lone chip of
a hashboard that has one chip is chip 0. A chip has the same series
whether a TMP461 diode read it or the chain did.
The other series carry no label, because a board has one of each.

### Sensor series

Code: `ubos/ubos-temperature/src/temp_sensor.rs`.

A `ubos_temperature::TempSensor` writes two state series for its sensor
on each sample:

| Series | Value |
|--------|-------|
| `temperature_sensor_failures{id="0x48"}` | the samples since boot in which no channel of the sensor gave a reading |
| `temperature_sensor_down{id="0x48"}` | 1 from when the sensor has given no reading for `OUTAGE_AFTER` until it has read again for as long, 0 otherwise |

`id` is the I2C address of the sensor in hex. An event shows the same
address in decimal. The sensor records the event
`sensor_down` when the second series becomes 1 and `sensor_restored`
when it becomes 0 again. A read that fails now and then raises the
count and records no event.

The sensor of a PSU has neither series, because the PSU task reads it
and it is no `TempSensor`. The events `psu_temperature_lost` and
`psu_temperature_restored` report its outage.

### Units

A series that has a unit is in the base unit that its name states. The
base units are degrees Celsius, volts, watts, amps and hertz. A thermal
conductance is in watts for each degree Celsius. A fan duty
cycle is in percent, and a fan speed is in RPM.

Four units are for the work of the miner. Each one holds a whole
number, and the series shows that number:

| Unit | Suffix | The number |
|---|---|---|
| `Shares` | `_shares` | work in difficulty-1 shares, each 2^32 expected hashes |
| `Hashes` | `_hashes` | hashes a chip computed, each counted as one |
| `Difficulty` | `_difficulty` | the difficulty of a share target |
| `Hashrate` | `_hps` | hashes per second |

A series that counts events stays a `Count`. `pool_submits` is one,
because it counts the submits and not their work.

The store holds each value as its typed unit, for example a
`Temperature` in millicelsius. `Value` in `value.rs` is the only code
that writes a unit as text. It writes a unit held in thousandths with
three decimals, so 25 500 millicelsius is `25.500` and 21 600 mV is
`21.600`. The zeros at the end stay.

The render uses integer math only. The rp2040 is a Cortex-M0+ with no
FPU, and no board has an FPU for `f64`, so a float render adds software
floating-point to the exposition path.

## Cooling and fans

Code: `ubos/ubos-cooling/src/run.rs`.

`ubos_cooling::run_cooling` writes `fan_speed_control`, `fan_rpm`,
`pid_temperature_celsius` and `pid_source` on every step of the cooling
loop. The rustdoc of `publish_state` and `publish_pid` in that file
says what each series holds. It also says when the PID series read 0
and when they leave the exposition.

The loop also writes `cooling_conductance_wpc` while the heat balance
drives the fan. The rustdoc of `publish_balance` in that
file and of `balance.rs` says what the series holds, how far to trust
it and when it has no value.

## Per-pool series

Code: `ubos/stratum-client/src/asic_session.rs`,
`ubos/ubos-mining/src/chain.rs`.

A board runs one stratum session for each configured pool slot. Every
series here carries the slot in a label, `pool="0"`, `pool="1"`, and
more.

The session of a slot pushes seven series. It pushes them at each
reconnect attempt, after each pool message that moved a counter, and
every 2 s while the slot has a pool, through connect and backoff too.
A slot that has never had a pool in the config has no session, so it
has none of these seven series. A slot whose pool is removed keeps
pushing its last counts every 2 s, and its difficulty as `0`.

- `pool_submits{pool=...,type="accepted"}` — submits that the pool
  accepted.
- `pool_submits{pool=...,type="rejected"}` — submits that the pool
  rejected.
- `pool_shares{pool=...,type="accepted"}` — the sum of the work of the
  accepted submits, in the unit below.
- `pool_shares{pool=...,type="rejected"}` — the sum of the work of the
  rejected submits, in the unit below. A Stratum V2 pool names no work in
  its error, so the sum counts the difficulty of the channel target when
  the error arrives.
- `pool_difficulty{pool=...}` — difficulty of the target that the pool
  last sent. It is a whole-number approximation of that target: `0` below
  difficulty 1 and when the target is too hard for it. The Stratum V2 log
  shows the same figure, and the Stratum V1 log shows the figure that the
  pool sent. A target change pushes it at once. The series shows `0`
  until the first target, and again from the end of each session until
  the first target of the next session.
- `pool_reconnects{pool=...}` — reconnect attempts.
- `pool_stale_solutions{pool=...}` — solutions that the session dropped
  as stale and did not submit. A drop reaches the series at the next
  push, 2 s at the latest.

The actor of each chain pushes one more series, and no stratum session
writes it:

- `pool_work_shares{hashboard=...,pool=...}` — chip shares
  for the slot that supplied the work, in the unit below. The ratio
  between these series is the work split that the dispatch scheduler
  delivered. The `hashboard` label names the hashboard that found the
  shares, because a board can own more than one. See
  `ubos_mining::stats`.

It pushes this series for every slot the board compiles in, so a slot
with no pool in the config still has it.

A share is 2^32 expected hashes. A chip solution found against a
difficulty `d` filter adds `d` to the counter, so the counter times
2^32 is the expected hash count on every chip family, and
`rate(...) * 2^32` is a hashrate in H/s whatever difficulty the chip
filters at.

There are no unlabelled duplicates of these series. A board total is
`sum(...)` over the label.

## Per-hashboard series

Code: `ubos/ubos-mining/src/chain.rs`, `ubos/ubos-mining/src/chain/handle.rs`.

Seven series are labelled `hashboard="i"`, and each chain pushes its
own. `hashboard_present` and `frequency_hertz` change seldom, so each is
a constant that its writer pushes on each change: the miner where it
decides the presence, and the actor of the chain where it confirms a
frequency. The actor pushes the other series every two seconds, because
a chain counts a share far too often for a push on each change. It
also pushes them when it starts, when it resets the chain and when it
stops. A parked or stopped actor pushes nothing more, so it pushes a
hashrate of zero. An actor that parks pushes that series alone, because
every chain parks at the same moment and the ingest task does not run
then, and it keeps its estimate, because a park can end after one flash
write. The actor must not wait for the ingest task, because an actor
that waits cannot park. Thus it pushes with `Metric::try_push`, and it
sends the two constants again with the other series, so the next
interval repairs a constant that a full channel dropped. Each chain has
its own phase in the two seconds, so the chains of a machine do not
push in one burst. `chips_discovered` is a constant that bring-up of
the chain pushes, as "Machine facts" says:

- `hashboard_present` — 1 when `ChainStats::presence()` is `Present`,
  0 otherwise (absent, faulted, or not yet enumerated).
- `frequency_hertz` — the last frequency the chain's serial
  actor confirmed. This is the only frequency series; there is no
  unlabelled machine-wide one, because each chain carries its own clock.
  Read it with `hashboard_present`: a chain held in reset keeps its
  last frequency until the actor resets it during bring-up.
- `uart_desync_bytes` — the chain's lifetime count of UART
  bytes that the driver discarded, on a failed CRC or to find the start
  of a frame.
- `uart_errors` — the chain's lifetime count of UART errors: each
  failed read, write and flush, and each line error such as a framing
  error or an overrun.
- `uart_messages{type="tx"}` and `uart_messages{type="rx"}` — the
  chain's lifetime counts of the messages on its serial line. `tx`
  counts each frame that the driver wrote, and `rx` counts each
  response frame whose check passed. The driver reports the `rx` count
  through `ChipDriver::take_frames`, so `rx` stays 0 for a driver that
  does not count its frames.
- `hashrate_hps` — the smoothed hashrate of the chain's own
  estimator.
- `hashboard_shares{type="valid"}` — the chain's lifetime chip shares,
  in the same unit as `pool_work_shares`. `valid` is the only type,
  because a chain counts only the shares that it found.

No series here has an unlabelled duplicate. A board total is `sum(...)`
over the `hashboard` label, as for the per-pool series above.
`hashrate_hps` and `hashboard_shares` describe chip output, not
pool credit.

## Per-chip PVT series

The reading of each die is under `chip_temperature_celsius`. The chain
reads the core voltage of a chip through the chip driver and pushes it as
`chip_voltage_volts` when the chip answers. Both series carry the labels
`hashboard` and `chip_addr`, and both keep the default TTL. A chip that
stops is absent after that time. The thermal task exports the hottest
and the mean die of each chain, see "Board temperature". No crate
exports an aggregate of the voltages, so a dashboard computes the
lowest, the mean, the highest and the sum of a hashboard from that
series.

## Machine facts

Code: `ubos/ubos-mining/src/miner.rs`, `ubos/ubos-metrics/src/metrics.rs`.

Five series state a fact that does not change while the machine runs.
Each is a constant, so it has no timestamp and it does not expire. The
code that owns the fact pushes it, and a board has no call of its own.

| Series | Value | Labels | Pushed by |
|--------|-------|--------|-----------|
| `chips_expected` | chips on one hashboard | none | the miner, when it starts |
| `voltage_domains` | voltage domains on one hashboard | none | the miner, when it starts |
| `hashboards` | hashboard connectors of the machine | none | the miner, when it starts |
| `chips_discovered` | chips that answered the last enumeration | `hashboard` | bring-up of the chain |
| `application_version_details` | 1 | `commit`, `built` | `serve_all` and the host runner |

One firmware image drives one chip model, so every hashboard has the
same `chips_expected` and `voltage_domains`. A query divides by
`scalar(chips_expected)`. The chip index in a domain, and the domain of a
chip, are also found in the query.

`chips_discovered` is 0 when no chip answered. A faulted chain shows the
count that it found, so a dashboard reads `hashboard_present` for the
verdict on the chain. Each bring-up replaces the value of its chain.

`application_version_details` is an info series. Its value is 1 and its
text is in its labels. `commit` is the first 12 digits of the commit of
the checkout. `built` is the build time in UTC as 12 digits,
`yymmddHHMMSS`. The dirty marker of the build id is not exported.

A constant keeps its slot in the series map for the whole run. These
series use four slots and one more for each chain. The open boards have
one chain and hold 128 series, so the budget of `MAX_METRICS` is not
changed. The `esp32s3` and the `rp2040` hold 64 and ship without the store.

These facts have no series, because no crate owns them and a push would
need a workaround:

- The model of the machine. `MachineDescriptor::model` reaches neither
  the miner nor `serve_all`.
- The serial number of a hashboard and the device ID. A serial has up to
  39 bytes on some boards, and a label value holds 24. The REST API
  reports the serials.

## Hashrate

Code: `ubos/ubos-mining/src/hashrate.rs`, `ubos/ubos-mining/src/stats.rs`.

`HashrateEstimator::record_share` feeds a solution's difficulty into an
EWMA-smoothed bucketed estimator over 1-second buckets with α = 1/8
(~8 s smoothing window), and adds the same difficulty, in shares of
2^32 hashes, to the share counter. `hashrate` reads the smoothed value
and applies read-side decay so the displayed rate drops toward zero
when solutions stop arriving. Each board hashboard chain owns one
estimator, inside that chain's `ChainStats`; the ubos-mining serial
actor calls `record_share` on its own chain's `ChainStats` for every
chip solution it consumes.
The actor of each chain publishes the snapshot of its chain at each
publish interval, and a consumer reads the snapshot of every chain
through `ubos_mining::Handle::chains`.
`Chains::machine_hashrate` and `Chains::machine_share_count` add the
chains of that snapshot. The REST API and the OLED display show those
totals.
