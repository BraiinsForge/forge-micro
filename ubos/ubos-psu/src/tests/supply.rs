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
use crate::StatusFlags;
use crate::clock::BlockOnMock as _;
use core::cell::{Cell, RefCell};
use core::convert::Infallible;
use core::future::{Future, pending, poll_fn};
use core::pin::pin;
use core::task::Poll as TaskPoll;
use embassy_futures::join::join;
use embassy_futures::yield_now;
use rusty_fork::rusty_fork_test;

/// The step the fake supply lands every voltage command on.
const LANDED: Voltage = Voltage::from_mv(1200);

/// A driver that logs its calls and hangs or fails on request.
#[derive(Default)]
struct FakePsu {
    /// Each rail command as it starts, the end of each enable, and each
    /// rail power read.
    calls: RefCell<Vec<&'static str>>,
    enable_hangs: Cell<bool>,
    set_voltage_hangs: Cell<bool>,
    heartbeats: Cell<u32>,
    heartbeat_hangs: Cell<bool>,
    heartbeat_fails: Cell<bool>,
    reads_hang: Cell<bool>,
    temperature_reads: Cell<u32>,
    disable_fails: Cell<bool>,
    polls: Cell<u32>,
    model_asks: Cell<u32>,
    /// Makes the two power reads and the voltage read fail, as a supply
    /// whose sensors stopped answering does.
    sensors_fail: Cell<bool>,
    wall_power: Cell<Power>,
    rail_power: Cell<Power>,
    output_voltage: Cell<Voltage>,
    status: Cell<StatusFlags>,
    status_fails: Cell<bool>,
    /// The status reads that ended, one at the end of each round.
    status_reads: Cell<u32>,
    names_model: Cell<bool>,
}

impl FakePsu {
    /// The answer of a sensor read that would carry `value`.
    fn sensor<T>(&self, value: T) -> Result<T, Error<Infallible>> {
        if self.sensors_fail.get() {
            return Err(Error::Timeout);
        }
        Ok(value)
    }
}

impl PsuDriver for &FakePsu {
    type BusError = Infallible;
    async fn enable(&mut self) -> Result<(), Error<Infallible>> {
        self.calls.borrow_mut().push("enable");
        while self.enable_hangs.get() {
            yield_now().await;
        }
        self.calls.borrow_mut().push("enabled");
        Ok(())
    }
    async fn disable(&mut self) -> Result<(), Error<Infallible>> {
        self.calls.borrow_mut().push("disable");
        if self.disable_fails.get() {
            return Err(Error::Timeout);
        }
        Ok(())
    }
    async fn set_voltage(&mut self, _voltage: Voltage) -> Result<Voltage, Error<Infallible>> {
        self.calls.borrow_mut().push("set_voltage");
        while self.set_voltage_hangs.get() {
            yield_now().await;
        }
        Ok(LANDED)
    }
    async fn read_wall_power(&mut self) -> Result<Option<Power>, Error<Infallible>> {
        self.polls.set(self.polls.get() + 1);
        while self.reads_hang.get() {
            yield_now().await;
        }
        self.sensor(self.wall_power.get()).map(Some)
    }
    async fn read_rail_power(&mut self) -> Result<Option<Power>, Error<Infallible>> {
        self.calls.borrow_mut().push("read_rail_power");
        self.sensor(self.rail_power.get()).map(Some)
    }
    async fn read_output_voltage(&mut self) -> Result<Voltage, Error<Infallible>> {
        self.sensor(self.output_voltage.get())
    }
    async fn read_temperature(&mut self) -> Option<Result<Temperature, Error<Infallible>>> {
        self.temperature_reads.set(self.temperature_reads.get() + 1);
        None
    }
    fn voltage_source(&self) -> VoltageSource {
        VoltageSource::Psu
    }
    async fn read_status(&mut self) -> Result<StatusFlags, Error<Infallible>> {
        self.status_reads.set(self.status_reads.get() + 1);
        if self.status_fails.get() {
            return Err(Error::Timeout);
        }
        Ok(self.status.get())
    }
    fn model(&self) -> Option<ModelString> {
        self.model_asks.set(self.model_asks.get() + 1);
        self.names_model
            .get()
            .then(|| ModelString::try_from(MODEL).expect("the model fits"))
    }
    async fn heartbeat(&mut self) -> Result<(), Error<Infallible>> {
        self.heartbeats.set(self.heartbeats.get() + 1);
        while self.heartbeat_hangs.get() {
            yield_now().await;
        }
        if self.heartbeat_fails.get() {
            return Err(Error::OutOfRange);
        }
        Ok(())
    }
}

