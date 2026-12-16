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

//! Coverage for the state machine of the miner: each state's transition,
//! and the select that interrupts it.

use super::*;
use crate::control::MiningState;
use crate::miner::machine::{Context, INTERRUPT_TIMEOUT, MinerState};
use crate::miner::pool::{POOL_POLL_PERIOD, PoolWatch};
use crate::miner::states::{
    AwaitTemperature, BringUp, Choose, Enable, ExitReset, PLAN_FAILURE_BUDGET, Recover, Reset, Run,
    Selected, Settle, StartWork, Step, Stopped, WaitForPool,
};
use crate::scheduler::{FeeScheduler, RatioScheduler};
use rusty_fork::rusty_fork_test;
use ubos_config::DEVFEE;
use ubos_core::index::HashboardIndex;

/// The run of `tuner`, as [`StartWork`] records it for the default
/// configuration. Every tuner in this file serves that variant.
fn run<M>(tuner: M) -> Run<M> {
    Run {
        tuner,
        selected: fixed_selection(),
        failures: 0,
        pool: PoolWatch::default(),
    }
}

/// Run the machine from `state` until SHUTDOWN ends it, which returns `None`,
/// or until it reaches [`Stopped`], which is returned.
async fn drive<M: MachineTuner<CHAINS>, const CHAINS: usize>(
    miner: &mut TestMiner<M, CHAINS>,
    mut state: MinerState<M>,
    subscription: &mut ubos_config::ConfigSubscription,
) -> Option<MinerState<M>> {
    loop {
        state = miner.advance(state, subscription).await?;
        if matches!(state, MinerState::Stopped(_)) {
            return Some(state);
        }
    }
}

/// Drive the machine from [`Step`] with a real actor, so cancelled
/// writes can complete after the rail cut. Returns what [`drive`] returns.
fn run_mining_with_driver<M: MachineTuner<1>>(
    psu: &'static TestSupply,
    miner: &mut TestMiner<M, 1>,
    tuner: M,
    subscription: &mut ubos_config::ConfigSubscription,
    driver: BringUpDriver,
) -> Option<MinerState<M>> {
    static SESSION: AsicSession<1, 1> = AsicSession::new();
    let chain = miner.chains[0];
    let exercise = async {
        let first = MinerState::Step(Step { run: run(tuner) });
        let outcome = drive(miner, first, subscription).await;
        chain.terminate().await.expect("actor terminates");
        outcome
    };
    let run = Chain::new(
        chain,
        &BMM101_HASHBOARD,
        QuietSerial,
        crate::fixture::NoResetPin,
        driver,
        NoWork,
        crate::fixture::thermal(),
    )
    .run(crate::fixture::park(), &SESSION);
    match block_on_with(
        psu,
        select(
            join(exercise, run),
            Timer::after(Duration::from_millis(500)),
        ),
    ) {
        Either::First((outcome, result)) => {
            result.expect("actor succeeds");
            outcome
        }
        Either::Second(()) => panic!("shutdown timed out"),
    }
}

struct OnePlanTuner(Plan<1>);

impl MachineTuner<1> for OnePlanTuner {
    type PlatformReadings = ();
    type State = ();

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        Some(Self(Plan {
            rail: None,
            frequencies: [None; 1],
            delay: Duration::from_secs(1),
        }))
    }

    fn step(&mut self, _: &ubos_config::Tuning, _readings: &Readings<1>, (): &()) -> Plan<1> {
        self.0
    }
}

rusty_fork_test! {
    #[test]
    fn shutdown_finishes_the_pending_voltage_write_without_a_shutdown_ramp() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::StopThenSucceed),
                disable_fails: false,
            });
            CHAIN.stats().set_presence(ChainPresence::Present { chips: 4 });
            CHAIN.stats().set_frequency(BMM101_HASHBOARD.chip.frequency_range.min());
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let voltage = Voltage::from_mv(1100);
            let tuner = OnePlanTuner(Plan {
                frequencies: [None],
                rail: Some(voltage),
                delay: Duration::from_millis(500),
            });
            let mut subscription = test_config().0;
            let outcome = run_mining_with_driver(
                psu,
                &mut miner,
                tuner,
                &mut subscription,
                BringUpDriver::new(&[4]),
            );
            assert!(outcome.is_none());
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Voltage(voltage), Write::Disable,]
                );
            });
            assert_eq!(psu.handle.commanded_voltage(), Some(voltage));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn cancellation_timeout_cuts_power_without_a_shutdown_frequency_write() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let safe = BMM101_HASHBOARD.chip.frequency_range.min();
            let raised = Frequency::from_khz(safe.khz() + BMM101_HASHBOARD.chip.frequency_step.khz());
            CHAIN.stats().set_presence(ChainPresence::Present { chips: 4 });
            CHAIN.stats().set_frequency(safe);
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let tuner = OnePlanTuner(Plan {
                frequencies: [Some(raised)],
                rail: None,
                delay: Duration::from_millis(500),
            });
            let driver = BringUpDriver {
                plan_log: Some((0, &LOG)),
                // Complete after the production cancellation budget expires.
                stop_during_frequency: Some((
                    *psu_driver.mining,
                    INTERRUPT_TIMEOUT + Duration::from_millis(50),
                )),
                ..BringUpDriver::new(&[4])
            };
            let mut subscription = test_config().0;
            let outcome = run_mining_with_driver(psu, &mut miner, tuner, &mut subscription, driver);
            assert!(outcome.is_none());
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Frequency(0, raised), Write::Disable,]
                );
            });
            assert_eq!(CHAIN.stats().frequency(), raised);
        });
    }
}

/// Plans two empty steps, then a rail write on every step. `calls`
/// counts the steps where the test can read it after the machine has
/// dropped the tuner.
///
/// The tests build it themselves and start the machine from [`Step`], so
/// the machine never selects it.
struct WaitingTuner {
    calls: &'static AtomicU8,
    last_step: Option<Instant>,
}

impl WaitingTuner {
    fn new(calls: &'static AtomicU8) -> Self {
        calls.store(0, Ordering::Relaxed);
        Self {
            calls,
            last_step: None,
        }
    }
}

impl<const CHAINS: usize> MachineTuner<CHAINS> for WaitingTuner {
    type PlatformReadings = ();
    type State = ();

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        panic!("the tests build this tuner themselves")
    }

    fn step(
        &mut self,
        _: &ubos_config::Tuning,
        readings: &Readings<CHAINS>,
        (): &(),
    ) -> Plan<CHAINS> {
        if let Some(last) = self.last_step {
            assert!(readings.now.as_millis() > last.as_millis());
        }
        assert_eq!(
            readings.chains[0].expect("chain").frequency,
            BMM101_HASHBOARD.chip.frequency_range.min()
        );
        assert_eq!(readings.voltage, BMM101_HASHBOARD.max_rail_voltage());
        self.last_step = Some(readings.now);
        let calls = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        Plan {
            rail: (calls >= 3).then_some(Voltage::from_mv(1100)),
            frequencies: [None; CHAINS],
            delay: Duration::from_millis(1),
        }
    }
}

/// Plans one rail step per call, a different voltage each time, so no
/// write is skipped as one the PSU already holds.
struct RailStepTuner {
    calls: u32,
}

