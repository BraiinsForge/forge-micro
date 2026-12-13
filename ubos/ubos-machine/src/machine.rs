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

//! Machine composition: control board plus hashboard, PSU, and sensors.

use crate::HashboardDescriptor;
use ubos_config::{MiningBounds, TunerInfo};
use ubos_core::units::{Frequency, Voltage};
use ubos_psu::{BFM_PSU, BMM_PSU, BfmPsu, BmmPsu, PsuDescriptor};

use crate::control_board::{
    CONTROL_BOARD_BMM_ADAPTER, CONTROL_BOARD_ESP32S3, CONTROL_BOARD_HASHNODE, CONTROL_BOARD_RP2040,
    CONTROL_BOARD_RP2350, ControlBoardDescriptor,
};

pub use ubos_core::index::MAX_CHAINS;

#[cfg(test)]
#[path = "tests/machine.rs"]
mod tests;

/// The clock of an I2C bus in standard mode, which every part on the
/// PSU bus of the open machines answers at.
pub const STANDARD_BUS_FREQUENCY: Frequency = Frequency::from_khz(100);

/// How the cooling PID of a machine answers a temperature.
///
/// A gain counts in thousandths of a percent of fan duty for each degree
/// of error, so the integers hold a gain of -0.15 exactly. The error is
/// the setpoint less the reading, so a gain is negative: a hotter machine
/// needs more duty. A half-decay time counts in thermal samples, which are
/// seconds, because the sample interval of thermal is one second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PidTuning {
    /// Gain on the error of the current sample.
    pub proportional: i32,
    /// Gain on the error summed over the samples.
    pub integral: i32,
    /// Gain on the change of the smoothed error between two samples.
    pub derivative: i32,
    /// Half-decay time of the smoother on the derivative.
    pub derivative_half_decay_secs: u32,
    /// Half-decay time of the smoother on the temperature the PID reads.
    /// Zero passes the reading through.
    pub input_half_decay_secs: u32,
}

impl PidTuning {
    /// The tuning of a machine whose fans have no measured tuning.
    pub const FACTORY: Self = Self {
        proportional: -5000,
        integral: -150,
        derivative: -100_000,
        derivative_half_decay_secs: 10,
        input_half_decay_secs: 0,
    };
}

/// A complete miner: the control board plus the hashboard and the PSU
/// it drives.
///
/// Identity and capability metadata is not carried here; the REST API
/// serves it from the per-board `HashboardDescriptor::mining_info` const
/// fn, which reads it from the hashboard descriptor so a second chip
/// model reports its own values.
#[derive(Clone, Copy)]
pub struct MachineDescriptor<B> {
    /// Product name of the machine, which each unit of it reports.
    pub model: &'static str,
    /// The board that runs the firmware and carries the network port.
    pub control_board: ControlBoardDescriptor,
    /// The hashboard the machine drives. Every chain of the machine
    /// carries this same board, because one firmware image drives one
    /// chip model.
    pub hashboard: HashboardDescriptor,
    /// How many hashboard connectors the machine has. Each is a chain
    /// with its own serial actor, and every chain is enumerated at each
    /// bring-up, so a connector with no board answers zero chips and is
    /// marked absent.
    pub num_chains: usize,
    /// What the supply can do, with the builder of its driver. `B` is
    /// the type of that builder, so the machine fixes the driver that a
    /// firmware can build for it.
    pub psu: PsuDescriptor<B>,
    /// The clock of the I2C bus that the PSU is on. The firmware builds
    /// the bus at this clock, so the slowest part on the bus fixes it.
    pub psu_bus_frequency: Frequency,
    /// The tuning the cooling loop runs its PID on. It is a fact of the
    /// whole machine, because the fans, the heatsinks and the airflow
    /// between them fix it together.
    pub cooling_pid: PidTuning,
}

impl<B> MachineDescriptor<B> {
    /// Whether the PSU reaches the rail that a new config boots at and
    /// the highest rail that the hashboard mines at. One machine of each
    /// pair of hashboard and PSU asserts it, so the boot and a tuner that
    /// anchors at [`HashboardDescriptor::max_rail_voltage`] both ask the
    /// PSU for a voltage that it accepts.
    #[must_use]
    pub const fn rail_fits_psu(&self) -> bool {
        self.psu.voltage.start.mv() <= self.hashboard.defaults.voltage.mv()
            && self.hashboard.max_voltage.mv() <= self.psu.voltage.last.mv()
    }

