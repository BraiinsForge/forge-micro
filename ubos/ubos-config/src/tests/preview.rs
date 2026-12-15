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

//! Tests for the network preview machine.

extern crate std;

use core::convert::Infallible;
use core::future::Future;
use core::num::NonZeroU32;
use core::pin::pin;
use core::task::{Context as Task, Waker};
use embassy_futures::block_on;
use embassy_time::MockDriver;
use rusty_fork::rusty_fork_test;
use transitions::{State, check};
use ubos_core::units::{Efficiency, Power, Temperature};
use ubos_events::{const_fnv1a, test_util};

use super::{CONFIRM_WINDOW, Context, Pending, PendingNext, PreviewState, Settled, SettledNext};
use crate::storage::CONFIG_KEY;
use crate::tests_fixture::{DEFAULTS, default_config};
use crate::tests_memory::Memory;
use crate::{
    Config, DefaultTuning, FanMode, Handle, Message, MinerConfig, NetworkConfig, NetworkMode,
    PowerTarget, Runner, StagedConfig, Tuning, decode_blob,
};

const TUNING_CHANGED_POWER: u32 = const_fnv1a("tuning_changed_power");
const SAVE_FAILED: u32 = const_fnv1a("config_save_failed");
const CHANGE_DROPPED: u32 = const_fnv1a("config_change_dropped");
const NETWORK_PREVIEWED: u32 = const_fnv1a("network_previewed");
const POOL_CHANGED: u32 = const_fnv1a("config_pool_changed");
const COOLING_CHANGED: u32 = const_fnv1a("config_cooling_changed");
const THERMAL_CHANGED: u32 = const_fnv1a("config_thermal_changed");
const CREDENTIALS_CHANGED: u32 = const_fnv1a("config_credentials_changed");

/// A power target that differs from the tuning of the defaults.
const OTHER_TARGET: PowerTarget = PowerTarget {
    input_power: Power::from_mw(44_000),
    efficiency: Efficiency::from_mj_per_th(NonZeroU32::new(40_000).expect("nonzero")),
};

// Every state is reachable from `Settled` and has a path back to it.
#[test]
fn declared_edges_are_sound() {
    assert_eq!(
        check::<PreviewState, Context<'static, Memory>>("Settled"),
        Ok(())
    );
}

/// A context over an empty store, with the defaults as the committed
/// configuration.
fn context(runner: &Runner) -> Context<'_, Memory> {
    Context {
        runner,
        storage: Memory::default(),
        committed: default_config(),
        defaults: &DEFAULTS,
        default_tuning: DefaultTuning::Fixed,
    }
}

/// A static network whose address ends in `host`, so two previews in
/// one test differ.
fn static_network(host: u8) -> NetworkConfig {
    NetworkConfig {
        mode: NetworkMode::Static {
            address: [192, 168, 1, host],
            prefix_len: 24,
            gateway: [192, 168, 1, 1],
            dns: heapless::Vec::new(),
        },
        ..NetworkConfig::default()
    }
}

/// The network of the stored configuration, or `None` when the store
/// holds no configuration.
fn stored_network(context: &Context<'_, Memory>) -> Option<NetworkConfig> {
    let record = context.storage.records.get(&CONFIG_KEY)?;
    let config = decode_blob::<Infallible>(record).expect("BUG: the stored record must decode");
    Some(config.network)
}

/// The handle and the runner of this process, with the clock at zero.
fn take() -> (Runner, Handle) {
    MockDriver::get().reset();
    Handle::take(&crate::tests_fixture::INFO)
}

/// Send `message` to the state that runs next.
fn send(handle: Handle, message: Message) {
    assert!(handle.try_send(message), "the command channel has room");
}

/// A preview of `network` that waits for its confirm, with its publish
/// already read from `live`.
fn pending(
    network: NetworkConfig,
    runner: &Runner,
    live: &mut crate::NetworkSubscription,
) -> Pending {
    let pending = Pending::arm(network.clone(), runner);
    assert_eq!(live.try_changed(), Some(network));
    pending
}

