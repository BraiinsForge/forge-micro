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

use super::*;
use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use ubos_core::units::Current;

fn run<F: core::future::Future>(future: F) -> F::Output {
    use crate::clock::BlockOnMock as _;
    future.block_on_mock()
}

fn make_handle(bus: Mock, config: BfmPsuConfig) -> (BfmPsuDriver<Mock>, Mock) {
    let bus_handle = bus.clone();
    (BfmPsuDriver::new(bus, config), bus_handle)
}

/// `INA230` CONFIG word (averaging=Avg1, `VBus` CT=1.1ms, Shunt CT=1.1ms,
/// Mode=continuous shunt+bus).
const INA_CONFIG: u16 = 0b0100_0001_0010_0111;

/// Build the `INA230` init sequence for the given parameters.
fn ina_init_transactions(
    address: u8,
    max_current: Current,
    shunt_microohm: u32,
) -> [Transaction; 2] {
    let lsb = ina230::current_lsb_microamps(max_current);
    let cal = ina230::calibration_value(lsb, shunt_microohm);

    let mut config_buffer = vec![0x00u8];
    config_buffer.extend_from_slice(&INA_CONFIG.to_be_bytes());

    let mut cal_buffer = vec![0x05u8];
    cal_buffer.extend_from_slice(&cal.to_be_bytes());

    [
        Transaction::write(address, config_buffer),
        Transaction::write(address, cal_buffer),
    ]
}

/// Build the `SIC45x` init sequence for `Sic45xConfig::DEFAULT`.
fn sic_init_transactions() -> Vec<Transaction> {
    use crate::sic45x::{
        CLEAR_FAULTS, IIN_OC_WARN_LIMIT, IOUT_OC_FAULT_LIMIT, IOUT_OC_FAULT_RESPONSE,
        IOUT_OC_WARN_LIMIT, OT_FAULT_LIMIT, OT_FAULT_RESPONSE, OT_WARN_LIMIT, POWER_GOOD_OFF,
        POWER_GOOD_ON, RESTORE_USER_ALL, Sic45xConfig, VIN_OV_FAULT_LIMIT, VIN_OV_FAULT_RESPONSE,
        VIN_UV_WARN_LIMIT, VOUT_COMMAND, VOUT_OV_FAULT_LIMIT, VOUT_OV_FAULT_RESPONSE,
        VOUT_SCALE_LOOP, VOUT_UV_FAULT_LIMIT, VOUT_UV_FAULT_RESPONSE, encode_lin11_half_current,
        encode_lin11_half_voltage, encode_temp, encode_vout,
    };

    let config = &Sic45xConfig::DEFAULT;
    let address = config.address;

    let scale = config.loop_scale.register().to_le_bytes();
    let vout_overvoltage = encode_vout(config.vout_ov_fault).to_le_bytes();
    let vout_undervoltage = encode_vout(config.vout_uv_fault).to_le_bytes();
    let vin_overvoltage = encode_lin11_half_voltage(config.vin_ov_fault).to_le_bytes();
    let iout_oc = encode_lin11_half_current(config.iout_oc_fault).to_le_bytes();
    let ot_fault = encode_temp(config.ot_fault).to_le_bytes();
    let vin_undervoltage = encode_lin11_half_voltage(config.vin_uv_warn).to_le_bytes();
    let iout_warn = encode_lin11_half_current(config.iout_oc_warn).to_le_bytes();
    let iin_warn = encode_lin11_half_current(config.iin_oc_warn).to_le_bytes();
    let ot_warn = encode_temp(config.ot_warn).to_le_bytes();
    let pg_on = encode_vout(config.power_good_on).to_le_bytes();
    let pg_off = encode_vout(config.power_good_off).to_le_bytes();
    let vout_cmd = encode_vout(config.initial_voltage).to_le_bytes();

    // Fault-response defaults match the sic45x driver constants.
    vec![
        Transaction::write(address, vec![RESTORE_USER_ALL]),
        Transaction::write(address, vec![CLEAR_FAULTS]),
        Transaction::write(address, vec![VOUT_SCALE_LOOP, scale[0], scale[1]]),
        Transaction::write(
            address,
            vec![
                VOUT_OV_FAULT_LIMIT,
                vout_overvoltage[0],
                vout_overvoltage[1],
            ],
        ),
        Transaction::write(
            address,
            vec![
                VOUT_UV_FAULT_LIMIT,
                vout_undervoltage[0],
                vout_undervoltage[1],
            ],
        ),
        Transaction::write(
            address,
            vec![VIN_OV_FAULT_LIMIT, vin_overvoltage[0], vin_overvoltage[1]],
        ),
        Transaction::write(address, vec![IOUT_OC_FAULT_LIMIT, iout_oc[0], iout_oc[1]]),
        Transaction::write(address, vec![OT_FAULT_LIMIT, ot_fault[0], ot_fault[1]]),
        Transaction::write(
            address,
            vec![VIN_UV_WARN_LIMIT, vin_undervoltage[0], vin_undervoltage[1]],
        ),
        Transaction::write(
            address,
            vec![IOUT_OC_WARN_LIMIT, iout_warn[0], iout_warn[1]],
        ),
        Transaction::write(address, vec![IIN_OC_WARN_LIMIT, iin_warn[0], iin_warn[1]]),
        Transaction::write(address, vec![OT_WARN_LIMIT, ot_warn[0], ot_warn[1]]),
        Transaction::write(address, vec![VOUT_OV_FAULT_RESPONSE, 0xF8]),
        Transaction::write(address, vec![VOUT_UV_FAULT_RESPONSE, 0xB9]),
        Transaction::write(address, vec![IOUT_OC_FAULT_RESPONSE, 0xA1]),
        Transaction::write(address, vec![OT_FAULT_RESPONSE, 0xF9]),
        Transaction::write(address, vec![VIN_OV_FAULT_RESPONSE, 0xB8]),
        Transaction::write(address, vec![POWER_GOOD_ON, pg_on[0], pg_on[1]]),
        Transaction::write(address, vec![POWER_GOOD_OFF, pg_off[0], pg_off[1]]),
        Transaction::write(address, vec![VOUT_COMMAND, vout_cmd[0], vout_cmd[1]]),
        Transaction::write(address, vec![CLEAR_FAULTS]),
    ]
}

