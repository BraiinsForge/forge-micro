# Machine Descriptor Model

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

The miner is modeled as composed `const` data: every physical
component — asic chip, hashboard, PSU, temperature-sensor group,
control board, platform/MCU, machine — is described by a data
descriptor, and a `MachineDescriptor` composes them into the single
source of truth a firmware binary builds from. The firmware binary
supplies only the typed peripheral bindings that data cannot express.

## Descriptor hierarchy

The rustdoc of `ubos-machine` describes the crate, and this file does
not repeat it. The crate documentation lists each descriptor, the crate
that holds it, and the reason for that crate. The items hold the
contracts:

- `ubos_machine::MAX_CHAINS` is the ceiling on the chains of a machine.
  Its rustdoc says which tables take their size from it.
- `MachineDescriptor` says what `chains` counts, and why the type is
  generic over its PSU.
- `MachineDescriptor::cooling_pid` is the tuning of the cooling PID.
  The firmware gives it to the cooling task, and the cooling loop reads
  no gain from the stored config.

This file holds what no single crate owns: the boundary between the
descriptor data and the bindings of a firmware binary.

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