impl<const CHAINS: usize> MachineTuner<CHAINS> for RailStepTuner {
    type PlatformReadings = ();
    type State = ();

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        Some(Self { calls: 0 })
    }

    fn step(&mut self, _: &ubos_config::Tuning, _: &Readings<CHAINS>, (): &()) -> Plan<CHAINS> {
        self.calls += 1;
        Plan {
            rail: Some(Voltage::from_mv(1200_u32.saturating_sub(self.calls * 10))),
            frequencies: [None; CHAINS],
            delay: Duration::from_millis(1),
        }
    }
}

/// Plans a rail step on every other call and nothing in between, so a
/// run of refused commands is broken up by plans that ask for nothing.
struct HoldingRailTuner {
    calls: u32,
}

impl<const CHAINS: usize> MachineTuner<CHAINS> for HoldingRailTuner {
    type PlatformReadings = ();
    type State = ();

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        Some(Self { calls: 0 })
    }

    fn step(&mut self, _: &ubos_config::Tuning, _: &Readings<CHAINS>, (): &()) -> Plan<CHAINS> {
        self.calls += 1;
        Plan {
            rail: (self.calls % 2 == 1)
                .then(|| Voltage::from_mv(1200_u32.saturating_sub(self.calls * 10))),
            frequencies: [None; CHAINS],
            delay: Duration::from_millis(1),
        }
    }
}

rusty_fork_test! {
    #[test]
    fn waiting_between_refused_commands_does_not_refresh_the_budget() {
        ubos_events::test_util::install();
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Fail),
            });
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            CHAIN.stats().set_frequency(BMM101_HASHBOARD.chip.frequency_range.min());
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let state = MinerState::Step(Step {
                run: run(HoldingRailTuner { calls: 0 }),
            });
            let mut subscription = test_config().0;
            let stop_after_the_cut = async {
                core::future::poll_fn(|_| {
                    if LOG.lock(|log| log.borrow().contains(&Write::Disable)) {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                psu_driver.mining.shutdown();
            };
            let Either::First((outcome, ())) = block_on_with(
                psu,
                select(
                    join(
                        beside_resets([&CHAIN], drive(&mut miner, state, &mut subscription)),
                        stop_after_the_cut,
                    ),
                    Timer::after(Duration::from_millis(500)),
                ),
            ) else {
                panic!("waits between refused commands kept the miner off the fault path")
            };
            assert!(outcome.is_none());
            // The budget's worth of commands reached the PSU; the empty plans
            // between them did not clear the count.
            LOG.lock(|log| {
                let writes = log.borrow();
                let commands = writes
                    .iter()
                    .filter(|write| matches!(write, Write::Voltage(_)))
                    .count();
                assert_eq!(commands, usize::from(PLAN_FAILURE_BUDGET));
            });
        });
        // The first refused plan records its cause one time, and the last
        // records the fault.
        let records = ubos_events::test_util::records_after(0);
        assert_eq!(
            (records[0].code, records[0].args[0]),
            (
                ubos_events::const_fnv1a("tuner_plan_failed"),
                ubos_events::Cause::code(crate::PlanFailure::Psu)
            )
        );
        assert_eq!(records[1].code, ubos_events::const_fnv1a("tuner_fault"));
        assert_eq!(records.len(), 2);
    }
}

rusty_fork_test! {
    #[test]
    fn a_plan_that_applies_clears_the_failure_budget() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            // One failure, one plan that applies, then two more failures.
            // Without the reset the last of those would spend the budget and
            // cut the rail.
            const SCRIPT: &[bool] = &[false, true, false, false];
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Script(SCRIPT)),
            });
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            CHAIN.stats().set_frequency(BMM101_HASHBOARD.chip.frequency_range.min());
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let state = MinerState::Step(Step {
                run: run(RailStepTuner { calls: 0 }),
            });
            let mut subscription = test_config().0;
            let stop_once_the_script_is_spent = async {
                core::future::poll_fn(|_| {
                    if LOG.lock(|log| log.borrow().len()) > SCRIPT.len() {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                psu_driver.mining.shutdown();
            };
            let Either::First((outcome, ())) = block_on_with(
                psu,
                select(
                    join(
                        beside_resets([&CHAIN], drive(&mut miner, state, &mut subscription)),
                        stop_once_the_script_is_spent,
                    ),
                    Timer::after(Duration::from_millis(500)),
                ),
            ) else {
                panic!("the mining loop never reached the end of the script")
            };
            assert!(outcome.is_none());
            LOG.lock(|log| {
                let writes = log.borrow();
                let cut = writes
                    .iter()
                    .position(|write| *write == Write::Disable)
                    .expect("the shutdown cuts the rail");
                // Every scripted write, and then one more, must reach the
                // PSU before the rail goes: a cut at or before the script's
                // last entry is the failure budget counting across the plan
                // that applied.
                assert!(
                    cut > SCRIPT.len(),
                    "the rail was cut while the budget still had room"
                );
            });
        });
    }
}

rusty_fork_test! {
    #[test]
    fn a_configuration_naming_no_available_tuner_holds_with_the_rail_off() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            let mut miner =
                test_miner::<crate::tuner::fixed::FixedTuner, 1>(psu_driver, psu, [&CHAIN]);
            let power = ubos_config::Tuning::Power(ubos_config::PowerTarget {
                input_power: ubos_core::units::Power::from_mw(3_000_000),
                efficiency: ubos_core::units::Efficiency::from_mj_per_th(core::num::NonZeroU32::MIN),
            });
            // The fixed tuner does not serve a power target, which is what
            // puts the machine in the hold.
            assert!(
                <crate::tuner::fixed::FixedTuner as MachineTuner<1>>::select(&power, &BMM101_HASHBOARD)
                    .is_none()
            );
            let (mut subscription, publish) = test_config();
            publish(ubos_config::Config {
                miner: ubos_config::MinerConfig {
                    tuning: power,
                    allow_failed_chains: false,
                },
                ..crate::fixture::default_config()
            });
            let stopped = Cell::new(false);
            let machine = async {
                let mut state = MinerState::Choose(Choose);
                loop {
                    state = miner
                        .advance(state, &mut subscription)
                        .await
                        .expect("no shutdown is signalled");
                    stopped.set(matches!(state, MinerState::Stopped(_)));
                }
            };
            // More stop and start edges than the command channel can hold.
            // A hold that never reads them blocks the manager task that
            // sends them, which is the whole of the stop aggregation.
            let stop_the_machine = async {
                for _ in 0..=crate::control::CMD_CHANNEL_DEPTH {
                    psu_driver.mining.stop().await;
                    psu_driver.mining.start().await;
                }
                // The last edge is a stop, and a usable tuning that arrives
                // after it must find the machine still stopped.
                psu_driver.mining.stop().await;
                core::future::poll_fn(|_| {
                    if crate::control::COMMAND_CHANNEL.is_empty() && stopped.get() {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                publish(fixed_config(
                    Frequency::from_khz(500),
                    Voltage::from_mv(1200),
                ));
                Timer::after(Duration::from_millis(10)).await;
            };
            let Either::Second(Either::First(())) = block_on_with(
                psu,
                select(
                    beside_resets([&CHAIN], machine),
                    select(stop_the_machine, Timer::after(Duration::from_millis(500))),
                ),
            ) else {
                panic!("the hold stopped reading the command channel")
            };
            assert!(
                stopped.get(),
                "a stop raised during the hold was read and thrown away"
            );
            // Entry to the hold cuts the rail rather than trusting that an
            // earlier state left it down.
            LOG.lock(|log| assert!(log.borrow().contains(&Write::Disable)));
            // The hold is entered with the rail off, and a stopped machine
            // does not bring it up for a new tuning.
            LOG.lock(|log| assert!(!log.borrow().contains(&Write::Enable)));
            while crate::control::COMMAND_CHANNEL.try_receive().is_ok() {}
        });
    }
}