rusty_fork_test! {
    // A change that asks for a confirm reaches the live stack and the
    // pending status, and the store stays as it was.
    #[test]
    fn settled_previews_a_change_without_storing_it() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let network = static_network(50);

        send(handle, Message::ApplyNetwork { network: network.clone(), confirm: true });
        let next = block_on(Settled.run(&mut context));

        assert!(matches!(next, SettledNext::Preview(_)));
        assert_eq!(live.try_changed(), Some(network));
        assert_eq!(stored_network(&context), None);
        assert_eq!(context.committed.network, NetworkConfig::default());
        assert_eq!(handle.pending_seconds_remaining(), CONFIRM_WINDOW.as_secs());
        assert_eq!(handle.pending_mode_is_static(), Some(true));
    }

    #[test]
    fn a_preview_records_its_event() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);

        send(
            handle,
            Message::ApplyNetwork { network: static_network(50), confirm: true },
        );
        block_on(Settled.run(&mut context));

        assert_eq!(test_util::codes_after(0), [NETWORK_PREVIEWED]);
    }

    // A change without a confirm is stored and published at once.
    #[test]
    fn settled_applies_a_change_that_asks_for_no_confirm() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let network = static_network(50);

        send(handle, Message::ApplyNetwork { network: network.clone(), confirm: false });
        let next = block_on(Settled.run(&mut context));

        assert!(matches!(next, SettledNext::Stay(_)));
        assert_eq!(live.try_changed(), Some(network.clone()));
        assert_eq!(stored_network(&context), Some(network.clone()));
        assert_eq!(block_on(handle.current()).network, network);
        assert_eq!(handle.pending_mode_is_static(), None);
    }

    // A confirm and a revert with nothing pending change nothing.
    #[test]
    fn settled_ignores_a_confirm_and_a_revert() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();

        for message in [Message::ConfirmNetwork, Message::RevertNetwork] {
            send(handle, message);
            let next = block_on(Settled.run(&mut context));
            assert!(matches!(next, SettledNext::Stay(_)));
        }

        assert_eq!(live.try_changed(), None);
        assert_eq!(stored_network(&context), None);
    }

    // A config update is stored and published as the committed config.
    #[test]
    fn settled_stores_an_update() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let new = Config {
            network: static_network(60),
            ..default_config()
        };

        send(handle, Message::Update(new.clone()));
        let next = block_on(Settled.run(&mut context));

        assert!(matches!(next, SettledNext::Stay(_)));
        assert_eq!(stored_network(&context), Some(new.network.clone()));
        assert_eq!(block_on(handle.current()), new);
        assert_eq!(context.committed, new);
    }

    // The tuning events tell the operator that the miner follows a new
    // target, so an update of another section records none.
    #[test]
    fn an_update_that_keeps_the_tuning_records_no_tuning_event() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);
        let new = Config {
            network: static_network(60),
            ..default_config()
        };

        send(handle, Message::Update(new));
        block_on(Settled.run(&mut context));

        assert_eq!(test_util::codes_after(0), [0u32; 0]);
    }

    // Each section has its own event, so a changed fan mode names the
    // cooling section only.
    #[test]
    fn an_update_records_one_event_for_each_changed_section() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut new = default_config();
        new.cooling.mode = match new.cooling.mode {
            FanMode::Fixed => FanMode::Auto,
            FanMode::Auto => FanMode::Fixed,
        };

        send(handle, Message::Update(new));
        block_on(Settled.run(&mut context));

        assert_eq!(test_util::codes_after(0), [COOLING_CHANGED]);
    }

    #[test]
    fn an_update_of_pool_thermal_and_credentials_records_each() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut new = default_config();
        new.pool.clear();
        new.thermal.cooldown_temp = Temperature::from_celsius(50);
        new.api.username.clear();

        send(handle, Message::Update(new));
        block_on(Settled.run(&mut context));

        assert_eq!(
            test_util::codes_after(0),
            [POOL_CHANGED, THERMAL_CHANGED, CREDENTIALS_CHANGED]
        );
    }

    #[test]
    fn an_update_of_the_tuning_records_its_event() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);
        let new = Config {
            miner: MinerConfig {
                tuning: Tuning::Power(OTHER_TARGET),
                allow_failed_chains: false,
            },
            ..default_config()
        };

        send(handle, Message::Update(new));
        block_on(Settled.run(&mut context));

        assert_eq!(test_util::codes_after(0), [TUNING_CHANGED_POWER]);
    }

    // A factory reset stores the defaults and publishes their network.
    #[test]
    fn settled_resets_to_the_defaults() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        context.committed.network = static_network(60);
        let mut live = handle.subscribe_network();

        send(handle, Message::FactoryReset);
        let next = block_on(Settled.run(&mut context));

        assert!(matches!(next, SettledNext::Stay(_)));
        assert_eq!(live.try_changed(), Some(NetworkConfig::default()));
        assert_eq!(stored_network(&context), Some(NetworkConfig::default()));
        assert_eq!(context.committed, default_config());
    }

    // A confirm stores the preview, and the live stack gets no second
    // publish of the network it already holds.
    #[test]
    fn pending_stores_the_preview_on_a_confirm() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let network = static_network(50);
        let state = pending(network.clone(), &runner, &mut live);

        send(handle, Message::ConfirmNetwork);
        let next = block_on(state.run(&mut context));

        assert!(matches!(next, PendingNext::Confirm(_)));
        assert_eq!(live.try_changed(), None);
        assert_eq!(stored_network(&context), Some(network.clone()));
        assert_eq!(block_on(handle.current()).network, network);
        assert_eq!(handle.pending_seconds_remaining(), 0);
    }

    // A revert puts the committed network back on the live stack and
    // stores nothing.
    #[test]
    fn pending_restores_the_committed_network_on_a_revert() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);

        send(handle, Message::RevertNetwork);
        let next = block_on(state.run(&mut context));

        assert!(matches!(next, PendingNext::Revert(_)));
        assert_eq!(live.try_changed(), Some(NetworkConfig::default()));
        assert_eq!(stored_network(&context), None);
        assert_eq!(handle.pending_seconds_remaining(), 0);
    }

    // A preview that nobody confirms reverts when its window ends.
    #[test]
    fn pending_reverts_when_the_window_ends() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);

        MockDriver::get().advance(CONFIRM_WINDOW);
        let next = block_on(state.run(&mut context));

        assert!(matches!(next, PendingNext::Expire(_)));
        assert_eq!(live.try_changed(), Some(NetworkConfig::default()));
        assert_eq!(stored_network(&context), None);
        assert_eq!(handle.pending_mode_is_static(), None);
    }

    // A second preview replaces the first and starts a new window, and
    // the committed network stays the one a revert goes back to.
    #[test]
    fn pending_takes_a_second_preview() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);
        let second = static_network(51);
        let elapsed = CONFIRM_WINDOW / 2;

        MockDriver::get().advance(elapsed);
        send(handle, Message::ApplyNetwork { network: second.clone(), confirm: true });
        let next = block_on(state.run(&mut context));

        let PendingNext::Supersede(state) = next else {
            panic!("a second preview must replace the first");
        };
        assert_eq!(state.network, second);
        assert_eq!(live.try_changed(), Some(second));
        assert_eq!(stored_network(&context), None);
        assert_eq!(context.committed.network, NetworkConfig::default());
        assert_eq!(handle.pending_seconds_remaining(), CONFIRM_WINDOW.as_secs());
    }

    // A change without a confirm replaces the preview and is stored.
    #[test]
    fn pending_applies_a_change_that_asks_for_no_confirm() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);
        let network = static_network(51);

        send(handle, Message::ApplyNetwork { network: network.clone(), confirm: false });
        let next = block_on(state.run(&mut context));

        assert!(matches!(next, PendingNext::Apply(_)));
        assert_eq!(live.try_changed(), Some(network.clone()));
        assert_eq!(stored_network(&context), Some(network));
        assert_eq!(handle.pending_seconds_remaining(), 0);
    }

    // A config update inside the window stores the committed network
    // and leaves the preview armed.
    #[test]
    fn pending_keeps_the_preview_out_of_an_update() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let preview = static_network(50);
        let state = pending(preview.clone(), &runner, &mut live);
        let new = default_config();

        send(handle, Message::Update(new.clone()));
        let next = block_on(state.run(&mut context));

        let PendingNext::Stay(state) = next else {
            panic!("an update must leave the preview pending");
        };
        assert_eq!(state.network, preview);
        assert_eq!(live.try_changed(), None);
        assert_eq!(stored_network(&context), Some(new.network));
        assert_eq!(handle.pending_mode_is_static(), Some(true));
    }

    // A factory reset drops the preview and publishes the default
    // network.
    #[test]
    fn pending_drops_the_preview_on_a_factory_reset() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);

        send(handle, Message::FactoryReset);
        let next = block_on(state.run(&mut context));

        assert!(matches!(next, PendingNext::Reset(_)));
        assert_eq!(live.try_changed(), Some(NetworkConfig::default()));
        assert_eq!(stored_network(&context), Some(NetworkConfig::default()));
        assert_eq!(handle.pending_seconds_remaining(), 0);
    }

    // A downgrade ends the machine's work for good, so the preview it
    // leaves behind must not report a countdown.
    #[test]
    fn pending_clears_its_status_before_a_downgrade() {
        let (runner, handle) = take();
        let mut context = context(&runner);
        let mut live = handle.subscribe_network();
        let state = pending(static_network(50), &runner, &mut live);
        assert_eq!(handle.pending_seconds_remaining(), CONFIRM_WINDOW.as_secs());

        send(handle, Message::Downgrade(StagedConfig::Unrecognized));
        // The state never returns, so one poll runs it to its wait.
        let mut run = pin!(state.run(&mut context));
        assert!(run.as_mut().poll(&mut Task::from_waker(Waker::noop())).is_pending());

        assert_eq!(handle.pending_seconds_remaining(), 0);
        assert_eq!(handle.pending_mode_is_static(), None);
    }

    // A store that fails keeps the update live, so the event is the only
    // sign that a reboot loses it.
    #[test]
    fn a_failed_store_records_the_save_event() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);
        context.storage.unwritable = Some(CONFIG_KEY);

        send(handle, Message::Update(default_config()));
        block_on(Settled.run(&mut context));

        assert_eq!(test_util::codes_after(0), [SAVE_FAILED]);
    }

    #[test]
    fn the_changes_after_a_downgrade_record_one_drop() {
        test_util::install();
        let (runner, handle) = take();
        let mut context = context(&runner);

        send(handle, Message::Downgrade(StagedConfig::Unrecognized));
        let mut run = pin!(Settled.run(&mut context));
        let mut task = Task::from_waker(Waker::noop());
        assert!(run.as_mut().poll(&mut task).is_pending());
        for _ in 0..2 {
            assert!(handle.try_send(Message::Update(default_config())));
            assert!(run.as_mut().poll(&mut task).is_pending());
        }

        let drops = test_util::codes_after(0)
            .into_iter()
            .filter(|&code| code == CHANGE_DROPPED)
            .count();
        assert_eq!(drops, 1);
    }
}
