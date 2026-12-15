# Metrics

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

Each firmware built with the `metrics` feature exposes a Prometheus
text endpoint on `http://<board-ip>:<Prometheus::PORT>/`. A Prometheus
server scrapes it on an interval.

This file holds what spans crates. `ubos-metrics` is the store,
`ubos-prometheus` answers the scrape, and each other crate pushes its
own series. The rules of a push site, the `metrics` feature, the model
of the CPU busy ratio and the path of a temperature reading are here.
The catalogue names the rustdoc that states each series.

## Endpoint model

A sample crosses three kinds of crate. The crate that owns a value
pushes it. `ubos-metrics` holds it in the store. `ubos-prometheus`
answers the scrape with the exposition that the store renders, and its
crate doc states the CORS header of each response.

The rustdoc of `ubos-metrics` states the facts of the store:

| Fact | Module doc |
|------|------------|
| The push, and the three kinds of a metric | `ubos/ubos-metrics/src/metrics.rs` |
| The channel, the series map, the ingest task and `metrics_dropped` | `ubos/ubos-metrics/src/store.rs` |
| The exposition and its timestamps | `ubos/ubos-metrics/src/render.rs` |

`ubos-metrics` is a leaf. It pushes no series of another module, and it
reads no state of another module. The module that owns a state
calculates it, holds it and pushes it. See "Catalogue".

These rules bind every push site:

- The crate that makes a value pushes it, immediately after it makes
  the value.
- No task and no function exists only to export a value of another
  crate.
- `ubos-metrics` exports only its own series, `metrics_dropped`.
- If a value changes too fast for a push on each change, its owner
  pushes it on a ticker. A count of shares is one example.

A publisher pushes a series when its value changes. This is the
preferred way to publish a series. The publisher makes the series a
constant with `Metric::constant`, so the store keeps the last value and
the series does not expire between two changes.

A publisher uses a ticker only when the value changes too fast for a
push on each change. A count of shares and a count of HTTP requests are
two examples. The ticker pushes the value on an interval, as a state
series or as a measured series with a TTL.

### Expiry and constants

The module doc of `ubos/ubos-metrics/src/freshness.rs` states when a
series leaves the exposition. The module doc of
`ubos/ubos-metrics/src/consts.rs` states the constants of the store and
names the constants of a board.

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
`ubos/ubos-esp32/src/cpu_load.rs`, `ubos/ubos-esp32/src/idle.rs`.

Each board brackets its executor's idle wait with `Instant::now()` and
adds the elapsed ticks to the per-core slot through `record_idle`. Each
platform crate holds its own slots and its own `CpuSampler`, which
compares each slot with the wall-clock ticks. The `cpu_load_task!` of
the platform crate pushes
the busy ticks over the elapsed ticks as `cpu_busy_ratio`, labelled
`cpu="0"`, `cpu="1"`, ..., up to the per-board active-core count. The
value is a `Ratio` in thousandths, and the math uses integers only. The
ratio is 0 when no time elapsed between two samples.

Each platform crate states its own seam to the executor. The module doc
of `ubos/ubos-rp/src/executor.rs` states the seam of the Cortex-M
boards, and the module doc of `ubos/ubos-esp32/src/idle.rs` states the
seam of the ESP32-S3.

### Caveats

Interrupt handlers that wake the wait instruction run before the second
`Instant::now()` and are accounted as idle. The metric is a coarse
executor-level load indicator, not a true busy-cycle count.

A board with two Cortex-M cores has one more caveat, which the module
doc of `ubos/ubos-rp/src/executor.rs` states.

The result is clamped to `0.0..=1.0` to defend against accounting skew.
The division uses integers. The metric is a coarse ratio rather than a
precise count.

### Origin