rusty_fork_test! {
    #[test]
    fn empty_plans_wait_before_retrying_and_shutdown_during_a_write_cuts_the_rail() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            static CALLS: AtomicU8 = AtomicU8::new(0);
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Fail),
            });
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            CHAIN.stats().set_frequency(BMM101_HASHBOARD.chip.frequency_range.min());
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let state = MinerState::Step(Step {
                run: run(WaitingTuner::new(&CALLS)),
            });
            let mut subscription = test_config().0;
            let stop_after_failure = async {
                core::future::poll_fn(|_| {
                    if LOG.lock(|log| log.borrow().contains(&Write::Disable)) {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                psu_driver.mining.shutdown();
            };
            let (outcome, ()) = block_on_with(
                psu,
                join(
                    beside_resets([&CHAIN], drive(&mut miner, state, &mut subscription)),
                    stop_after_failure,
                ),
            );
            assert!(outcome.is_none());
            // Two empty plans, then a rail write on every call until the
            // budget of failures runs out.
            assert_eq!(CALLS.load(Ordering::Relaxed), 2 + PLAN_FAILURE_BUDGET);
            // The shutdown arrives after the fault has cut the rail, so the rail
            // is cut once.
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow()
                        .iter()
                        .filter(|entry| **entry == Write::Disable)
                        .count(),
                    1
                );
            });

            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            psu_driver.behavior.set(VoltageWrite::Interrupt);
            LOG.lock(|log| log.borrow_mut().clear());
            let outcome = run_mining_with_driver(
                psu,
                &mut miner,
                WaitingTuner::new(&CALLS),
                &mut subscription,
                BringUpDriver::new(&[4]),
            );
            assert!(outcome.is_none());
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Voltage(Voltage::from_mv(1100)), Write::Disable]
                );
            });
        });
    }
}

rusty_fork_test! {
    #[test]
    fn shutdown_before_work_initialization_prevents_voltage_commands() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            psu_driver.mining.shutdown();
            let state = MinerState::<OnePlanTuner>::StartWork(StartWork);
            assert!(block_on_with(psu, miner.advance(state, &mut subscription)).is_none());
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn settling_ignores_start_and_preserves_a_start_queued_after_stop() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            {
                let mut settle = core::pin::pin!(beside_psu(
                    psu,
                    beside_resets(
                        [&CHAIN],
                        miner.advance(MinerState::Enable(Enable), &mut subscription)
                    )
                ));
                let mut context = Context::from_waker(Waker::noop());
                assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
                assert!(settle.as_mut().poll(&mut context).is_pending());
                LOG.lock(|log| assert!(log.borrow().is_empty()));
                assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Stop).is_ok());
                assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
                assert!(matches!(
                    poll_settled(settle.as_mut(), &mut context),
                    Poll::Ready(Some(MinerState::Stopped(_)))
                ));
            }
            assert!(matches!(
                block_on_with(
                    psu,
                    miner.advance(MinerState::Stopped(Stopped::until_start()), &mut subscription)
                ),
                Some(MinerState::Choose(_))
            ));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn shutdown_ready_before_a_step_cuts_the_rail_without_a_plan() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            seed_voltage(psu_driver, psu, Voltage::from_mv(1000));
            let state = MinerState::Step(Step {
                run: run(OnePlanTuner(Plan {
                    rail: Some(Voltage::from_mv(1150)),
                    frequencies: [None],
                    delay: Duration::from_millis(500),
                })),
            });
            let mut subscription = test_config().0;
            psu_driver.mining.shutdown();
            assert!(block_on_with(psu, miner.advance(state, &mut subscription)).is_none());
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn shutdown_during_plan_delay_does_not_wait_or_issue_another_plan() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            CHAIN.stats().set_presence(ChainPresence::Present { chips: 4 });
            let voltage = Voltage::from_mv(1150);
            seed_voltage(psu_driver, psu, Voltage::from_mv(1000));
            let delay = Duration::from_millis(500);
            let state = MinerState::Step(Step {
                run: run(OnePlanTuner(Plan {
                    rail: Some(voltage),
                    frequencies: [None],
                    delay,
                })),
            });
            let mut subscription = test_config().0;
            let settling = block_on_with(psu, miner.advance(state, &mut subscription))
                .expect("no shutdown is signalled");
            assert!(matches!(settling, MinerState::Settle(_)));
            psu_driver.mining.shutdown();
            let Either::First(outcome) = block_on_with(
                psu,
                select(
                    beside_resets([&CHAIN], miner.advance(settling, &mut subscription)),
                    Timer::after(delay / 2),
                ),
            ) else {
                panic!("the shutdown waited for the plan delay")
            };
            assert!(outcome.is_none());
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Voltage(voltage), Write::Disable,]
                );
            });
        });
    }
}

