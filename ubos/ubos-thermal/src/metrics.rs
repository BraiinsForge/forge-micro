// Copyright (C) 2026  Braiins Systems s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. reserves the right to grant any party a license
// to this program, or any part thereof, under any terms, and such a grant
// shall be considered distinct from the grant above.

//! The pushes of every reading a sensor takes: one series for each
//! reading, under a name that says what the sensor measures.
//!
//! The series are in degrees Celsius. The store holds the
//! [`Temperature`] and writes it with integer math, so the exposition
//! path needs no software floating point on a board with no FPU.
//!
//! # Reading series
//!
//! The name tells what the reading measures, and the labels tell where
//! it comes from:
//!
//! | Reading | Series |
//! |---------|--------|
//! | Hashboard | `pcb_temperature_celsius{hashboard="0",id="0x48"}` |
//! | Chip | `chip_temperature_celsius{hashboard="0",chip_addr="5"}` |
//! | Ambient | `ambient_temperature_celsius` |
//! | Control board | `control_board_temperature_celsius` |
//! | PSU | `psu_temperature_celsius` |
//! | MCU die | `mcu_temperature_celsius` |
//!
//! The value is the reading that the sensor measured, with no offset.
//! Only a hashboard reading and a chip reading have a `hashboard` label.
//! `id` is the I2C address of the sensor that took a hashboard reading.
//! `chip_addr` is the index of the chip on its hashboard, and a chip has
//! the same series whether a sensor diode read it or the chain did. The
//! other series carry no label, because a board has one of each.
//!
//! # Range series
//!
//! On each tick the loop writes the range of each kind of reading that
//! the fan control can follow, as the API serves it:
//!
//! | Kind | Series |
//! |------|--------|
//! | Chip | `source_temperature_celsius{source="chip",stat}` |
//! | Hashboard | `source_temperature_celsius{source="hashboard",stat}` |
//!
//! `stat` is `min`, `mean` or `max`, so each kind has three series. A
//! kind with no reading inside its hold has no push, so its three series
//! leave the exposition when their TTL passes.
//!
//! The path of a reading through the crates: `../../../docs/METRICS.md`.

use crate::{Reading, SAMPLE_INTERVAL, Source, TempSource, TempStats};
use embedded_hal_async::i2c::SevenBitAddress;
use ubos_core::index::{ChipAddress, HashboardIndex};
use ubos_core::units::Temperature;
use ubos_metrics::catalog::{
    AMBIENT_TEMPERATURE, CHIP_ADDR_LABEL, CHIP_TEMPERATURE, HASHBOARD_LABEL, ID_LABEL,
    MCU_TEMPERATURE, SOURCE_LABEL, STAT_LABEL,
};
use ubos_metrics::consts::Metrics;
use ubos_metrics::metric;

/// The default TTL of a metric is a multiple of the slowest push
/// interval. A sample interval above it would let a series expire between
/// two pushes, so the interval must stay within it.
const _: () = assert!(
    SAMPLE_INTERVAL.as_millis() <= Metrics::SLOWEST_PUSH_INTERVAL.as_millis(),
    "SAMPLE_INTERVAL exceeds Metrics::SLOWEST_PUSH_INTERVAL"
);

/// Push one reading under the name and the labels that its source names,
/// or drop it when the metrics channel is full. The loop that calls this
/// must not wait on the metrics, and the next reading replaces a dropped
/// one.
pub(crate) fn publish_reading(reading: Reading) {
    match reading.source {
        TempSource::Hashboard { chain, address } => {
            publish_hashboard_reading(chain, address, reading.value);
        }
        TempSource::Chip { chain, chip } => publish_chip_reading(chain, chip, reading.value),
        TempSource::Ambient => metric!(AMBIENT_TEMPERATURE, reading.value).try_push(),
        TempSource::Mcu => metric!(MCU_TEMPERATURE, reading.value).try_push(),
        TempSource::ControlBoard => {
            metric!("control_board_temperature_celsius", reading.value).try_push();
        }
        TempSource::Psu => metric!("psu_temperature_celsius", reading.value).try_push(),
    }
}

/// Push the hottest and the mean die of `chain` as the tick filtered
/// them. The loop pushes them once a tick, so the series are the values
/// that the consumers of thermal act on.
pub(crate) fn publish_chain(chain: HashboardIndex, dies: TempStats) {
    metric!("chain_hottest_chip_temperature_celsius", dies.max)
        .label(HASHBOARD_LABEL, chain)
        .try_push();
    metric!("chain_mean_chip_temperature_celsius", dies.mean)
        .label(HASHBOARD_LABEL, chain)
        .try_push();
}

/// Push the coolest, the mean and the hottest reading of `source` as the
/// tick filtered them, which are the values that the API serves.
pub(crate) fn publish_source(source: Source, stats: TempStats) {
    for (stat, temp) in [("min", stats.min), ("mean", stats.mean), ("max", stats.max)] {
        metric!("source_temperature_celsius", temp)
            .label(SOURCE_LABEL, source.as_str())
            .label(STAT_LABEL, stat)
            .try_push();
    }
}

/// Push one reading of the circuit board of the hashboard `chain` under
/// the I2C address of the sensor that took it.
fn publish_hashboard_reading(chain: HashboardIndex, address: SevenBitAddress, value: Temperature) {
    metric!("pcb_temperature_celsius", value)
        .label(HASHBOARD_LABEL, chain)
        .label(ID_LABEL, format_args!("{address:#04x}"))
        .try_push();
}

/// Push one chip's reading under its index on the hashboard `chain`. The
/// index is the position of the address, so the lone chip of a chain of
/// one, which its driver reaches by broadcast, is chip zero.
///
/// TODO: A board that read one chip both through a sensor diode and over
/// its chain would write this series from two places, each overwriting the
/// other. No board does today; one that does needs the series told apart.
fn publish_chip_reading(chain: HashboardIndex, chip: ChipAddress, value: Temperature) {
    metric!(CHIP_TEMPERATURE, value)
        .label(HASHBOARD_LABEL, chain)
        .label(CHIP_ADDR_LABEL, chip.slot())
        .try_push();
}