The technique of driving `raw::Executor::poll()` manually and bracketing
`wfe` with `Instant::now()` reads is from Giacomo Caironi's "Measuring
CPU usage with Rust Embassy"
(<https://www.giacomocaironi.dev/posts/measuring-cpu-usage-with-rust-embassy/>,
reference impl at <https://gitlab.com/giacomocaironi/embassy-cpu-usage>).

## Names and units

The module doc of `ubos/ubos-metrics/src/name.rs` states the rules of a
series name and how a push site builds a metric. The module doc of
`ubos/ubos-metrics/src/value.rs` states the unit of each value and the
text that a scrape shows for it. `ubos/ubos-metrics/src/catalog.rs`
holds each name and each label that more than one site uses.

## Catalogue

Each series has one owner, and the rustdoc of the owner states what the
series holds. A series with labels shows them in braces.

| Series | Owner | Rustdoc |
|--------|-------|---------|
| `uptime_seconds`, `ntp_synced` | `ubos-net` | `run_ntp_sync` in `ubos/ubos-net/src/net.rs` |
| `http_requests{port}` | `ubos-http` | module doc of `ubos/ubos-http/src/requests.rs` |
| `events_recorded{severity}` | `ubos-events` | crate doc, "The `events_recorded` series" |
| `metrics_dropped` | `ubos-metrics` | module doc of `ubos/ubos-metrics/src/store.rs` |
| `cpu_busy_ratio{cpu}` | `ubos-rp`, `ubos-esp32` | "CPU busy ratio" in this file |
| `psu_set_voltage_volts`, `psu_voltage_volts{type}`, `psu_power_watts{type}`, `psu_status{flag}` | `ubos-psu` | crate doc, "Series" |
| `miner_state{state}`, `tuner_power_target_watts` | `ubos-mining` | crate doc, "The miner" |
| `hashboard_present`, `frequency_hertz`, `uart_desync_bytes`, `uart_errors`, `uart_messages{type}`, `hashrate_hps`, `hashboard_shares{type}`, `chips_discovered`, each with `{hashboard}` | `ubos-mining` | crate doc, "One chain" |
| `pool_work_shares{hashboard,pool}`, `chip_voltage_volts{hashboard,chip_addr}` | `ubos-mining` | crate doc, "One chain" |
| `chips_expected`, `voltage_domains`, `hashboards` | `ubos-mining` | "Machine facts" in this file |
| `application_version_details{commit,built}` | `ubos-firmware`, `host-runner` | "Machine facts" in this file |
| `pool_submits{pool,type}`, `pool_shares{pool,type}`, `pool_difficulty{pool}`, `pool_reconnects{pool}`, `pool_stale_solutions{pool}` | `stratum-client` | module doc of `ubos/stratum-client/src/asic_session.rs` |
| `pcb_temperature_celsius{hashboard,id}`, `chip_temperature_celsius{hashboard,chip_addr}`, `ambient_temperature_celsius`, `control_board_temperature_celsius`, `psu_temperature_celsius`, `mcu_temperature_celsius`, `source_temperature_celsius{source,stat}` | `ubos-thermal` | module doc of `ubos/ubos-thermal/src/metrics.rs` |
| `chain_hottest_chip_temperature_celsius{hashboard}`, `chain_mean_chip_temperature_celsius{hashboard}` | `ubos-thermal` | "Board temperature" in this file |
| `temperature_sensor_failures{id}`, `temperature_sensor_down{id}` | `ubos-temperature` | module doc of `ubos/ubos-temperature/src/temp_sensor.rs` |
| `fan_speed_control`, `fan_rpm{fan}`, `control_temperature_celsius{type}`, `control_source{source}`, `cooling_conductance_wpc` | `ubos-cooling` | `publish_state`, `publish_control` and `publish_balance` in `ubos/ubos-cooling/src/run.rs` |

## Board temperature

Code: `ubos/ubos-thermal/src/metrics.rs`,
`ubos/ubos-thermal/src/chain.rs`, `ubos/ubos-temperature/src/array.rs`,
`ubos/ubos-temperature/src/temp_sensor.rs`,
`ubos/ubos-temperature/src/source.rs`.

The series in this section carry a temperature. One more is the
temperature that the fan control follows, `control_temperature_celsius`.
Its `type="measured"` series is the low-pass that thermal has on the
hottest reading of the kind that the fan control follows, and no
reading of one tick.

Each kind of reading has a series name of its own, and
`ubos_thermal::Thermal::run` writes the series of every reading. If the
channel is full, a write drops that sample.

The module doc of `ubos/ubos-temperature/src/source.rs` says how the
task of `ubos-temperature` samples the source of a board, and the doc
of the pair of sources in that file says how a board with two is
sampled. The module doc of `ubos/ubos-temperature/src/array.rs` says
which sensors a `SensorArray` samples, and the module doc of
`ubos/ubos-temperature/src/temp_sensor.rs` says how each sensor submits
its readings.
Every producer submits through
`ubos_thermal::Handle::submit`, and thermal writes the series of a
reading when it takes it. How thermal filters the readings and reduces
the dies of the chains is the crate doc of
`ubos/ubos-thermal/src/lib.rs`. On each tick thermal writes the
hottest and the mean die of each chain inside its window as
`chain_hottest_chip_temperature_celsius{hashboard="0"}` and
`chain_mean_chip_temperature_celsius{hashboard="0"}`. A chain leaves
its window three ticks after its last die, and thermal then writes
neither series for it. The module doc of
`ubos/ubos-thermal/src/chain.rs` states the window and the longer time
of a chain that the miner brings up.

The other producers submit their readings as follows:

- The actor of a chain submits the reading of a chip at the moment
  its driver returns it. No producer waits for
  thermal. If the input channel of thermal is
  full, that reading is dropped, and the chip submits again on its next
  turn.
- The PSU task reads the sensor of a supply that has one, and submits
  each reading as `TempSource::Psu`, which is
  `psu_temperature_celsius`.
- A board that measures the air around it names a source for that
  sensor. The source submits the reading of `TempSource::Ambient`, which
  is `ambient_temperature_celsius`. The reading is for the operator and
  the metrics, and cooling takes it into its heat balance. It gates no
  stop.
- A board whose MCU has an internal thermometer names a source for it.
  The source submits the reading of `TempSource::Mcu`, which is
  `mcu_temperature_celsius`. The esp32s3 is the one such board.

The sources measure different hardware. Under load a control board is
tens of degrees cooler than a hashboard, and the air is cooler again.

No series marks a held value. A read that returns nothing writes
nothing, so the series keeps the last written value until its TTL
passes. A consumer that must tell a held value from a fresh one reads
`/api/system/temperature` instead. That endpoint reports `null` for a
kind that has no reading inside the hold of the thermal filter.

### Reading series

The module doc of `ubos/ubos-thermal/src/metrics.rs` states the series
of each kind of reading and its labels.

### Sensor series

The module doc of `ubos/ubos-temperature/src/temp_sensor.rs` states the
two series of a sensor, and the events of its outage.

## Per-chip PVT series

The reading of each die is under `chip_temperature_celsius`, and its
core voltage is under `chip_voltage_volts`, which the crate doc of
`ubos-mining` states. Both series carry the labels
`hashboard` and `chip_addr`, and both keep the default TTL. A chip that
stops is absent after that time. The thermal task exports the hottest
and the mean die of each chain, see "Board temperature". No crate
exports an aggregate of the voltages, so a dashboard computes the
lowest, the mean, the highest and the sum of a hashboard from that
series.

## Machine facts

Code: `ubos/ubos-mining/src/miner.rs`, `ubos/ubos-firmware/src/serve.rs`,
`host/host-runner/src/main.rs`.

Seven series under five names state a fact that does not change while
the machine runs.
Each is a constant, so it has no timestamp and it does not expire. The
code that owns the fact pushes it, and a board has no call of its own.

| Series | Value | Labels | Pushed by |
|--------|-------|--------|-----------|
| `chips_expected` | chips on one hashboard | none | the miner, when it starts |
| `voltage_domains` | voltage domains on one hashboard | none | the miner, when it starts |
| `hashboards` | hashboard connectors of the machine | none | the miner, when it starts |
| `chips_discovered` | chips that answered the last enumeration | `hashboard` | bring-up of the chain |
| `application_version_details` | 1 | `commit`, `built` or `release` | `serve_all` and the host runner |

One firmware image drives one chip model, so every hashboard has the
same `chips_expected` and `voltage_domains`. A query divides by
`scalar(chips_expected)`. The chip index in a domain, and the domain of a
chip, are also found in the query.

`chips_discovered` is 0 when no chip answered. A faulted chain shows the
count that it found, so a dashboard reads `hashboard_present` for the
verdict on the chain. Each bring-up replaces the value of its chain.

`application_version_details` is three info series. The value of each
is 1 and its text is in its one label. The three labels do not fit in
one series key, so each part of the build id has its own series.
`release` is the release tag that the image was built from, as
`2026.12.rc.1`. `built` is the UTC time of the stamp, as
`261210143015`. `commit` is the first 7 digits of the commit of the
checkout, with `.dirty` for a tree that held changes. An image that its
release tag names alone has no `built` and no `commit` series. An image
that no tool stamped reports `unstamped` in `release`.

A constant keeps its slot in the series map for the whole run. These
series use six slots and one more for each chain. The open boards have
one chain and hold 128 series, so the budget of `MAX_METRICS` is not
changed. The `esp32s3` and the `rp2040` hold 64 and ship without the store.

These facts have no series, because no crate owns them and a push would
need a workaround:

- The model of the machine. `MachineDescriptor::model` reaches neither
  the miner nor `serve_all`.
- The serial number of a hashboard and the device ID. A serial has up to
  39 bytes on some boards, and a label value holds 24. The REST API
  reports the serials.