rusty_fork_test! {
    #[test]
    fn a_tuner_change_during_the_plan_delay_cuts_the_rail_and_chooses_again() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let (mut subscription, publish) = test_config();
            block_on_with(psu, subscription.get());
            let state = MinerState::Settle(Settle {
                run: run(OnePlanTuner(Plan {
                    rail: None,
                    frequencies: [None],
                    delay: Duration::from_secs(1),
                })),
                until: Instant::now() + Duration::from_secs(1),
            });
            publish(ubos_config::Config {
                miner: ubos_config::MinerConfig {
                    tuning: ubos_config::Tuning::Power(ubos_config::PowerTarget {
                        input_power: ubos_core::units::Power::from_mw(3_000_000),
                        efficiency: ubos_core::units::Efficiency::from_mj_per_th(
                            core::num::NonZeroU32::MIN,
                        ),
                    }),
                    allow_failed_chains: false,
                },
                ..crate::fixture::default_config()
            });
            assert!(matches!(
                block_on_with(psu, miner.advance(state, &mut subscription)),
                Some(MinerState::Choose(_))
            ));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn stop_finishes_the_pending_voltage_write_before_cutting_the_rail() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::YieldThenSucceed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            CHAIN.stats().set_presence(ChainPresence::Present { chips: 4 });
            let voltage = Voltage::from_mv(1100);
            seed_voltage(psu_driver, psu, Voltage::from_mv(1000));
            let state = MinerState::Step(Step {
                run: run(OnePlanTuner(Plan {
                    rail: Some(voltage),
                    frequencies: [None],
                    delay: Duration::from_millis(500),
                })),
            });
            let mut subscription = test_config().0;
            {
                let mut step =
                    core::pin::pin!(beside_psu(psu, beside_resets([&CHAIN], miner.advance(state, &mut subscription))));
                let mut context = Context::from_waker(Waker::noop());
                // The voltage write yields once before it completes.
                assert!(step.as_mut().poll(&mut context).is_pending());
                block_on(psu_driver.mining.stop());
                block_on(psu_driver.mining.start());
                assert!(matches!(
                    poll_settled(step.as_mut(), &mut context),
                    Poll::Ready(Some(MinerState::Stopped(_)))
                ));
            }
            assert_eq!(psu.handle.commanded_voltage(), Some(voltage));
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Voltage(voltage), Write::Disable]
                );
            });
            assert!(matches!(
                block_on_with(
                    psu,
                    miner.advance(MinerState::Stopped(Stopped::until_start()), &mut subscription)
                ),
                Some(MinerState::Choose(_))
            ));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn stop_during_shutdown_grace_period_keeps_shutdown_and_queued_start() {
        use core::future::Future;
        use core::task::{Context, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Interrupt),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            CHAIN.stats().set_presence(ChainPresence::Present { chips: 4 });
            seed_voltage(psu_driver, psu, Voltage::from_mv(1000));
            let state = MinerState::Step(Step {
                run: run(OnePlanTuner(Plan {
                    rail: Some(Voltage::from_mv(1100)),
                    frequencies: [None],
                    delay: Duration::from_millis(500),
                })),
            });
            let mut subscription = test_config().0;
            let mut context = Context::from_waker(Waker::noop());
            {
                let mut step =
                    core::pin::pin!(beside_psu(psu, beside_resets([&CHAIN], miner.advance(state, &mut subscription))));
                // The voltage write signals SHUTDOWN and never completes.
                assert!(step.as_mut().poll(&mut context).is_pending());
                // Consume SHUTDOWN and enter the grace period with the write pending.
                assert!(step.as_mut().poll(&mut context).is_pending());
                block_on(psu_driver.mining.stop());
                block_on(psu_driver.mining.start());
                assert!(step.as_mut().poll(&mut context).is_pending());
                assert!(matches!(
                    // The PSU task drops the stuck write one grace period
                    // after the disable queues behind it.
                    block_on(select(
                        step.as_mut(),
                        Timer::after(ubos_psu::COMMAND_GRACE * 5),
                    )),
                    Either::First(None)
                ));
            }
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow().as_slice(),
                    &[Write::Voltage(Voltage::from_mv(1100)), Write::Disable,]
                );
            });
            // The stop and the start sent during the grace are still queued.
            assert!(matches!(
                block_on_with(psu, miner.mining.next_message()),
                Message::Stop
            ));
            assert!(matches!(
                block_on_with(psu, miner.mining.next_message()),
                Message::Start
            ));
        });
    }
}

rusty_fork_test! {
    // A stop queued before the first [`Choose`] cuts the rail again, because
    // the boot cut only logs a failed disable and [`Stopped`] holds until a
    // start.
    #[test]
    fn a_stop_read_in_the_first_choose_cuts_the_rail_again() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            block_on_with(psu, psu_driver.mining.stop());
            let state = MinerState::<OnePlanTuner>::Choose(Choose);
            assert!(matches!(
                block_on_with(psu, miner.advance(state, &mut subscription)),
                Some(MinerState::Stopped(_))
            ));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }
}

/// A stop that reaches the miner in [`Reset`] publishes `Stopped` after the
/// rail cut, whether or not the supply answered the disable.
fn check_stop_after_reset(disable_fails: bool) {
    use crate::MiningState;

    critical_section::with(|_| {
        static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
        static SESSION: AsicSession<1, 1> = AsicSession::new();
        static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
        let resets = ResetLog::default();
        let (runner, mining) = crate::Handle::take();
        let mut states = mining.subscribe();
        let mut subscription = test_config().0;
        let (psu_driver, psu) = test_psu(TestPsu {
            mining: TestMining::of(mining, runner),
            log: &LOG,
            behavior: Cell::new(VoltageWrite::Succeed),
            disable_fails,
        });
        let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
        miner.mining.publish(MiningState::Starting);
        block_on(mining.stop());
        assert_eq!(block_on(states.changed()), MiningState::Starting);
        let state = MinerState::<OnePlanTuner>::Reset(Reset);
        let exercise = async {
            let outcome = miner.advance(state, &mut subscription).await;
            CHAIN.terminate().await.expect("actor terminates");
            outcome
        };
        let run = Chain::new(
            &CHAIN,
            &BMM101_HASHBOARD,
            QuietSerial,
            LoggingResetPin { log: &resets },
            BringUpDriver::new(&[4]),
            NoWork,
            crate::fixture::thermal(),
        )
        .run(crate::fixture::park(), &SESSION);
        let (outcome, result) = block_on_with(psu, join(exercise, run));
        result.expect("actor succeeds");
        assert!(matches!(outcome, Some(MinerState::Stopped(_))));
        assert_eq!(resets.borrow().as_slice(), &[ResetCall::Enter]);
        LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        assert_eq!(block_on(states.changed()), MiningState::Stopped);
    });
}

rusty_fork_test! {
    #[test]
    fn stop_publishes_stopped_after_reset_when_psu_disable_succeeds() {
        check_stop_after_reset(false);
    }

    #[test]
    fn a_rail_cut_does_not_wait_for_a_chain_that_does_not_answer() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            // No task serves the chain, as when its task is parked.
            let cut = block_on_with(
                psu,
                select(
                    miner.cut_rail(),
                    Timer::after(crate::miner::ENTER_RESET_TIMEOUT * 3),
                ),
            );
            assert!(matches!(cut, Either::First(())));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }

    #[test]
    fn stop_publishes_stopped_after_reset_even_if_psu_disable_fails() {
        ubos_events::test_util::install();
        check_stop_after_reset(true);
        let failed = ubos_events::const_fnv1a("psu_disable_failed");
        let causes: std::vec::Vec<u8> = ubos_events::test_util::records_after(0)
            .iter()
            .filter(|record| record.code == failed)
            .map(|record| record.args[0])
            .collect();
        assert_eq!(causes, [ubos_events::Cause::code(ubos_psu::PsuFailure::Timeout)]);
    }

    #[test]
    fn tuning_with_no_tuner_records_one_event_and_holds() {
        ubos_events::test_util::install();
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            // The default configuration has the fixed tuning, which the
            // power ramp does not serve.
            let mut subscription = test_config().0;
            let state = MinerState::<crate::tuner::power_ramp::PowerRampTuner>::Choose(Choose);
            assert!(matches!(
                block_on_with(psu, miner.advance(state, &mut subscription)),
                Some(MinerState::NoTuner(_))
            ));
        });
        assert_eq!(
            ubos_events::test_util::codes_after(0),
            [ubos_events::const_fnv1a("tuner_unavailable")]
        );
    }
}

/// The tunings that [`RecordingTuner`] was asked to plan for. The test
/// that reads it runs in a process of its own.
static PLANNED: std::sync::Mutex<std::vec::Vec<ubos_config::Tuning>> =
    std::sync::Mutex::new(std::vec::Vec::new());

