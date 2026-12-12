# The Architecture Gate

How to judge a branch against the architecture documented in `docs/`.
Read this before running the architecture check. The docs are the
authority; this file only routes to them, separates what is normative
from what is historical, and names the violation classes worth hunting.
It never restates an invariant, so when the docs move, this file does
not have to.

When the review runs in the private consumer repo, the same docs govern
its crates too — they live under `ubos-main/docs/` there, and every path
below reads through that prefix.

## Contents

- When the check applies
- What to read, routed by the diff
- Normative and historical
- What to hunt
- Doc drift is the other half
- Reporting

## When the check applies

The check judges code against the architecture, so it applies when the
diff touches a crate: anything under `ubos/`, `firmware/`, or the
consumer repo's own crates. A diff of only docs, harness config, or CI
wiring gives it nothing to judge; record
`architecture: SKIPPED (no crate changed)` and move on. A docs-only
diff that changes `docs/` itself is still checked — but by the drift
direction below, code against doc, not the reverse.

## What to read, routed by the diff

Read only what the touched paths route to. The point of routing is that
the check costs one or two documents, not the directory.

Always, when any `ubos-*` crate or firmware crate changed:

- `docs/ARCHITECTURE.md`: the design principles and the communication
  rules. That file is the cross-cutting law; everything else is
  per-subsystem.
- `docs/STRUCTURE.md` for the crate map and the dependency direction.

Then per touched subsystem:

| Diff touches | Read |
|---|---|
| `ubos/ubos-asic`, the mining serial actor or tuner in `ubos/ubos-mining` | the rustdoc of `ubos_asic`, `ubos_asic::chain` and `ubos_asic::bm13xx`; that of `ubos_asic::bm13xx::registers` when register layouts change |
| `ubos/stratum-*`, `ubos/mining-protocol`, work dispatch | `docs/STRATUM_ARCHITECTURE.md`, the rustdoc of `stratum_client`, `mining_protocol` and `ubos_mining` |
| a `firmware/*` crate's wiring, pins, or size budget | `docs/BOARDS.md`; `docs/OVERVIEW.md` for hashnode |
| OTA paths | `docs/OTA.md`, the rustdoc of `ubos_ota`, `ubos_rp::ota`, `rp_bootloader` and `ubos_api::ota` |
| `ubos/ubos-api`, HTTP surfaces | the rustdoc of `ubos_api` and `ubos_http`, `docs/REST_API.md` |
| `ubos/ubos-net`, address handling | `docs/NET_ADDRESS_OWNERSHIP.md` |
| metrics | `docs/METRICS.md`, the rustdoc of `ubos_metrics` and of the crate that pushes the series |
| machine model, EEPROM, multipool | the same-named doc under `docs/` |
| events | `ubos-events`' crate docs |

The general rule behind the table: `docs/` is indexed by subsystem, so a
diff touching subsystem X reads the doc named for X when one exists.
A route can also name a markdown file that stands next to its crate and
that a module of the crate includes; such a file governs like a doc
under `docs/`.
A module's API shape lives in that crate's `//!` docs; read them when
the diff changes that module's public surface. The pause contract and
its message vocabulary live in `ubos-manager`'s crate docs.

## Normative and historical

Every doc under `docs/` and every routed file next to a crate is
normative, except `docs/plan/`: a plan is a record of intent, never
law, and a mismatch between a plan and the code is not a finding.

## What to hunt

Each class below is a reference into `ARCHITECTURE.md` unless another
doc is named. Verify against the doc, not against this list's wording.

- **A dependency edge against the crate map.** A new `Cargo.toml`
  dependency or `use` that points upward or sideways across
  `STRUCTURE.md`'s dependency direction — for example `ubos-config`
  importing the manager or mining, or `ubos-asic` importing
  `ubos-mining` (the arrow is `ubos-mining → ubos-asic`, the rustdoc
  of `ubos_asic`).
- **Cross-module traffic outside the contract.** A new channel, watch,
  or signal between modules that no `…Handle` surface carries, or a
  sender reaching a module's private statics instead of its handle.
- **A `pub static` crossing a crate boundary.** The principles say
  handles, not statics; the metrics push channel is the one sanctioned
  exception.
- **A second writer.** Two crates writing one piece of state, or any
  caller of `mining.stop`/`start` other than the manager's `run`.
- **A module off the template.** A new or reshaped subsystem that skips
  the uniform-template skeleton: the `Copy` handle over private
  statics, one `run` task draining one command channel, no public
  trait.
- **Scaffolding on the wire.** Public `Assert(Reason)`/`Clear(Reason)`
  style commands instead of domain messages.
- **I/O or policy on the wrong side of the sans-IO seam.** UART or
  other I/O inside `ubos-asic`, or tuning policy (voltage, ramp, work
  start) inside the vendor driver instead of the tuner (the rustdoc
  of `ubos_asic::bm13xx`).
- **Bare numbers at module APIs** where `ubos-core`'s typed units
  exist.

A diff may violate the docs deliberately — the architecture does move.
That is still an `ARCH` finding unless the same branch updates the doc;
when it does, verify code and doc agree and raise nothing.

## Doc drift is the other half

Compliance runs both ways. When the diff changes behaviour that a
routed doc describes — a bring-up step, a wire-table row, a board's
pinout or size budget, a module's public surface — and the branch does
not touch the describing doc, that is an `ARCH` finding too: the code
now disagrees with its documentation. Name the doc section that went
stale.

## Reporting

`ARCH` findings carry a file:line into the diff plus the doc and
section they violate:

```
ARCH ubos/ubos-cooling/src/pid.rs:88 -- cooling writes mining.stop directly; only the manager writes stop/start (ARCHITECTURE.md, communication rules)
ARCH ubos/ubos-asic/src/bm13xx/mod.rs:210 -- bring-up gained a step the doc's sequence does not carry (doc drift)
```

Cite the section, not a line number into the doc — the docs move too
often for line references to hold.