    /// The rail voltages that a config may ask this machine for: from the
    /// lowest output of the PSU to
    /// [`HashboardDescriptor::max_rail_voltage`], which
    /// [`Self::rail_fits_psu`] holds at or below the highest output.
    #[must_use]
    pub const fn voltage_range(&self) -> core::ops::RangeInclusive<Voltage> {
        self.psu.voltage.start..=self.hashboard.max_rail_voltage()
    }

    /// Accepted tuning ranges on this machine, and its `tuners`. The
    /// frequency range is that of the chip and the voltage range is
    /// [`Self::voltage_range`]. The input power range of the PSU is one
    /// of them when a tuner reads a power target. It panics as
    /// [`ubos_config::bounds`] does, so a power tuner on a PSU with no
    /// measured range stops the build.
    #[must_use]
    pub const fn bounds(&self, tuners: &'static [TunerInfo]) -> MiningBounds {
        let mut index = 0;
        while index < tuners.len() && !matches!(tuners[index], TunerInfo::Power { .. }) {
            index += 1;
        }
        let input_power = match self.psu.input_power {
            Some(power) if index < tuners.len() => Some(power.start..=power.last),
            _ => None,
        };
        let frequency = self.hashboard.chip.frequency_range;
        ubos_config::bounds(
            frequency.min()..=frequency.max(),
            self.voltage_range(),
            tuners,
            input_power,
        )
    }
}

impl MachineDescriptor<BmmPsu> {
    /// Compose the miniminer machine on a given control board. Every
    /// miniminer shares the same hashboard, PSU, and sensor topology;
    /// only the control board varies.
    #[must_use]
    pub const fn miniminer(control_board: ControlBoardDescriptor) -> Self {
        const CHAINS: usize = 1;
        const _: () = assert!(
            CHAINS <= MAX_CHAINS,
            "the miniminer has more chains than MAX_CHAINS"
        );
        Self {
            model: "miniminer",
            control_board,
            hashboard: crate::BMM101_HASHBOARD,
            num_chains: CHAINS,
            psu: BMM_PSU,
            psu_bus_frequency: STANDARD_BUS_FREQUENCY,
            cooling_pid: PidTuning::FACTORY,
        }
    }
}

/// The miniminer on the W6100-EVB-Pico, which the `rp2040` firmware drives.
pub const MINIMINER_RP2040: MachineDescriptor<BmmPsu> =
    MachineDescriptor::miniminer(CONTROL_BOARD_RP2040);

/// The miniminer on the W6100-EVB-Pico2, which the `rp2350` firmware
/// drives.
pub const MINIMINER_RP2350: MachineDescriptor<BmmPsu> =
    MachineDescriptor::miniminer(CONTROL_BOARD_RP2350);

/// The miniminer on the W5500-EVB-Pico2 of the BMM Adapter, which the
/// `bmm-pico` firmware drives.
pub const MINIMINER_BMM_ADAPTER: MachineDescriptor<BmmPsu> =
    MachineDescriptor::miniminer(CONTROL_BOARD_BMM_ADAPTER);

/// The miniminer on the ESP32-S3 driver board, which the `esp32s3`
/// firmware drives.
pub const MINIMINER_ESP32S3: MachineDescriptor<BmmPsu> =
    MachineDescriptor::miniminer(CONTROL_BOARD_ESP32S3);

// Every miniminer carries the same hashboard and the same PSU.
const _: () = assert!(
    MINIMINER_RP2350.rail_fits_psu(),
    "the miniminer mines outside the output range of its PSU"
);

/// A hashboard on its own integrated control board, with a
/// `SIC45x`-based PSU rather than the miniminer's `TPS6287x`.
pub const HASHNODE: MachineDescriptor<BfmPsu> = MachineDescriptor {
    model: "Braiins Forge Miner x4",
    control_board: CONTROL_BOARD_HASHNODE,
    hashboard: crate::BFMX4_HASHBOARD,
    num_chains: 1,
    psu: BFM_PSU,
    psu_bus_frequency: STANDARD_BUS_FREQUENCY,
    cooling_pid: PidTuning::FACTORY,
};
const _: () = assert!(
    HASHNODE.num_chains <= MAX_CHAINS,
    "the Hashnode has more chains than MAX_CHAINS"
);
const _: () = assert!(
    HASHNODE.rail_fits_psu(),
    "the Hashnode mines outside the output range of its PSU"
);