/// A tuner of a machine with three chains that records each tuning and
/// commands nothing.
struct RecordingTuner;

impl MachineTuner<3> for RecordingTuner {
    type PlatformReadings = ();
    type State = ();

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        Some(Self)
    }

    fn step(&mut self, tuning: &ubos_config::Tuning, _: &Readings<3>, (): &()) -> Plan<3> {
        PLANNED
            .lock()
            .expect("no test panics under the lock")
            .push(*tuning);
        Plan {
            rail: None,
            frequencies: [None; 3],
            delay: Duration::from_secs(1),
        }
    }
}

rusty_fork_test! {
    #[test]
    fn a_power_target_reaches_the_tuner_scaled_to_the_present_chains() {
        ubos_events::test_util::install();
        critical_section::with(|_| {
            static A: chain::Handle = chain::Handle::new(HashboardIndex(0), 3);
            static ABSENT: chain::Handle = chain::Handle::new(HashboardIndex(1), 3);
            static B: chain::Handle = chain::Handle::new(HashboardIndex(2), 3);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let present = ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            };
            A.stats().set_presence(present);
            ABSENT.stats().set_presence(ChainPresence::Absent);
            B.stats().set_presence(present);
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&A, &ABSENT, &B]);
            let target = ubos_config::PowerTarget {
                input_power: Power::from_mw(900_000),
                efficiency: BMM101_HASHBOARD.defaults.efficiency,
            };
            let two_thirds = Power::from_mw(600_000);
            let tuning = ubos_config::Tuning::Power(target);
            let (mut subscription, publish) = test_config();
            publish(ubos_config::Config {
                miner: ubos_config::MinerConfig {
                    tuning,
                    allow_failed_chains: true,
                },
                ..crate::fixture::default_config()
            });
            let state = MinerState::Step(Step {
                run: Run {
                    tuner: RecordingTuner,
                    selected: Selected::of(&tuning),
                    failures: 0,
                    pool: PoolWatch::default(),
                },
            });
            assert!(matches!(
                block_on_with(psu, miner.advance(state, &mut subscription)),
                Some(MinerState::Settle(_))
            ));
            let scaled = ubos_config::Tuning::Power(ubos_config::PowerTarget {
                input_power: two_thirds,
                ..target
            });
            assert_eq!(
                PLANNED.lock().expect("no test panics under the lock").as_slice(),
                [scaled]
            );
            assert_eq!(psu_driver.mining.power_target(), Some(two_thirds));

            // The same share at a later step records no second event.
            let readings = miner.readings(None);
            assert_eq!(miner.scaled_tuning(tuning, &readings), scaled);

            // A fixed tuning has no power to scale.
            let fixed = crate::fixture::default_config().miner.tuning;
            assert_eq!(miner.scaled_tuning(fixed, &readings), fixed);

            block_on_with(psu, miner.cut_rail());
            assert_eq!(psu_driver.mining.power_target(), None);
        });
        assert_eq!(
            ubos_events::test_util::codes_after(0),
            [ubos_events::const_fnv1a("tuner_power_target_scaled")]
        );
    }
}

/// The states that the miner gave to the function of the board. The test
/// that reads it runs in a process of its own.
static STATED: std::sync::Mutex<std::vec::Vec<Option<u8>>> =
    std::sync::Mutex::new(std::vec::Vec::new());

/// A tuner of a machine with one chain that states how many steps it made
/// and commands nothing.
struct StatingTuner(u8);

impl MachineTuner<1> for StatingTuner {
    type PlatformReadings = ();
    type State = u8;

    // The miner never reads the list.
    const TUNERS: &'static [TunerInfo] = &[];

    fn select(_: &ubos_config::Tuning, _: &'static HashboardDescriptor) -> Option<Self> {
        Some(Self(0))
    }

    fn step(&mut self, _: &ubos_config::Tuning, _: &Readings<1>, (): &()) -> Plan<1> {
        self.0 += 1;
        Plan {
            rail: None,
            frequencies: [None; 1],
            delay: Duration::from_secs(1),
        }
    }

    fn state(&self) -> Option<u8> {
        Some(self.0)
    }
}

rusty_fork_test! {
    #[test]
    fn the_board_takes_the_state_of_the_tuner_after_a_step_and_none_when_the_run_ends() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: BMM101_HASHBOARD.num_chips,
            });
            seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
            let mut miner = test_miner::<StatingTuner, 1>(psu_driver, psu, [&CHAIN]);
            miner.publish_tuner =
                |state| STATED.lock().expect("no test panics under the lock").push(state);
            let stated = || STATED.lock().expect("no test panics under the lock").clone();
            let mut subscription = test_config().0;
            let step = |tuner| {
                MinerState::Step(Step {
                    run: Run {
                        tuner,
                        selected: fixed_selection(),
                        failures: 0,
                        pool: PoolWatch::default(),
                    },
                })
            };

            assert!(matches!(
                block_on_with(psu, miner.advance(step(StatingTuner(0)), &mut subscription)),
                Some(MinerState::Settle(_))
            ));
            assert_eq!(stated(), [Some(1)]);

            // A stop that is ready ends the run before another step.
            block_on_with(psu, psu_driver.mining.stop());
            assert!(matches!(
                block_on_with(psu, miner.advance(step(StatingTuner(1)), &mut subscription)),
                Some(MinerState::Stopped(_))
            ));
            assert_eq!(stated(), [Some(1), None]);
        });
    }
}

/// A miner of three chains at a tuner step, where the chain in the middle
/// is absent and the config allows a failed chain or not. Returns the
/// state after the step with the status the miner published and whether
/// the step cut the rail.
fn step_with_a_failed_chain(
    allow_failed_chains: bool,
) -> (
    Option<MinerState<RecordingTuner>>,
    Option<MiningState>,
    bool,
) {
    static A: chain::Handle = chain::Handle::new(HashboardIndex(0), 3);
    static FAILED: chain::Handle = chain::Handle::new(HashboardIndex(1), 3);
    static B: chain::Handle = chain::Handle::new(HashboardIndex(2), 3);
    static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
    let (psu_driver, psu) = test_psu(TestPsu {
        mining: mining_handle(),
        log: &LOG,
        disable_fails: false,
        behavior: Cell::new(VoltageWrite::Succeed),
    });
    let present = ChainPresence::Present {
        chips: BMM101_HASHBOARD.num_chips,
    };
    A.stats().set_presence(present);
    FAILED.stats().set_presence(ChainPresence::Absent);
    B.stats().set_presence(present);
    seed_voltage(psu_driver, psu, BMM101_HASHBOARD.max_rail_voltage());
    let mut miner = test_miner(psu_driver, psu, [&A, &FAILED, &B]);
    let (mut subscription, publish) = test_config();
    let default = crate::fixture::default_config();
    publish(ubos_config::Config {
        miner: ubos_config::MinerConfig {
            allow_failed_chains,
            ..default.miner
        },
        ..default
    });
    let state = MinerState::Step(Step {
        run: run(RecordingTuner),
    });
    let next = block_on_with(psu, miner.advance(state, &mut subscription));
    let cut = LOG.lock(|log| log.borrow().contains(&Write::Disable));
    (next, psu_driver.mining.state(), cut)
}