/// Build the identity-probe transaction that `sic45x::read_device_id`
/// issues after a successful `SIC45x` init. The response bytes are
/// arbitrary but non-zero and non-`0xFFFF`, so the model string
/// publishes.
fn identity_probe_transactions(address: u8) -> [Transaction; 1] {
    use crate::sic45x::IC_DEVICE_ID;
    [Transaction::write_read(
        address,
        vec![IC_DEVICE_ID],
        vec![0x34, 0x12],
    )]
}

/// Build the full init sequence: INA230, then `SIC45x`, then the
/// post-init identity probe.
fn init_transactions(config: &BfmPsuConfig) -> Vec<Transaction> {
    let [ina_config, ina_cal] = ina_init_transactions(
        config.ina_address,
        config.ina_max_current,
        config.ina_shunt_microohm,
    );
    let mut transactions = vec![ina_config, ina_cal];
    transactions.extend(sic_init_transactions());
    transactions.extend(identity_probe_transactions(config.sic.address));
    transactions
}

/// Build the `SIC45x` enable sequence: read `OPERATION`, write it with
/// the on-bit set, then write `CLEAR_FAULTS`.
fn sic_enable_transactions() -> [Transaction; 3] {
    use crate::sic45x::{CLEAR_FAULTS, OPERATION};
    let address = BfmPsuConfig::DEFAULT.sic.address;
    [
        Transaction::write_read(address, vec![OPERATION], vec![0x00]),
        Transaction::write(address, vec![OPERATION, 0x80]),
        Transaction::write(address, vec![CLEAR_FAULTS]),
    ]
}

#[test]
fn init_wire_sequence_ina_then_sic_then_enable() {
    let config = BfmPsuConfig::DEFAULT;

    let mut transactions = init_transactions(&config);
    transactions.extend_from_slice(&sic_enable_transactions());

    let bus = Mock::new(&transactions);
    let (psu, mut bus) = make_handle(bus, config);

    run(psu.enable()).expect("BUG: enable failed");

    bus.done();
}

#[test]
fn set_voltage_happy_path() {
    use crate::sic45x::{VOUT_COMMAND, encode_vout};

    let config = BfmPsuConfig::DEFAULT;
    let address = config.sic.address;
    let voltage = Voltage::from_mv(1_000);
    let bytes = encode_vout(voltage).to_le_bytes();

    let mut transactions = init_transactions(&config);
    transactions.push(Transaction::write(
        address,
        vec![VOUT_COMMAND, bytes[0], bytes[1]],
    ));

    let bus = Mock::new(&transactions);
    let (psu, mut bus) = make_handle(bus, config);

    run(psu.set_voltage(voltage)).expect("BUG: set_voltage failed");

    bus.done();
}

