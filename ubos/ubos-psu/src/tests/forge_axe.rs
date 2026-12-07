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
use rusty_fork::rusty_fork_test;

fn run<F: core::future::Future>(future: F) -> F::Output {
    use crate::clock::BlockOnMock as _;
    future.block_on_mock()
}

fn make_handle(bus: Mock) -> (ForgeAxePsuDriver<Mock>, Mock) {
    let bus_handle = bus.clone();
    (ForgeAxePsuDriver::new(bus, CONFIG), bus_handle)
}

/// The config that the wire sequences below are written for: a regulator
/// that takes the whole VR12.0 table and keeps its strapped phase count.
const CONFIG: ForgeAxePsuConfig = ForgeAxePsuConfig {
    tps: crate::tps53647::Tps53647Config::new(
        RangeInclusive {
            start: Voltage::from_mv(250),
            last: Voltage::from_mv(1520),
        },
        Voltage::from_mv(5),
    ),
    heartbeat_address: 0x08,
    temperature_address: 0x49,
};

/// The heartbeat pulse for `CONFIG`.
fn pulse_transactions() -> [Transaction; 3] {
    crate::state::test_support::pulse_transactions(CONFIG.heartbeat_address)
}

/// The init wire sequence for `CONFIG`, mirroring
/// `tests/tps53647.rs::init_transactions`.
fn init_transactions() -> Vec<Transaction> {
    use crate::tps53647::{
        CLEAR_FAULTS, OT_FAULT_LIMIT, OT_WARN_LIMIT, VIN_OV_FAULT_LIMIT, VOUT_COMMAND, VOUT_MAX,
        VOUT_MODE, VOUT_MODE_VID_VR120, encode_vid,
    };
    let config = CONFIG.tps;
    let vout_max = u16::from(encode_vid(&config, config.voltage_max)).to_le_bytes();
    let ot_fault = crate::sic45x::encode_temp(config.ot_fault).to_le_bytes();
    let ot_warn = crate::sic45x::encode_temp(config.ot_warn).to_le_bytes();
    let vin_ov = crate::tps53647::encode_vin_ov(config.vin_ov_fault).to_le_bytes();
    let vout_cmd = u16::from(encode_vid(&config, config.initial_voltage)).to_le_bytes();
    vec![
        Transaction::write_read(config.address, vec![VOUT_MODE], vec![VOUT_MODE_VID_VR120]),
        Transaction::write(config.address, vec![VOUT_MAX, vout_max[0], vout_max[1]]),
        Transaction::write(
            config.address,
            vec![OT_FAULT_LIMIT, ot_fault[0], ot_fault[1]],
        ),
        Transaction::write(config.address, vec![OT_WARN_LIMIT, ot_warn[0], ot_warn[1]]),
        Transaction::write(
            config.address,
            vec![VIN_OV_FAULT_LIMIT, vin_ov[0], vin_ov[1]],
        ),
        Transaction::write(config.address, vec![VOUT_COMMAND, vout_cmd[0], vout_cmd[1]]),
        Transaction::write(config.address, vec![CLEAR_FAULTS]),
    ]
}

#[test]
fn first_call_runs_init_then_the_operation() {
    use crate::tps53647::READ_POUT;
    let address = CONFIG.tps.address;
    // linear11 exponent 0, mantissa 50 -> 50 W.
    let raw = 50u16.to_le_bytes();
    let mut transactions = init_transactions();
    transactions.push(Transaction::write_read(
        address,
        vec![READ_POUT],
        vec![raw[0], raw[1]],
    ));
    // A second read must replay the cached init, not the wire
    // sequence: the mock holds exactly one extra read transaction.
    transactions.push(Transaction::write_read(
        address,
        vec![READ_POUT],
        vec![raw[0], raw[1]],
    ));
    let (psu, mut bus) = make_handle(Mock::new(&transactions));
    let power = run(psu.read_output_power()).expect("read should succeed");
    assert_eq!(power.mw(), 50_000);
    let power = run(psu.read_output_power()).expect("read should succeed");
    assert_eq!(power.mw(), 50_000);
    bus.done();
}

#[test]
fn temperature_is_read_while_the_regulator_is_down() {
    let config = CONFIG;
    // The read stands alone on the bus, with no init of the regulator
    // before it.
    let expectations = [Transaction::write_read(
        config.temperature_address,
        vec![0x00],
        vec![0x19, 0x00],
    )];
    let (psu, mut bus) = make_handle(Mock::new(&expectations));
    assert_eq!(
        run(psu.read_temperature()).map(Result::ok),
        Some(Some(Temperature::from_millicelsius(25_000)))
    );
    bus.done();
}