rusty_fork_test! {
    #[test]
    fn two_of_three_chains_present_stop_the_machine() {
        ubos_events::test_util::install();
        critical_section::with(|_| {
            let (next, status, cut) = step_with_a_failed_chain(false);
            assert!(matches!(next, Some(MinerState::Stopped(_))));
            assert_eq!(status, Some(MiningState::ChainFailed));
            assert!(cut);
        });
        assert_eq!(
            ubos_events::test_util::codes_after(0),
            [ubos_events::const_fnv1a("chain_failed")]
        );
    }

    #[test]
    fn two_of_three_chains_present_mine_when_the_config_allows_it() {
        critical_section::with(|_| {
            let (next, status, cut) = step_with_a_failed_chain(true);
            assert!(matches!(next, Some(MinerState::Settle(_))));
            // The status does not change, so the miner publishes none.
            assert_eq!(status, None);
            assert!(!cut);
        });
    }

    #[test]
    fn a_start_ends_the_stop_for_a_failed_chain() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let stopped = MinerState::Stopped(Stopped::while_chain_failed());
            assert_eq!(stopped.mining_state(), MiningState::ChainFailed);
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn a_start_under_the_dangerous_flag_ends_the_report_of_a_failed_chain() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_dangerous(true);
            let stopped = MinerState::Stopped(Stopped::while_chain_failed());
            assert_eq!(stopped.mining_state(), MiningState::ChainFailed);
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert_eq!(psu_driver.mining.state(), Some(MiningState::Stopped));
            thermal.publish_dangerous(false);
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }
}

/// Exercise the production policy with a shorter delay between steps.
struct LiveTuner(crate::tuner::fixed::FixedTuner);
impl MachineTuner<1> for LiveTuner {
    type PlatformReadings = ();
    type State = ();

    const TUNERS: &'static [TunerInfo] =
        <crate::tuner::fixed::FixedTuner as MachineTuner<1>>::TUNERS;

    fn select(tuning: &ubos_config::Tuning, board: &'static HashboardDescriptor) -> Option<Self> {
        <crate::tuner::fixed::FixedTuner as MachineTuner<1>>::select(tuning, board).map(Self)
    }

    fn step(&mut self, tuning: &ubos_config::Tuning, readings: &Readings<1>, (): &()) -> Plan<1> {
        Plan {
            delay: Duration::from_millis(1),
            ..MachineTuner::step(&mut self.0, tuning, readings, &())
        }
    }
}

/// The tuner the default configuration selects, as the mining loop
/// records it. Every tuner in this file serves that variant.
fn fixed_selection() -> Selected {
    Selected::of(&crate::fixture::default_config().miner.tuning)
}

/// A configuration whose fixed target is `frequency` at `voltage`.
fn fixed_config(frequency: Frequency, voltage: Voltage) -> ubos_config::Config {
    ubos_config::Config {
        miner: ubos_config::MinerConfig {
            tuning: ubos_config::Tuning::Fixed(ubos_config::FrequencyVoltageTarget {
                frequency,
                voltage,
            }),
            allow_failed_chains: false,
        },
        ..crate::fixture::default_config()
    }
}

rusty_fork_test! {
    #[test]
    fn live_frequency_and_voltage_edits_do_not_cut_power() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            static SESSION: AsicSession<1, 1> = AsicSession::new();
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let board = &BMM101_HASHBOARD;
            let safe = board.chip.frequency_range.min();
            CHAIN.stats().set_presence(ChainPresence::Present {
                chips: board.num_chips,
            });
            CHAIN.stats().set_frequency(safe);
            seed_voltage(psu_driver, psu, board.max_rail_voltage());
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let state = MinerState::Step(Step {
                run: run(LiveTuner(crate::tuner::fixed::FixedTuner::new(board))),
            });
            let (mut subscription, publish) = test_config();
            let mut frequency = safe;
            let mut voltage = board.max_rail_voltage();
            publish(fixed_config(frequency, voltage));
            let exercise = async {
                assert!(drive(&mut miner, state, &mut subscription).await.is_none());
                CHAIN.terminate().await.expect("actor terminates");
            };
            let edit = async {
                Timer::after(Duration::from_millis(1)).await;
                frequency = Frequency::from_mhz(75);
                publish(fixed_config(frequency, voltage));
                core::future::poll_fn(|_| {
                    if CHAIN.stats().frequency() == Frequency::from_mhz(75) {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                LOG.lock(|log| assert!(!log.borrow().contains(&Write::Disable)));
                voltage = Voltage::from_mv(voltage.mv() - 100);
                publish(fixed_config(frequency, voltage));
                core::future::poll_fn(|_| {
                    if psu.handle.commanded_voltage() == Some(voltage) {
                        core::task::Poll::Ready(())
                    } else {
                        core::task::Poll::Pending
                    }
                })
                .await;
                LOG.lock(|log| assert!(!log.borrow().contains(&Write::Disable)));
                psu_driver.mining.shutdown();
            };
            let driver = BringUpDriver {
                plan_log: Some((0, &LOG)),
                ..BringUpDriver::new(&[4])
            };
            let run = Chain::new(&CHAIN, board, QuietSerial, crate::fixture::NoResetPin, driver, NoWork, crate::fixture::thermal()).run(crate::fixture::park(), &SESSION);
            match block_on_with(
                psu,
                select(
                    join3(exercise, edit, run),
                    Timer::after(Duration::from_millis(500)),
                ),
            ) {
                Either::First(((), (), result)) => result.expect("actor succeeds"),
                Either::Second(()) => panic!("live target timed out"),
            }
            LOG.lock(|log| {
                assert_eq!(
                    log.borrow()
                        .iter()
                        .filter(|entry| **entry == Write::Disable)
                        .count(),
                    1
                );
            });
            assert_eq!(CHAIN.stats().frequency(), Frequency::from_mhz(75));
        });
    }
}

rusty_fork_test! {
    #[test]
    fn shutdown_has_priority_over_stop_in_every_state() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let states: [MinerState<OnePlanTuner>; 8] = [
                MinerState::Reset(Reset),
                MinerState::WaitForPool(WaitForPool),
                MinerState::Enable(Enable),
                MinerState::ExitReset(ExitReset),
                MinerState::BringUp(BringUp),
                MinerState::AwaitTemperature(AwaitTemperature),
                MinerState::StartWork(StartWork),
                MinerState::Recover(Recover),
            ];
            for state in states {
                psu_driver.mining.shutdown();
                block_on_with(psu, psu_driver.mining.stop());
                assert!(block_on_with(psu, miner.advance(state, &mut subscription)).is_none());
                assert!(matches!(
                    block_on_with(psu, miner.mining.next_message()),
                    Message::Stop
                ));
            }
        });
    }
}