/// The model the fake supply names when a test asks it to.
const MODEL: &str = "fake";

/// The interval the fake supply's heartbeat is sent at, short so a test
/// sees several heartbeats.
const HEARTBEAT_INTERVAL: embassy_time::Duration = embassy_time::Duration::from_millis(5);

/// The descriptor of the fake supply, which needs its heartbeat every
/// `heartbeat_period`.
fn fake_descriptor(heartbeat_period: Option<embassy_time::Duration>) -> PsuDescriptor<()> {
    PsuDescriptor {
        voltage: (Voltage::from_mv(0)..=LANDED).into(),
        voltage_step: Voltage::from_mv(1),
        wall_power_range: None,
        heartbeat_period,
        builder: (),
    }
}

type FakeSupply = (
    &'static FakePsu,
    &'static mut PowerSupply<&'static FakePsu>,
    Handle,
    Runner,
);

/// A supply over a fresh fake driver, leaked so it is `'static` the way a
/// board's is.
fn supply_of(descriptor: &PsuDescriptor<()>) -> FakeSupply {
    let driver: &'static FakePsu = Box::leak(Box::default());
    let (runner, handle) = Handle::take();
    (
        driver,
        Box::leak(Box::new(PowerSupply::new(driver, descriptor))),
        handle,
        runner,
    )
}

/// A supply with no heartbeat.
fn fake_supply() -> FakeSupply {
    supply_of(&fake_descriptor(None))
}

/// A supply that needs its heartbeat every [`HEARTBEAT_INTERVAL`].
fn beating_supply() -> FakeSupply {
    supply_of(&fake_descriptor(Some(HEARTBEAT_INTERVAL)))
}

/// Run `future` to completion with the PSU task polled beside it.
fn beside<F: Future>(
    psu: &mut PowerSupply<&'static FakePsu>,
    runner: &mut Runner,
    future: F,
) -> F::Output {
    match select(future, psu.run(runner, thermal().1)).block_on_mock() {
        Either::First(output) => output,
        Either::Second(never) => never,
    }
}

/// Poll `future` until `done` holds, then drop it, as a caller that
/// loses a race is dropped.
async fn poll_until(future: impl Future, done: impl Fn() -> bool) {
    let mut future = pin!(future);
    poll_fn(|context| {
        if done() {
            return TaskPoll::Ready(());
        }
        let _ = future.as_mut().poll(context);
        context.waker().wake_by_ref();
        TaskPoll::Pending
    })
    .await;
}

/// Wait until the PSU task has ended `count` rounds. The status read is the
/// last driver call of a round and nothing awaits behind it, so the round
/// has published by the time a caller sees the count.
async fn polls_ended(driver: &FakePsu, count: u32) {
    poll_until(pending::<()>(), || driver.status_reads.get() >= count).await;
}

/// The reading the handle holds, which a test asks for after a round that
/// published one.
fn published(handle: Handle) -> PsuReading {
    handle.current().expect("the poll published a reading")
}

/// The one thermal handle of the test process, with the runner that
/// takes what a read submitted.
fn thermal() -> &'static (ubos_thermal::Runner, ubos_thermal::Handle) {
    static THERMAL: std::sync::OnceLock<(ubos_thermal::Runner, ubos_thermal::Handle)> =
        std::sync::OnceLock::new();
    THERMAL.get_or_init(ubos_thermal::Handle::take)
}