#[test]
fn terminated_psu_rejects_operations() {
    let (psu, mut bus) = make_handle(Mock::new(&[]));
    run(psu.terminate());
    assert!(matches!(run(psu.enable()), Err(Error::Terminated)));
    assert!(matches!(
        run(psu.set_voltage(ubos_core::units::Voltage::from_mv(1200))),
        Err(Error::Terminated)
    ));
    assert!(matches!(run(psu.read_status()), Err(Error::Terminated)));
    assert!(matches!(
        run(psu.read_input_power()),
        Err(Error::Terminated)
    ));
    assert!(matches!(run(psu.heartbeat()), Err(Error::Terminated)));
    bus.done();
}

#[test]
fn heartbeat_pulses_only_an_initialized_supply() {
    use crate::tps53647::READ_POUT;
    let raw = 50u16.to_le_bytes();
    let mut transactions = init_transactions();
    transactions.push(Transaction::write_read(
        CONFIG.tps.address,
        vec![READ_POUT],
        vec![raw[0], raw[1]],
    ));
    transactions.extend(pulse_transactions());
    let (psu, mut bus) = make_handle(Mock::new(&transactions));
    // Before init the heartbeat reaches no register.
    run(psu.heartbeat()).expect("heartbeat should succeed");
    run(psu.read_output_power()).expect("read should succeed");
    run(psu.heartbeat()).expect("heartbeat should succeed");
    bus.done();
}

rusty_fork_test! {
    // The test asserts that a wait is still pending, so it owns the mock
    // clock: another test moving it would end the wait.
    #[test]
    fn gated_enable_raises_pwr_en_only_after_a_heartbeat() {
        use crate::tps53647::{CLEAR_FAULTS, OPERATION, STATUS_BYTE};
        use crate::{GatedPsu, InnerGate};
        use embedded_hal_mock::eh1::digital::{Mock as Pin, State, Transaction as PinTransaction};
        let address = CONFIG.tps.address;
        let mut transactions = init_transactions();
        transactions.push(Transaction::write_read(
            address,
            vec![STATUS_BYTE],
            vec![0x00],
        ));
        transactions.extend(pulse_transactions());
        transactions.extend([
            Transaction::write_read(address, vec![OPERATION], vec![0x00]),
            Transaction::write(address, vec![OPERATION, 0x80]),
            Transaction::write(address, vec![CLEAR_FAULTS]),
        ]);
        let (inner, mut bus) = make_handle(Mock::new(&transactions));
        let mut pwr_en = Pin::new(&[]);
        let psu = GatedPsu::new(
            inner,
            [pwr_en.clone()],
            None::<Pin>,
            None,
            InnerGate::DriveOperation,
        );
        let mut enable = core::pin::pin!(psu.enable());
        // The enable holds the heartbeat high, and PWR_EN, which expects nothing
        // yet, would panic if it rose before the pulse.
        assert!(embassy_futures::poll_once(enable.as_mut()).is_pending());
        pwr_en.update_expectations(&[PinTransaction::set(State::High)]);
        run(enable).expect("enable should succeed");
        bus.done();
        pwr_en.done();
    }
}

#[test]
fn terminate_disables_an_initialized_rail_once() {
    use crate::tps53647::{OPERATION, READ_VOUT};
    let address = CONFIG.tps.address;
    let vid = 0xBFu8;
    let mut transactions = init_transactions();
    transactions.extend([
        Transaction::write_read(address, vec![READ_VOUT], vec![vid, 0x00]),
        Transaction::write_read(address, vec![OPERATION], vec![0x80]),
        Transaction::write(address, vec![OPERATION, 0x00]),
    ]);
    let (psu, mut bus) = make_handle(Mock::new(&transactions));
    let voltage = run(psu.read_output_voltage()).expect("read should succeed");
    assert_eq!(voltage.mv(), 1200);
    run(psu.terminate());
    // Second terminate is a no-op; the mock would fail on extra I2C.
    run(psu.terminate());
    bus.done();
}

#[test]
fn voltage_source_is_the_supply_and_there_is_no_second_one() {
    let (psu, mut bus) = make_handle(Mock::new(&[]));
    assert_eq!(psu.voltage_source(), crate::VoltageSource::Psu);
    assert!(run(psu.read_secondary_voltage()).is_none());
    bus.done();
}

#[test]
fn regulator_takes_its_table_and_its_limits_from_the_descriptor() {
    let tps = FAPS0001_PSU.builder.config(&FAPS0001_PSU).tps;
    assert_eq!(tps.voltage_min, FAPS0001_PSU.voltage.start);
    assert_eq!(tps.voltage_max, FAPS0001_PSU.voltage.last);
    assert_eq!(tps.voltage_step, FAPS0001_PSU.voltage_step);
}