rusty_fork_test! {
    #[test]
    fn pool_watch_reports_loss_only_after_an_uninterrupted_grace() {
        let grace = Duration::from_secs(60);
        let start = Instant::from_secs(1_000);
        let mut watch = PoolWatch::default();
        assert!(!watch.observe(true, start, grace));
        assert!(!watch.observe(false, start, grace));
        assert!(!watch.observe(false, start + Duration::from_secs(59), grace));
        // A job in between restarts the count.
        assert!(!watch.observe(true, start + Duration::from_secs(59), grace));
        assert!(!watch.observe(false, start + Duration::from_secs(60), grace));
        assert!(!watch.observe(false, start + Duration::from_secs(119), grace));
        assert!(watch.observe(false, start + Duration::from_secs(120), grace));
    }
}

rusty_fork_test! {
    #[test]
    fn the_dangerous_flag_stops_a_state_and_its_clearing_alone_starts_over() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_dangerous(true);
            let stopped = block_on_with(
                psu,
                miner.advance(MinerState::Enable(Enable), &mut subscription),
            )
            .expect("a flag does not stop the machine");
            assert!(matches!(stopped, MinerState::Stopped(_)));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));

            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            thermal.publish_dangerous(false);
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn the_manager_cannot_start_a_machine_the_flag_holds() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_dangerous(true);
            let stopped = MinerState::Stopped(Stopped::until_start());
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(held.as_mut().poll(&mut context).is_pending());
            thermal.publish_dangerous(false);
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn a_clear_flag_does_not_start_a_machine_the_manager_holds() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_dangerous(true);
            let stopped = MinerState::Stopped(Stopped::while_dangerous());
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            // The manager stops while only the flag holds the machine.
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Stop).is_ok());
            assert!(held.as_mut().poll(&mut context).is_pending());
            thermal.publish_dangerous(false);
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn the_missing_flag_stops_a_step_and_a_settle_and_its_clearing_starts_over() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            let watching: [MinerState<OnePlanTuner>; 2] = [
                MinerState::Step(Step { run: run(one_plan()) }),
                MinerState::Settle(Settle {
                    run: run(one_plan()),
                    until: Instant::now() + Duration::from_secs(60),
                }),
            ];
            for state in watching {
                thermal.publish_missing_control(true);
                let stopped = block_on_with(psu, miner.advance(state, &mut subscription))
                    .expect("a flag does not stop the machine");
                assert!(matches!(stopped, MinerState::Stopped(_)));
                assert_eq!(psu_driver.mining.state(), Some(MiningState::NoTemperature));

                {
                    let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
                    let mut context = Context::from_waker(Waker::noop());
                    assert!(held.as_mut().poll(&mut context).is_pending());
                    thermal.publish_missing_control(false);
                    assert!(matches!(
                        held.as_mut().poll(&mut context),
                        Poll::Ready(Some(MinerState::Choose(_)))
                    ));
                }
                assert_eq!(psu_driver.mining.state(), Some(MiningState::Stopped));
            }
        });
    }

    #[test]
    fn the_missing_flag_does_not_stop_a_settle_while_a_chain_is_parked() {
        use core::future::Future;
        use core::task::{Context, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            let settle = MinerState::Settle(Settle {
                run: run(one_plan()),
                until: Instant::now() + Duration::from_secs(60),
            });
            CHAIN.set_parked(true);
            thermal.publish_missing_control(true);
            let mut mining = core::pin::pin!(miner.advance(settle, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(mining.as_mut().poll(&mut context).is_pending());
            // The chain gives a die after the park, inside the grace.
            CHAIN.set_parked(false);
            thermal.publish_missing_control(false);
            assert!(mining.as_mut().poll(&mut context).is_pending());
        });
    }

    #[test]
    fn the_missing_flag_after_a_short_park_does_not_stop_this_state_or_the_next() {
        use core::future::Future;
        use core::task::{Context, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            // The park ends before thermal sets the flag.
            CHAIN.set_parked(true);
            CHAIN.set_parked(false);
            thermal.publish_missing_control(true);
            let mut context = Context::from_waker(Waker::noop());
            // Each state has a wait of its own for the flag.
            for _ in 0..2 {
                let settle = MinerState::Settle(Settle {
                    run: run(one_plan()),
                    until: Instant::now() + Duration::from_secs(60),
                });
                let mut mining = core::pin::pin!(miner.advance(settle, &mut subscription));
                assert!(mining.as_mut().poll(&mut context).is_pending());
            }
        });
    }

    #[test]
    fn a_park_holds_the_missing_flag_for_the_grace_after_its_end_and_no_longer() {
        use crate::miner::temperature::{PARK_GRACE as grace, held_until};
        let ended = Instant::from_secs(100);
        assert_eq!(held_until(None, ended), None, "no chain had a park");
        assert_eq!(held_until(Some(ended), ended), Some(ended + grace));
        let last = ended + grace - Duration::from_ticks(1);
        assert_eq!(held_until(Some(ended), last), Some(ended + grace));
        assert_eq!(held_until(Some(ended), ended + grace), None);
    }

    #[test]
    fn the_missing_flag_does_not_stop_a_state_before_the_wait_for_the_temperature() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            // The flag of a board whose chips measure the temperature is
            // set while the rail is off.
            thermal.publish_missing_control(true);
            assert!(matches!(
                block_on_with(psu, beside_resets([&CHAIN], miner.advance(MinerState::Reset(Reset), &mut subscription))),
                Some(MinerState::WaitForPool(_))
            ));
            let before: [MinerState<OnePlanTuner>; 5] = [
                MinerState::WaitForPool(WaitForPool),
                MinerState::Enable(Enable),
                MinerState::ExitReset(ExitReset),
                MinerState::BringUp(BringUp),
                MinerState::AwaitTemperature(AwaitTemperature),
            ];
            assert!(before.iter().all(|state| !state.watches_temperature()));
        });
    }

    #[test]
    fn a_stop_from_the_manager_ignores_the_missing_flag() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_missing_control(true);
            let stopped = MinerState::Stopped(Stopped::until_start());
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn the_wait_for_the_temperature_passes_when_the_flag_clears() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_missing_control(true);
            let waiting = MinerState::AwaitTemperature(AwaitTemperature);
            let mut held = core::pin::pin!(miner.advance(waiting, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            thermal.publish_missing_control(false);
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::StartWork(_)))
            ));
        });
    }

    #[test]
    fn a_start_ends_the_stop_for_a_missing_temperature() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            // The rail of a board whose chips measure the temperature is
            // off, so no reading clears the flag.
            thermal.publish_missing_control(true);
            let stopped = MinerState::Stopped(Stopped::while_no_temperature());
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn the_wait_for_the_temperature_stops_after_the_grace() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_missing_control(true);
            let waiting = MinerState::AwaitTemperature(AwaitTemperature);
            let stopped = block_on_with(psu, miner.advance(waiting, &mut subscription));
            assert!(matches!(stopped, Some(MinerState::Stopped(_))));
            assert_eq!(psu_driver.mining.state(), Some(MiningState::NoTemperature));
            LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));
        });
    }

    #[test]
    fn a_clear_flag_ends_the_hold_and_reports_stopped_while_the_manager_holds() {
        use core::future::Future;
        use core::task::{Context, Poll, Waker};
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let thermal = thermal_runner();
            thermal.publish_missing_control(true);
            let stopped = MinerState::Stopped(Stopped::while_no_temperature());
            miner.mining.publish(stopped.mining_state());
            let mut held = core::pin::pin!(miner.advance(stopped, &mut subscription));
            let mut context = Context::from_waker(Waker::noop());
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Stop).is_ok());
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert_eq!(psu_driver.mining.state(), Some(MiningState::NoTemperature));
            thermal.publish_missing_control(false);
            assert!(held.as_mut().poll(&mut context).is_pending());
            assert_eq!(psu_driver.mining.state(), Some(MiningState::Stopped));
            assert!(crate::control::COMMAND_CHANNEL.try_send(Message::Start).is_ok());
            assert!(matches!(
                held.as_mut().poll(&mut context),
                Poll::Ready(Some(MinerState::Choose(_)))
            ));
        });
    }

    #[test]
    fn the_wait_for_a_stopped_miner_returns_on_no_temperature() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            miner.mining.publish(MiningState::Running);
            let (stopped, ()) = block_on_with(
                psu,
                join(
                    psu_driver.mining.wait_stopped(Duration::from_secs(1)),
                    async { miner.mining.publish(MiningState::NoTemperature) },
                ),
            );
            assert!(stopped);
        });
    }

    #[test]
    fn a_rail_cut_tells_thermal_to_forget_its_chains() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                disable_fails: false,
                behavior: Cell::new(VoltageWrite::Succeed),
            });
            let mut miner = test_miner::<OnePlanTuner, 1>(psu_driver, psu, [&CHAIN]);
            let thermal = thermal_runner();
            let _ = thermal.take_forget_chains();
            block_on_with(psu, miner.cut_rail());
            assert!(thermal.take_forget_chains());
        });
    }
}