/// The record the PSU task starts from.
fn fresh_poll() -> Seen {
    Seen::new(StatusHold::WhileReported)
}

/// An event as a test compares it: its code and its first argument
/// byte, which holds the cause of an event that has one and is zero
/// otherwise.
type Recorded = (u32, u8);

/// The events recorded so far, oldest first.
fn recorded_events() -> Vec<Recorded> {
    ubos_events::test_util::records_after(0)
        .iter()
        .map(|record| (record.code, record.args[0]))
        .collect()
}

const OVERVOLTAGE_RAISED: Recorded = (
    ubos_events::const_fnv1a("psu_fault_raised"),
    crate::FaultKind::Overvoltage as u8,
);
const OVERVOLTAGE_CLEARED: Recorded = (
    ubos_events::const_fnv1a("psu_fault_cleared"),
    crate::FaultKind::Overvoltage as u8,
);

/// A status with the overvoltage flag set, as a supply that tripped its
/// rail reports.
const TRIPPED: StatusFlags = StatusFlags {
    current_limit: false,
    thermal_shutdown: false,
    overvoltage: true,
    undervoltage: false,
};

rusty_fork_test! {
    #[test]
    fn fault_flag_records_one_event_when_it_starts_and_one_when_it_ends() {
        let (driver, psu, _, mut runner) = fake_supply();
        ubos_events::test_util::install();
        driver.status.set(TRIPPED);
        beside(psu, &mut runner, async {
            polls_ended(driver, 1).await;
            assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED]);
            polls_ended(driver, 2).await;
            assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED]);
            driver.status.set(StatusFlags::default());
            polls_ended(driver, 3).await;
        });
        assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED, OVERVOLTAGE_CLEARED]);
    }

    #[test]
    fn clean_status_records_no_fault_event() {
        let (driver, psu, _, mut runner) = fake_supply();
        ubos_events::test_util::install();
        beside(psu, &mut runner, polls_ended(driver, 1));
        assert_eq!(recorded_events(), []);
    }

    #[test]
    fn failed_sensor_read_before_a_good_sample_publishes_no_reading() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.sensors_fail.set(true);
        beside(psu, &mut runner, polls_ended(driver, 1));
        assert!(handle.current().is_none());
    }

    #[test]
    fn failed_status_read_keeps_the_polls_running_and_records_no_fault() {
        let (driver, psu, handle, mut runner) = fake_supply();
        ubos_events::test_util::install();
        driver.status_fails.set(true);
        beside(psu, &mut runner, polls_ended(driver, 2));
        assert_eq!(driver.polls.get(), 2);
        assert!(!published(handle).sensor_fault);
        assert_eq!(recorded_events(), []);
    }

    #[test]
    fn supply_that_stops_and_starts_to_answer_records_one_pair() {
        ubos_events::test_util::install();
        let lost = (
            ubos_events::const_fnv1a("psu_comms_lost"),
            crate::PsuFailure::Timeout.code(),
        );
        let mut poll = fresh_poll();
        for _ in 1..COMMS_LOST_ROUNDS {
            poll.record_status::<Infallible>(Err(Error::Timeout));
        }
        assert_eq!(recorded_events(), []);
        for _ in 0..3 {
            poll.record_status::<Infallible>(Err(Error::Timeout));
        }
        assert_eq!(recorded_events(), [lost]);
        poll.record_status::<Infallible>(Ok(StatusFlags::default()));
        poll.record_status::<Infallible>(Ok(StatusFlags::default()));
        let restored = (ubos_events::const_fnv1a("psu_comms_restored"), 0);
        assert_eq!(recorded_events(), [lost, restored]);
    }

    #[test]
    fn failed_init_is_no_lost_answer() {
        ubos_events::test_util::install();
        let mut poll = fresh_poll();
        for _ in 0..=COMMS_LOST_ROUNDS {
            poll.record_status::<Infallible>(Err(Error::InitFailed(
                embedded_hal_async::i2c::ErrorKind::Other,
            )));
        }
        poll.record_status::<Infallible>(Ok(StatusFlags::default()));
        assert_eq!(recorded_events(), []);
    }

    #[test]
    fn reading_without_a_sample_carries_the_last_good_one_as_a_fault() {
        let (_, handle) = Handle::take();
        let mut poll = fresh_poll();
        let sample = Sample {
            since: embassy_time::Instant::from_millis(0),
            wall_power: Some(Power::from_mw(11_000)),
            rail_power: Some(Power::from_mw(10_000)),
            output_voltage: Voltage::from_mv(1190),
        };
        poll.publish_reading(None);
        assert!(handle.current().is_none());
        poll.publish_reading(Some(sample));
        assert!(!published(handle).sensor_fault);
        poll.publish_reading(None);
        let stale = published(handle);
        assert!(stale.sensor_fault);
        assert_eq!(
            (stale.wall_power, stale.rail_power, stale.output_voltage_measured),
            (sample.wall_power, sample.rail_power, sample.output_voltage),
        );
        let recovered = Sample {
            wall_power: Some(Power::from_mw(12_000)),
            ..sample
        };
        poll.publish_reading(Some(recovered));
        assert!(!published(handle).sensor_fault);
        assert_eq!(published(handle).wall_power, recovered.wall_power);
    }

    #[test]
    fn round_of_a_supply_with_no_rail_monitor_is_healthy_with_no_rail_power() {
        let (_, handle) = Handle::take();
        let mut poll = fresh_poll();
        poll.round = Round {
            since: Some(embassy_time::Instant::from_millis(0)),
            wall_power: Some(PowerAnswer::Measured(Power::from_mw(11_000))),
            rail_power: Some(PowerAnswer::Unmeasured),
            output_voltage: Some(Voltage::from_mv(1190)),
        };
        poll.end_round::<Infallible>(Ok(StatusFlags::default()), None);
        let reading = published(handle);
        assert!(!reading.sensor_fault);
        assert_eq!(reading.wall_power, Some(Power::from_mw(11_000)));
        assert_eq!(reading.rail_power, None);
    }

    #[test]
    fn round_of_a_supply_with_no_input_monitor_is_healthy_with_no_wall_power() {
        let (_, handle) = Handle::take();
        let mut poll = fresh_poll();
        poll.round = Round {
            since: Some(embassy_time::Instant::from_millis(0)),
            wall_power: Some(PowerAnswer::Unmeasured),
            rail_power: Some(PowerAnswer::Measured(Power::from_mw(10_000))),
            output_voltage: Some(Voltage::from_mv(1190)),
        };
        poll.end_round::<Infallible>(Ok(StatusFlags::default()), None);
        let reading = published(handle);
        assert!(!reading.sensor_fault);
        assert_eq!(reading.wall_power, None);
        assert_eq!(reading.rail_power, Some(Power::from_mw(10_000)));
    }

    #[test]
    fn temperature_is_submitted_to_thermal_before_the_first_sample() {
        let (_, handle) = Handle::take();
        let mut poll = fresh_poll();
        let warm = ubos_core::units::Temperature::from_celsius(40);
        poll.record_temperature::<Infallible>(thermal().1, Some(Ok(warm)));
        assert!(handle.current().is_none());
        let reading = thermal().0.try_take_submitted().expect("the poll submitted one");
        assert_eq!(reading.source, ubos_thermal::TempSource::Psu);
        assert_eq!(reading.value, warm);
    }

    #[test]
    fn sensor_that_stops_and_starts_to_answer_records_one_pair() {
        ubos_events::test_util::install();
        let lost = (
            ubos_events::const_fnv1a("psu_temperature_lost"),
            crate::PsuFailure::OutOfRange.code(),
        );
        let mut poll = fresh_poll();
        for _ in 1..COMMS_LOST_ROUNDS {
            poll.record_temperature::<Infallible>(thermal().1, Some(Err(Error::OutOfRange)));
        }
        assert_eq!(recorded_events(), []);
        for _ in 0..3 {
            poll.record_temperature::<Infallible>(thermal().1, Some(Err(Error::OutOfRange)));
        }
        assert_eq!(recorded_events(), [lost]);
        let warm = ubos_core::units::Temperature::from_celsius(40);
        poll.record_temperature::<Infallible>(thermal().1, Some(Ok(warm)));
        poll.record_temperature::<Infallible>(thermal().1, Some(Ok(warm)));
        let restored = (ubos_events::const_fnv1a("psu_temperature_restored"), 0);
        assert_eq!(recorded_events(), [lost, restored]);
    }

    #[test]
    fn status_records_a_fault_event_for_each_flag_on_its_edges_alone() {
        ubos_events::test_util::install();
        let mut poll = fresh_poll();
        poll.record_status::<Infallible>(Ok(TRIPPED));
        poll.record_status::<Infallible>(Ok(TRIPPED));
        assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED]);
        // A failed read tells nothing about the flag, so it is no edge.
        poll.record_status::<Infallible>(Err(Error::Timeout));
        poll.record_status::<Infallible>(Ok(StatusFlags {
            current_limit: true,
            ..TRIPPED
        }));
        let current_limit_raised = (OVERVOLTAGE_RAISED.0, crate::FaultKind::CurrentLimit.code());
        assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED, current_limit_raised]);
        poll.record_status::<Infallible>(Ok(StatusFlags {
            current_limit: true,
            ..StatusFlags::default()
        }));
        assert_eq!(
            recorded_events(),
            [OVERVOLTAGE_RAISED, current_limit_raised, OVERVOLTAGE_CLEARED]
        );
    }

    #[test]
    fn flag_that_one_read_takes_records_no_end_of_its_fault() {
        ubos_events::test_util::install();
        let mut poll = Seen {
            status_hold: StatusHold::OneRead,
            ..fresh_poll()
        };
        poll.record_status::<Infallible>(Ok(TRIPPED));
        poll.record_status::<Infallible>(Ok(StatusFlags::default()));
        poll.record_status::<Infallible>(Ok(TRIPPED));
        assert_eq!(recorded_events(), [OVERVOLTAGE_RAISED, OVERVOLTAGE_RAISED]);
    }

    #[test]
    fn model_the_driver_names_is_published_and_asked_once() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.names_model.set(true);
        assert_eq!(handle.model(), None);
        beside(psu, &mut runner, polls_ended(driver, 2));
        assert_eq!(handle.model().as_deref(), Some(MODEL));
        assert_eq!(driver.model_asks.get(), 1);
    }

    #[test]
    fn driver_whose_reads_all_failed_is_asked_for_its_model_again() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.sensors_fail.set(true);
        beside(psu, &mut runner, async {
            polls_ended(driver, 1).await;
            assert_eq!(handle.model(), None);
            driver.sensors_fail.set(false);
            driver.names_model.set(true);
            polls_ended(driver, 2).await;
        });
        assert_eq!(handle.model().as_deref(), Some(MODEL));
        assert_eq!(driver.model_asks.get(), 2);
    }

    #[test]
    fn set_voltage_records_the_request_and_the_voltage_the_driver_answered() {
        let (_, psu, handle, mut runner) = fake_supply();
        let requested = Voltage::from_mv(1203);
        assert_eq!(handle.commanded_voltage(), None);
        let set = beside(psu, &mut runner, handle.set_voltage(requested));
        assert!(set.is_ok());
        assert_eq!(handle.commanded_voltage(), Some(requested));
        let reading = beside(psu, &mut runner, async {
            loop {
                if let Some(reading) = handle.current() {
                    return reading;
                }
                yield_now().await;
            }
        });
        assert_eq!(reading.output_voltage_set, LANDED);
    }

    #[test]
    fn rail_is_cut_from_a_confirmed_disable_to_the_start_of_an_enable() {
        let (driver, psu, handle, mut runner) = fake_supply();
        assert!(!handle.is_rail_cut());
        driver.disable_fails.set(true);
        assert!(beside(psu, &mut runner, handle.disable()).is_err());
        assert!(!handle.is_rail_cut());
        driver.disable_fails.set(false);
        assert!(beside(psu, &mut runner, handle.disable()).is_ok());
        assert!(handle.is_rail_cut());
        driver.enable_hangs.set(true);
        beside(
            psu,
            &mut runner,
            poll_until(handle.enable(), || {
                driver.calls.borrow().last() == Some(&"enable")
            }),
        );
        assert!(!handle.is_rail_cut());
    }

    #[test]
    fn newer_command_waits_for_the_running_one() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.enable_hangs.set(true);
        let disabled = beside(psu, &mut runner, async {
            poll_until(handle.enable(), || !driver.calls.borrow().is_empty()).await;
            let (disabled, ()) = join(handle.disable(), async {
                driver.enable_hangs.set(false);
            })
            .await;
            disabled
        });
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["enable", "enabled", "disable"]);
    }

    #[test]
    fn newer_command_drops_a_running_one_that_is_stuck() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.enable_hangs.set(true);
        let disabled = beside(psu, &mut runner, async {
            poll_until(handle.enable(), || !driver.calls.borrow().is_empty()).await;
            handle.disable().await
        });
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["enable", "disable"]);
    }

    #[test]
    fn voltage_write_dropped_as_stuck_clears_the_commanded_voltage() {
        let (driver, psu, handle, mut runner) = fake_supply();
        let requested = Voltage::from_mv(1203);
        assert!(beside(psu, &mut runner, handle.set_voltage(requested)).is_ok());
        driver.set_voltage_hangs.set(true);
        let disabled = beside(psu, &mut runner, async {
            poll_until(handle.set_voltage(requested), || {
                driver.calls.borrow().len() > 1
            })
            .await;
            handle.disable().await
        });
        assert!(disabled.is_ok());
        assert_eq!(handle.commanded_voltage(), None);
    }

    #[test]
    fn heartbeat_is_sent_on_its_own_interval_beside_the_commands() {
        let (driver, psu, handle, mut runner) = beating_supply();
        let disabled = beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.heartbeats.get() > 1).await;
            handle.disable().await
        });
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["disable"]);
    }

    #[test]
    fn heartbeat_that_fails_and_works_again_records_one_pair() {
        let (driver, psu, _, mut runner) = beating_supply();
        ubos_events::test_util::install();
        let failed = (
            ubos_events::const_fnv1a("psu_heartbeat_lost"),
            crate::PsuFailure::OutOfRange.code(),
        );
        driver.heartbeat_fails.set(true);
        beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.heartbeats.get() > 2).await;
            assert_eq!(recorded_events(), [failed]);
            driver.heartbeat_fails.set(false);
            let failed_pulses = driver.heartbeats.get();
            poll_until(pending::<()>(), || driver.heartbeats.get() > failed_pulses + 2).await;
        });
        let restored = (ubos_events::const_fnv1a("psu_heartbeat_restored"), 0);
        assert_eq!(recorded_events(), [failed, restored]);
    }

    #[test]
    fn heartbeat_held_past_its_interval_is_followed_by_one_pulse() {
        let (driver, psu, _, mut runner) = beating_supply();
        driver.heartbeat_hangs.set(true);
        beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.heartbeats.get() > 0).await;
            embassy_time::Timer::after(HEARTBEAT_INTERVAL * 8).await;
            driver.heartbeat_hangs.set(false);
            // Every pulse a ticker owes is sent in one poll of the task,
            // so the count is final when the second pulse shows.
            poll_until(pending::<()>(), || driver.heartbeats.get() > 1).await;
        });
        assert_eq!(driver.heartbeats.get(), 2);
    }

    #[test]
    fn command_drops_a_poll_read_that_is_stuck() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.reads_hang.set(true);
        let disabled = beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.polls.get() > 0).await;
            handle.disable().await
        });
        assert!(disabled.is_ok());
    }

    #[test]
    fn queued_command_of_a_dropped_caller_is_not_started() {
        let (driver, psu, handle, mut runner) = fake_supply();
        // No task runs yet, so the enable is queued and its caller dropped.
        assert!(embassy_futures::poll_once(handle.enable()).is_pending());
        let disabled = beside(psu, &mut runner, handle.disable());
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["disable"]);
    }

    #[test]
    fn reads_of_a_round_are_one_tick_apart() {
        let (driver, psu, _, mut runner) = fake_supply();
        let apart = beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.polls.get() > 0).await;
            let input_read = embassy_time::Instant::now();
            poll_until(pending::<()>(), || !driver.calls.borrow().is_empty()).await;
            input_read.elapsed()
        });
        assert_eq!(*driver.calls.borrow(), ["read_rail_power"]);
        assert_eq!(apart, READ_INTERVAL);
    }

    #[test]
    fn read_follows_a_command_held_past_its_ticks_by_one_tick() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.enable_hangs.set(true);
        let apart = beside(psu, &mut runner, async {
            poll_until(handle.enable(), || !driver.calls.borrow().is_empty()).await;
            embassy_time::Timer::after(READ_INTERVAL * 3).await;
            driver.enable_hangs.set(false);
            poll_until(pending::<()>(), || driver.polls.get() > 0).await;
            let input_read = embassy_time::Instant::now();
            poll_until(pending::<()>(), || driver.calls.borrow().len() > 2).await;
            input_read.elapsed()
        });
        assert_eq!(*driver.calls.borrow(), ["enable", "enabled", "read_rail_power"]);
        assert_eq!(apart, READ_INTERVAL);
    }

    #[test]
    fn reading_is_dated_at_its_oldest_read() {
        let (driver, psu, handle, mut runner) = fake_supply();
        let published_at = beside(psu, &mut runner, async {
            polls_ended(driver, 1).await;
            embassy_time::Instant::now()
        });
        let dated = embassy_time::Instant::from_millis(published(handle).timestamp_ms);
        // The status read ends a round four ticks behind the wall power
        // read, which is the first read of the sample.
        let age = published_at - dated;
        assert!(age >= READ_INTERVAL * 4, "{age:?}");
        assert!(age < READ_INTERVAL * 5, "{age:?}");
    }

    #[test]
    fn command_is_answered_between_two_reads_of_a_round() {
        let (driver, psu, handle, mut runner) = fake_supply();
        let disabled = beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.polls.get() > 0).await;
            let disabled = handle.disable().await;
            poll_until(pending::<()>(), || driver.calls.borrow().len() > 1).await;
            disabled
        });
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["disable", "read_rail_power"]);
        assert_eq!(driver.status_reads.get(), 0);
    }

    #[test]
    fn read_that_a_command_dropped_is_made_again() {
        let (driver, psu, handle, mut runner) = fake_supply();
        driver.reads_hang.set(true);
        let disabled = beside(psu, &mut runner, async {
            poll_until(pending::<()>(), || driver.polls.get() > 0).await;
            // The read is still stuck at the end of its grace.
            let disabled = handle.disable().await;
            driver.reads_hang.set(false);
            poll_until(pending::<()>(), || driver.calls.borrow().len() > 1).await;
            disabled
        });
        assert!(disabled.is_ok());
        assert_eq!(*driver.calls.borrow(), ["disable", "read_rail_power"]);
        assert_eq!(driver.polls.get(), 2);
    }

    #[test]
    fn driver_that_reports_no_model_is_asked_once() {
        let (driver, psu, _, mut runner) = fake_supply();
        beside(psu, &mut runner, poll_until(pending::<()>(), || driver.polls.get() > 2));
        assert_eq!(driver.model_asks.get(), 1);
    }
}