#[test]
fn set_voltage_out_of_range_runs_init_first_then_errors() {
    let config = BfmPsuConfig::DEFAULT;
    // Init still runs before the range check happens inside sic45x::set_voltage.
    let transactions = init_transactions(&config);
    let bus = Mock::new(&transactions);
    let (psu, mut bus) = make_handle(bus, config);

    // 300 mV is below the configured minimum (400 mV).
    let result = run(psu.set_voltage(Voltage::from_mv(300)));
    assert!(matches!(result, Err(Error::OutOfRange)));

    bus.done();
}

#[test]
fn terminate_flips_flag_and_subsequent_calls_return_terminated() {
    use crate::sic45x::{OPERATION, VOUT_COMMAND, encode_vout};

    let config = BfmPsuConfig::DEFAULT;
    let address = config.sic.address;

    let mut transactions = init_transactions(&config);
    // set_voltage forces init, then programs the SIC.
    let voltage = Voltage::from_mv(800);
    let bytes = encode_vout(voltage).to_le_bytes();
    transactions.push(Transaction::write(
        address,
        vec![VOUT_COMMAND, bytes[0], bytes[1]],
    ));
    // terminate calls sic45x::disable (write_read OPERATION, write OPERATION).
    transactions.push(Transaction::write_read(
        address,
        vec![OPERATION],
        vec![0x80],
    ));
    transactions.push(Transaction::write(address, vec![OPERATION, 0x00]));

    let bus = Mock::new(&transactions);
    let (psu, mut bus) = make_handle(bus, config);

    run(psu.set_voltage(voltage)).expect("BUG: set_voltage");
    run(psu.terminate());

    let post = run(psu.set_voltage(Voltage::from_mv(900)));
    assert!(matches!(post, Err(Error::Terminated)));

    bus.done();
}

#[test]
fn read_input_power_reports_zero() {
    // See `BfmPsuDriver::read_input_power` for why this reports zero.
    let config = BfmPsuConfig::DEFAULT;
    let bus = Mock::new(&[]);
    let (psu, mut bus) = make_handle(bus, config);

    let power = run(psu.read_input_power()).expect("BUG: read_input_power failed");
    assert_eq!(power.mw(), 0);

    bus.done();
}

#[test]
fn read_output_power_reads_ina230_power_register() {
    let config = BfmPsuConfig::DEFAULT;

    let mut transactions = init_transactions(&config);
    // INA230 REG_POWER is 0x03; two BE bytes. power_register=1000 = [0x03, 0xE8].
    transactions.push(Transaction::write_read(
        config.ina_address,
        vec![0x03],
        vec![0x03, 0xE8],
    ));

    let bus = Mock::new(&transactions);
    let (psu, mut bus) = make_handle(bus, config);

    let power = run(psu.read_output_power()).expect("BUG: read_output_power failed");
    // power_register=1000, current_lsb=30*1e6/32768=915 µA,
    // power_lsb=25*915=22875 µW/LSB; total=1000*22875=22_875_000 µW=22875 mW.
    assert_eq!(power.mw(), 22875);

    bus.done();
}

#[test]
fn driver_refuses_by_the_limits_of_the_descriptor() {
    let sic = hashnode_config(BFM_PSU.voltage).sic;
    assert_eq!(sic.voltage_min, BFM_PSU.voltage.start);
    assert_eq!(sic.voltage_max, BFM_PSU.voltage.last);
    // One part in 512 of a volt is 1.953 mV.
    assert_eq!(BFM_PSU.voltage_step, Voltage::from_mv(2));
}

#[test]
fn descriptor_step_is_that_of_the_output_word_to_the_millivolt() {
    use crate::sic45x::VOUT_STEPS_PER_VOLT;
    const MILLIVOLTS_PER_VOLT: u32 = 1_000;
    assert_eq!(
        BFM_PSU.voltage_step.mv(),
        (MILLIVOLTS_PER_VOLT + VOUT_STEPS_PER_VOLT / 2) / VOUT_STEPS_PER_VOLT
    );
}