fn one_plan() -> OnePlanTuner {
    OnePlanTuner(Plan {
        rail: None,
        frequencies: [None; 1],
        delay: Duration::from_secs(1),
    })
}

fn a_job() -> stratum_client::WorkAssignment {
    stratum_client::WorkAssignment {
        assignment_id: 1,
        prev_hash: [0x11; 32],
        merkle_root: [0x33; 32],
        target: [0x22; 32],
        version: 0x2000_0000,
        version_mask: 0,
        nbits: 0x1705_c739,
        ntime: 0x6000_0000,
    }
}

rusty_fork_test! {
    #[test]
    fn the_pool_wait_holds_until_a_slot_holds_a_job_and_cuts_the_rail_on_stop() {
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static SESSION: AsicSession<1, 1> = AsicSession::new();
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let waiting = || MinerState::<OnePlanTuner>::WaitForPool(WaitForPool);
            let resets = ResetLog::default();
            let exercise = async {
                // No job: the wait is still pending after several polls.
                let pending = select(
                    miner.advance(waiting(), &mut subscription),
                    Timer::after(POOL_POLL_PERIOD * 3),
                )
                .await;
                assert!(matches!(pending, Either::Second(())));
                LOG.lock(|log| assert!(log.borrow().is_empty()));

                SESSION.pool_handle(0).publish_work(a_job());
                let outcome = miner.advance(waiting(), &mut subscription).await;
                assert!(matches!(outcome, Some(MinerState::Enable(_))));
                LOG.lock(|log| assert!(log.borrow().is_empty()));

                SESSION.pool_handle(0).clear_work();
                psu_driver.mining.stop().await;
                let outcome = miner.advance(waiting(), &mut subscription).await;
                assert!(matches!(outcome, Some(MinerState::Stopped(_))));
                assert_eq!(resets.borrow().as_slice(), &[ResetCall::Enter]);
                LOG.lock(|log| assert_eq!(log.borrow().as_slice(), &[Write::Disable]));

                CHAIN.terminate().await.expect("actor terminates");
            };
            let run = Chain::new(&CHAIN, &BMM101_HASHBOARD, QuietSerial, LoggingResetPin { log: &resets }, BringUpDriver::new(&[4]), RatioScheduler::<1>::new(), crate::fixture::thermal()).run(crate::fixture::park(), &SESSION);
            let outcome = block_on_with(
                psu,
                select(join(exercise, run), Timer::after(Duration::from_secs(10))),
            );
            let Either::First(((), result)) = outcome else {
                panic!("pool wait timed out")
            };
            result.expect("actor succeeds");
        });
    }
}

/// The fee slot of the two-slot session the fee wait test runs, after its
/// one operator slot.
const FEE_POOL_SLOT: usize = 1;

rusty_fork_test! {
    #[test]
    fn the_pool_wait_ignores_a_fee_job_and_opens_on_an_operator_job() {
        if !DEVFEE {
            return;
        }
        critical_section::with(|_| {
            static CHAIN: chain::Handle = chain::Handle::new(HashboardIndex(0), 1);
            static SESSION: AsicSession<2, 1> = AsicSession::new();
            static LOG: HardwareLog = Mutex::new(RefCell::new(heapless::Vec::new()));
            let (psu_driver, psu) = test_psu(TestPsu {
                mining: mining_handle(),
                log: &LOG,
                behavior: Cell::new(VoltageWrite::Succeed),
                disable_fails: false,
            });
            let mut miner = test_miner(psu_driver, psu, [&CHAIN]);
            let mut subscription = test_config().0;
            let waiting = || MinerState::<OnePlanTuner>::WaitForPool(WaitForPool);
            let exercise = async {
                // Only the fee pool holds a job: the wait stays pending, so
                // the rail stays off and no work reaches the chains.
                SESSION
                    .pool_handle(FEE_POOL_SLOT)
                    .publish_work(a_job());
                let pending = select(
                    miner.advance(waiting(), &mut subscription),
                    Timer::after(POOL_POLL_PERIOD * 3),
                )
                .await;
                assert!(matches!(pending, Either::Second(())));
                LOG.lock(|log| assert!(log.borrow().is_empty()));

                // The operator pool holds one too: the wait ends.
                SESSION.pool_handle(0).publish_work(a_job());
                let outcome = miner.advance(waiting(), &mut subscription).await;
                assert!(matches!(outcome, Some(MinerState::Enable(_))));

                CHAIN.terminate().await.expect("actor terminates");
            };
            let run = Chain::new(&CHAIN, &BMM101_HASHBOARD, QuietSerial, crate::fixture::NoResetPin, BringUpDriver::new(&[4]), FeeScheduler::<2>::new(20), crate::fixture::thermal()).run(crate::fixture::park(), &SESSION);
            let outcome = block_on_with(
                psu,
                select(join(exercise, run), Timer::after(Duration::from_secs(10))),
            );
            let Either::First(((), result)) = outcome else {
                panic!("pool wait timed out")
            };
            result.expect("actor succeeds");
        });
    }
}

rusty_fork_test! {
    // The declared edges are sound: every state is reachable from [`Choose`]
    // and has a path of its own edges back to it, so no state is one that
    // only a stop can leave.
    #[test]
    fn every_state_is_reachable_and_leads_back_to_choose() {
        type TestContext = Context<'static, OnePlanTuner, ubos_psu::BmmPsu, 1>;
        assert_eq!(
            transitions::check::<MinerState<OnePlanTuner>, TestContext>(
                <Choose as transitions::Named>::NAME
            ),
            Ok(())
        );
    }
}
