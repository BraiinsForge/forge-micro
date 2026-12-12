# Hashboard EEPROM Support

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

This file holds the facts of the hashboard EEPROM that span crates: the
record of the board names that were corrected, the read at boot and its
limits. The wire
format, the read trait and the checks of the parse are the rustdoc of
`ubos-eeprom`: the crate root for the overview, the `format` module for
the layout of the hashboard EEPROM, `HashboardEeprom` for the trait and
its boot-time read, the `i2c` module for the part on the I2C bus, and
the `forge` module for the record of a Forge machine.

## Naming corrections

Descriptor and control-board names had drifted from the real hardware.
Fixing this first kept the EEPROM work from naming the wrong board:

- **`BMM100` → `BMM101_HASHBOARD`.** The hashboard this
  firmware targets carries `BMM101`'s sensor layout (LM75A at
  `0x49..=0x4c`; `BMM101_SENSORS` already reflected this correctly).
  `BMM100` was an earlier hardware revision (sensor at `0x48` instead)
  that this firmware never targeted — the const name was simply wrong,
  not a second supported board. Renamed pervasively: the const
  definition, every call site, and prose comments that describe "the
  board this firmware runs on" now read `BMM101`. One exception:
  the doc comment of the driver config in `ubos-psu/src/bmm.rs`
  names both revisions, because that PSU configuration is shared
  verbatim between them.
- **`HASHNODE` (hashboard descriptor) → `BFMX4_HASHBOARD`**;
  **`ubos_machine::HASHNODE_SENSORS` → `BFMX4_SENSORS`.** "Hashnode" is
  the product codename for the whole integrated PCB (control board +
  hashboard + PSU); "BFMX4" (Braiins Forge Miner x4) is the hashboard
  model, the same relationship as miniminer/BMM101. The machine-level
  `ubos_machine::HASHNODE` const and `CONTROL_BOARD_HASHNODE` stay —
  they name the product, not the hashboard.
- **Control-board display names**, corrected against the real
  hardware:
  - `CONTROL_BOARD_RP2350.name`: `"Pico2 W6100"` → `"W6100-EVB-Pico2"`.
  - `CONTROL_BOARD_BMM_PICO` → `CONTROL_BOARD_BMM_ADAPTER` (and
    `MINIMINER_BMM_PICO` → `MINIMINER_BMM_ADAPTER`); display name
    `"BMM Adapter W5500"` → `"W5500-EVB-Pico2"`. There is no
    "bmm-pico" product — the real hardware is a genuine Wiznet
    W5500-EVB-Pico2 module mounted on Braiins' own "BMM Adapter"
    carrier PCB, whose schematic literally labels the mounted module
    `W5500-EVB-Pico2`. This rename is scoped to the `ubos-machine`
    Rust identifiers and display string only; the board crate
    directory/package name and its many references across the flake,
    `CLAUDE.md`, and docs are left as-is — a larger, separate blast
    radius (release artifact names, CI check names).
  - `CONTROL_BOARD_ESP32S3.name`: `"ESP32-S3 W5100S"` →
    `"Waveshare ESP32-S3-LCD-Driver-Board W5100S"`, matching the real
    hardware named in that board's SPI-wiring comment.
  - `CONTROL_BOARD_RP2040` read `"W5500-EVB-Pico"` and the audit
    accepted it. A register read off the racked board shows a W6100.
    The name is now `"W6100-EVB-Pico"`.

## Boot-time wiring

- `HashboardDescriptor` carries an `eeprom_i2c_address: Option<u8>`
  field (wire-level data, same tier as the PSU/sensor addresses already
  on descriptors): `Some(0x50)` for `BMM101_HASHBOARD`, `Some(0x57)`
  for `BFMX4_HASHBOARD`.
- Every board firmware (bmm-pico, hashnode, rp2040, rp2350, esp32s3)
  reads the EEPROM once at boot, before powering the rail, and logs
  the parsed product name/serial/asic/batch plus the default operating
  point. The EEPROM shares the PSU/sensor I2C bus, so the read borrows
  a fresh `I2cDevice` off the existing bus mutex.
- A read or parse failure logs a warning and records an event, and
  bring-up continues. This is a sanity check
  and traceability source, not a config source: descriptors stay
  compile-time (per the no-runtime-autodetection stance of the crate
  docs of `ubos_machine`) regardless of what the EEPROM reports. The
  Forge Axe is the exception: it composes its machine from its Forge
  EEPROMs, as the section "Forge Axe boards" of `ubos_eeprom::forge`
  describes.
- Read-only. Writing stays out of firmware scope, matching BOS (factory
  writes go through a separate flasher tool, not the mining daemon).

## Confirmed on hardware

`0x50` is correct: on a real bmm-pico + BMM101 hashboard, the boot log
reads `hashboard EEPROM: product=BMM101 P00 serial=SN asic=BM1362AC
batch=BATCH` — `"BMM101 P00"` is the exact product-name string
BOS registers for `BRAIINS_MINI_BMM101_BM1362_4X1`, confirming the
address, the wire format, and the `BMM101_HASHBOARD` rename all at once.

## Known limitations

- `BFMX4_HASHBOARD`'s `0x57` address is wired into `firmware/hashnode`'s
  boot sequence but is tentative: unlike `BMM101_HASHBOARD`'s `0x50`,
  it has not been cross-checked against a parsed product-name match on
  real hardware. A wrong address only produces a bus error or a failed
  parse. Each one logs a warning and records an event, and has no
  effect on bring-up.
- The serial number is surfaced through the `system_info` REST API: the
  boot-time read publishes its parsed serial into a `ubos-api` `hw_info`
  `Watch` cell (`ubos_api::publish_hashboard_ids`), and `GET
  /api/system/info` reads the latest snapshot lock-free into
  `hwInfo.hashboardIds`, a positional array indexed by physical chain.
  Product name and batch are not part of that cell and stay log-only.
- No mismatch warning exists between the EEPROM's `product_name` and
  the compiled descriptor: `HashboardDescriptor::model` holds a
  board-family name (`"miniminer"`, `"Braiins Forge Miner x4"`), while
  `product_name` holds a chip-board string (`"BMM101 P00"`) — the two
  are not in comparable formats, so a real check needs a per-hashboard
  product-name field first, not just a log line.
