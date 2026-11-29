# Machine Descriptor Model

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

The miner is modeled as composed `const` data: every physical
component — asic chip, hashboard, PSU, temperature-sensor group,
control board, platform/MCU, machine — is described by a data
descriptor, and a `MachineDescriptor` composes them into the single
source of truth a firmware binary builds from. The firmware binary
supplies only the typed peripheral bindings that data cannot express.

## Descriptor hierarchy — each descriptor lives with its component

There is no central "descriptors" crate. Each descriptor is owned by
the crate that owns the component:

| Descriptor | Crate | Consts |
|------------|-------|--------|
| `ChipDescriptor` | `ubos-asic` | embedded in the `BmDescriptor` statics (`BM1362`, `BM1366`, `BM1370`) in the crate-internal `ubos_asic::bm13xx::chip` |
| `HashboardDescriptor` | `ubos-asic` | `BMM101_HASHBOARD`, `BFMX4_HASHBOARD` |
| `BmmPsuDescriptor` | `ubos-psu` | `BmmPsuDescriptor::DEFAULT` |
| `BfmPsuDescriptor` | `ubos-psu` | `BfmPsuDescriptor::DEFAULT` |
| `SensorDescriptor` | `ubos-temperature` | enum only; the `temp` field of each hashboard and PSU descriptor lists the sensors on that board |
| `PlatformDescriptor` | `ubos-machine` | `RP2040` .. `ESP32S3` |
| `ControlBoardDescriptor` | `ubos-machine` | `CONTROL_BOARD_*` |
| `MachineDescriptor<Psu>` | `ubos-machine` | `MINIMINER_*`, `HASHNODE` |

`MachineDescriptor.chains` is the connector count: how many hashboard
chains the machine has. Every chain carries the same `hashboard`, so
`chains` is a count rather than a per-chain descriptor list. Every
descriptor asserts `chains <= ubos_machine::MAX_CHAINS` at compile time.
`ubos-machine` defines `MAX_CHAINS`. It is the ceiling
every per-chain table in `ubos/` sizes itself to: the chain
accounting in `ubos-mining`, the chain readings in `ubos-thermal`, the
hashboard serial vector in `ubos-api`, and the work receiver budget in
`stratum-client`. A machine with more chains raises
`MAX_CHAINS` and nothing else.

Two placements are deliberate:

- **The hashboard descriptor stays in `ubos-asic`.**
  `ChipProtocol::initialize_domains` and `max_rail_voltage` consume it
  inside asic bring-up; moving it to a hashboard crate that depends on
  `ubos-asic` would create a cycle. It is legitimately chip-chain
  topology.
- **`ubos-machine` is its own crate.** The composed descriptor
  references `ubos-asic`/`ubos-psu`/`ubos-temperature` types, so it
  sits above them, and no existing library crate occupies that layer
  with machine semantics. It carries no embassy or hardware
  dependencies, so it builds identically for ARM, Xtensa, and the
  host, and both composition roots — the firmware binaries and
  `host-runner` — read the same definitions.

Two components have no descriptor on purpose: the fan, because the
`ubos_cooling::FanOutput`/tach traits already abstract everything the
binary would otherwise configure, and mining identity (`MiningInfo`).
The hashboard descriptor builds the `MiningInfo` of each board with
`HashboardDescriptor::mining_info`, so the machine needs no record of
its own for it.

`MachineDescriptor` is generic over its PSU type (`Psu: Copy`) rather
than wrapping a `Bmm`/`Bfm` sum type: no code ever handles a
`MachineDescriptor` generically, every board names its own concrete
`MINIMINER_*`/`HASHNODE` const or, on the Forge Axe, composes one
machine type at boot, so a sum type would only add a
match arm each board must unwrap without ever exercising the other
side. The generic keeps the wrong PSU family for a board a type
error, not a possibility a `match` has to rule out.

## The data / binding boundary

Embassy peripherals are singleton types (`Peri<'static, PIN_6>`) and
tasks are monomorphized, so pin and peripheral wiring is inherently
compile-time and type-level. What a descriptor field can be splits
three ways:

- **Tier 1 — genuinely data (the descriptor):** i2c addresses (they
  go on the wire, never into a type), voltage/frequency bounds,
  chip/domain/chain counts, MAC family, HTTP pool sizes, event-log
  capacity, names. A chain count is data even though `ubos/` still
  sizes its per-chain tables to the fixed `ubos_machine::MAX_CHAINS`
  ceiling rather than reading `chains` directly; see [Follow-up
  work](#follow-up-work-not-in-this-model-yet).
- **Tier 2 — data-shaped but the mechanism stays code:** GPIO can be
  type-erased (`p.PIN_6.degrade()`), so a descriptor could hold
  "reset = pin index 3", but the index only resolves through a
  board-authored table that names each singleton. Bus instances
  (`I2C0`/`I2C1`, PWM slices, DMA channels) are distinct types with
  no erased constructor and must be named in code.
- **Tier 3 — cannot be data under any scheme:** which HAL, which MCU,
  and driver types — e.g. the W6100 and W5500 Ethernet PHYs are
  different Rust types. Selecting between them by data means
  compiling both drivers into every image behind an `enum`/`dyn`
  plus a per-board table: more code and runtime dispatch for nothing.

## One binary crate per control board

Binaries stay one-per-control-board, not one-per-MCU, even where
boards share an MCU (rp2350 and bmm-pico are both RP2350A; hashnode's
RP2350B is the same Cortex-M33 core and target and reuses the same
`PlatformDescriptor` const). Same-MCU boards differ in Tier 2 (pins)
and Tier 3 (PHY type), so their difference lives in the binding/type
layer, not in data; two thin binaries are less code than one binary
carrying both PHY drivers.

Each binary crate is a thin composition root — the irreducible "how"
that names types and singletons, and nothing else:

```rust
// 1. init the HAL, extract peripherals                  (per MCU)
// 2. impl the hardware bindings: pins, buses, PHY, reset (per board)
// 3. name the machine it builds (the Forge Axe composes it at boot):
const MACHINE: MachineDescriptor<BmmPsuDescriptor> = ubos_machine::MINIMINER_RP2350;
```

The descriptor declares *what* the machine is; the binding supplies
the typed handles. Everything expressible as data is data; the
binding is the small honest residue.

The task shells are part of that residue, and most of them are not. A
board takes each shell from a macro. That macro lives in the crate that
owns the loop the shell calls, beside the loop itself:
`ubos_core::watchdog_task!` sits next to
`ubos_core::watchdog::run_watchdog`. Two shells belong to no such
crate and stay in `ubos/ubos-firmware/src/tasks.rs`.

Three names are the exception, and a board can still declare them by hand:

`boot`, `mdns_task`, `stratum_client_task`.

`boot` is the composition root itself. `mdns_task` names per-board
consts, and `stratum_client_task` needs the board's own session type
and pool size.

The `board-skeleton-parity` check holds boards to that list. It also
fails a board that does not name `ubos_firmware::net::bring_up`,
`ubos_firmware::events::install` and `ubos_firmware::serve_all!`. A board
that writes its own boot sequence writes plain functions, which carry no
task attribute, so the name list alone cannot see it. A board with tasks
of its own names them at the call site in `nix/checks.nix`. Keep this
list and that call site level with each other. A comment line never
counts as naming a call.

A board that declares events of its own passes them to
`ubos_firmware::events::install_with` as a `Catalogs` static, and the
decode table then holds the open list and the list of the board. The
`Catalogs::new` call stops the build when a code occurs twice across the
two lists. A board that declares none keeps `install`. The check on the
call names accepts both, because `install_with` starts with `install`.

## Layering

```mermaid
graph TD
    machine[ubos-machine] --> asic[ubos-asic]
    machine --> psu[ubos-psu]
    machine --> temperature[ubos-temperature]
    machine --> metrics[ubos-metrics]
    asic --> config[ubos-config]
    psu --> metrics
    config --> core[ubos-core]
    temperature --> config
    metrics --> core
```

An arrow points from a crate to a crate it depends on, and a
dependency that another path already implies is left out. The firmware
binaries and `host-runner` are the composition roots: each depends on
`ubos-machine` and on most of the crates above it.

`host-runner` is not one of the boards and has no
`MachineDescriptor`; it reads the base descriptors directly —
`BmmPsuDescriptor::DEFAULT` and `ubos_asic::BMM101_HASHBOARD.temp`, the same
consts the machines wrap — so it cannot drift from the firmware.

## Follow-up work (not in this model yet)

- **Runtime auto-detection** of attached hashboards / PSU / control
  board, and a **generic machine builder** that spawns tasks from a
  `MachineDescriptor` plus a `HardwareBindings` trait — the
  formalized binding seam. The per-platform support crates now hold the
  shareable per-MCU work: `ubos-rp`, `ubos-esp32` and
  `ubos-build`. The builder no longer has to hoist it. The Forge Axe
  picks its hashboard, PSU and control board from their EEPROMs at
  boot: see [EEPROM.md](EEPROM.md#forge-axe-boards).
- **`MAX_CHAINS` is a fixed ceiling, not a per-machine size.** Every
  per-chain table in `ubos/` — the chain accounting in `ubos-mining`,
  the hashboard serial vector in `ubos-api`, the work receiver budget
  in `stratum-client` — is sized to `ubos_machine::MAX_CHAINS` rather
  than to a given machine's own `chains` count, so a one-chain machine
  still carries the three-chain tables. Sizing each table from the
  descriptor's `chains` field instead, so a board pays only for the
  chains it has, is the remaining refactor.
- **New control boards.** The `PlatformDescriptor` shape
  anticipates them.
