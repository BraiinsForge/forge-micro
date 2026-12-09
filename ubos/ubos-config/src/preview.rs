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

//! The network preview as a state machine on the `transitions` crate.
//!
//! A network change that the operator must confirm reaches the live
//! stack as a preview, and it is stored only on the confirm. The machine
//! has two states. [`Settled`] has no change pending. [`Pending`] holds
//! the previewed network and the deadline at which it reverts.
//!
//! Each state waits for the next command, does its work and returns the
//! state it leads to. The states run against a [`Context`], which holds
//! the committed configuration and the store. The config task runs one
//! state after another, so the state it is in says whether a preview is
//! armed.

use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Timer};
use transitions::{Machine, State, machine, successors};
use ubos_logging::{info, warn};

use crate::commit::{apply_update, factory_reset, set_network, store_downgraded};
use crate::storage::Storage;
use crate::{
    Config, DefaultTuning, HashboardDefaults, Message, NetworkConfig, Runner, StagedConfig, Tuning,
};

#[cfg(test)]
#[path = "tests/preview.rs"]
mod tests;

/// How long a network preview holds before it reverts. A wrong static
/// address strands the board, so the operator must confirm from the new
/// address.
const CONFIRM_WINDOW: Duration = Duration::from_secs(120);

/// The state with no network change pending, where the live stack holds
/// the committed network.
struct Settled;

/// The state with a previewed network on the live stack, which reverts
/// at the deadline unless the operator confirms it first.
struct Pending {
    network: NetworkConfig,
    deadline: Instant,
}

successors! {
    /// What [`Settled`] may lead to.
    enum SettledNext {
        /// A command that leaves no preview pending.
        Stay(Settled),
        /// A network change that waits for its confirm.
        Preview(Pending),
    }
}

successors! {
    /// What [`Pending`] may lead to.
    enum PendingNext {
        /// A config update, which leaves the preview armed.
        Stay(Pending),
        /// A second preview, which replaces the first and restarts the
        /// window.
        Supersede(Pending),
        /// The operator confirmed the preview, and it is stored.
        Confirm(Settled),
        /// A network change without a confirm replaced the preview.
        Apply(Settled),
        /// The operator reverted the preview.
        Revert(Settled),
        /// The window ended without a confirm.
        Expire(Settled),
        /// A factory reset dropped the preview.
        Reset(Settled),
    }
}

successors! {
    /// The machine has no transition that applies to every state. A
    /// factory reset and a downgrade read from the same queue as every
    /// other command, so each state handles them in its own `run` and
    /// no select races them.
    enum Anywhere {}
}

machine! {
    /// Every state of the network preview.
    enum PreviewState {
        Settled(Settled),
        Pending(Pending),
    }
    anywhere = Anywhere;
}

/// What the states borrow to do their work: the right to publish and to
/// read commands, the store, and the committed configuration.
///
/// `committed.network` is the network a preview reverts to, and no state
/// writes it while a preview is pending.
struct Context<'a, S> {
    runner: &'a Runner,
    storage: S,
    committed: Config,
    defaults: &'a HashboardDefaults,
    default_tuning: DefaultTuning,
}

/// Run the network preview machine for the config task, from
/// [`Settled`], on the configuration the boot loaded.
pub(crate) async fn run<S: Storage>(
    runner: &Runner,
    storage: S,
    committed: Config,
    defaults: &HashboardDefaults,
    default_tuning: DefaultTuning,
) -> ! {
    let mut context = Context {
        runner,
        storage,
        committed,
        defaults,
        default_tuning,
    };
    let mut state = PreviewState::Settled(Settled);
    loop {
        state = state.run(&mut context).await;
    }
}

impl<S: Storage> Context<'_, S> {
    /// Store and publish `new` as the committed configuration.
    ///
    /// The sender built `new` from the committed configuration, so it
    /// never carries a pending preview into the store.
    async fn update(&mut self, new: Config) {
        apply_update(self.runner, &new, &mut self.storage).await;
        if new.pool != self.committed.pool {
            crate::events::config_pool_changed();
        }
        if new.cooling != self.committed.cooling {
            crate::events::config_cooling_changed();
        }
        if new.thermal != self.committed.thermal {
            crate::events::config_thermal_changed();
        }
        if new.api != self.committed.api {
            crate::events::config_credentials_changed();
        }
        if new.miner.tuning != self.committed.miner.tuning {
            match &new.miner.tuning {
                Tuning::Fixed(target) => {
                    crate::events::tuning_changed_fixed(target.frequency, target.voltage);
                }
                Tuning::Power(target) => {
                    crate::events::tuning_changed_power(target.input_power, target.efficiency);
                }
            }
        }
        self.committed = new;
    }

    /// Store `network` as the committed network and publish the
    /// configuration that holds it.
    async fn commit_network(&mut self, network: NetworkConfig) {
        self.committed.network = network;
        set_network(self.runner, &self.committed, &mut self.storage).await;
    }

    /// Store `network`, publish it and record the event, for a change
    /// that asks for no confirm.
    async fn apply_network(&mut self, network: NetworkConfig) {
        self.commit_network(network).await;
        self.publish_network();
        crate::events::network_applied();
    }

    /// Publish the committed network to the live stack.
    fn publish_network(&self) {
        self.runner.publish_network(self.committed.network.clone());
    }

    /// Reset the configuration to the defaults of the board and ask for
    /// the reboot that follows a factory reset.
    async fn factory_reset(&mut self) {
        self.committed = factory_reset(
            self.runner,
            &mut self.storage,
            self.defaults,
            self.default_tuning,
        )
        .await;
        self.publish_network();
        ubos_core::reboot::request_reboot();
    }

    /// Store the record that the image an OTA staged reads, answer the
    /// handler, and drop every later command, so no write replaces that
    /// record before the handler reboots the board.
    async fn downgrade(&mut self, staged: StagedConfig) -> ! {
        store_downgraded(&self.committed, self.defaults, staged, &mut self.storage).await;
        self.runner.downgrade_done();
        // One event stands for every dropped change, so a client that keeps
        // posting cannot push the update events out of the ring.
        let _ = self.runner.next_message().await;
        crate::events::config_change_dropped();
        loop {
            warn!("config: an update is installing, the change is not saved");
            let _ = self.runner.next_message().await;
        }
    }
}

impl Pending {
    /// Put `network` on the live stack as a preview and start its
    /// confirm window. Nothing is stored, so a reboot inside the window
    /// comes up on the committed network.
    fn arm(network: NetworkConfig, runner: &Runner) -> Self {
        let deadline = Instant::now() + CONFIRM_WINDOW;
        runner.arm_pending(&network, deadline);
        runner.publish_network(network.clone());
        info!("config: network preview applied, awaiting confirm");
        crate::events::network_previewed();
        Self { network, deadline }
    }
}

impl<S: Storage> State<Context<'_, S>> for Settled {
    type Next = SettledNext;

    /// Do the next command. Only a network change that asks for a
    /// confirm leaves the state.
    async fn run(self, context: &mut Context<'_, S>) -> SettledNext {
        match context.runner.next_message().await {
            Message::Update(new) => context.update(new).await,
            Message::ApplyNetwork {
                network,
                confirm: true,
            } => return SettledNext::Preview(Pending::arm(network, context.runner)),
            Message::ApplyNetwork {
                network,
                confirm: false,
            } => context.apply_network(network).await,
            Message::ConfirmNetwork => info!("config: confirm network with nothing pending"),
            Message::RevertNetwork => info!("config: revert network with nothing pending"),
            Message::FactoryReset => context.factory_reset().await,
            Message::Downgrade(staged) => context.downgrade(staged).await,
        }
        SettledNext::Stay(self)
    }
}

impl<S: Storage> State<Context<'_, S>> for Pending {
    type Next = PendingNext;

    /// Do the next command, or revert the preview when the deadline
    /// comes first. The pending status clears on every edge that does
    /// not leave a preview armed.
    async fn run(self, context: &mut Context<'_, S>) -> PendingNext {
        let next = self.step(context).await;
        if !matches!(next, PendingNext::Stay(_) | PendingNext::Supersede(_)) {
            context.runner.clear_pending();
        }
        next
    }
}

impl Pending {
    async fn step<S: Storage>(self, context: &mut Context<'_, S>) -> PendingNext {
        let message = match select(context.runner.next_message(), Timer::at(self.deadline)).await {
            Either::First(message) => message,
            Either::Second(()) => {
                context.publish_network();
                warn!("config: network change not confirmed, reverted");
                crate::events::network_reverted();
                return PendingNext::Expire(Settled);
            }
        };
        match message {
            Message::Update(new) => {
                context.update(new).await;
                PendingNext::Stay(self)
            }
            Message::ApplyNetwork {
                network,
                confirm: true,
            } => PendingNext::Supersede(Self::arm(network, context.runner)),
            Message::ApplyNetwork {
                network,
                confirm: false,
            } => {
                context.apply_network(network).await;
                PendingNext::Apply(Settled)
            }
            Message::ConfirmNetwork => {
                // The stack already holds the preview and the network
                // task ignores a network it already runs, so only the
                // record is written.
                context.commit_network(self.network).await;
                info!("config: network change confirmed");
                crate::events::network_applied();
                PendingNext::Confirm(Settled)
            }
            Message::RevertNetwork => {
                context.publish_network();
                info!("config: network change reverted by operator");
                crate::events::network_reverted();
                PendingNext::Revert(Settled)
            }
            Message::FactoryReset => {
                context.factory_reset().await;
                PendingNext::Reset(Settled)
            }
            Message::Downgrade(staged) => {
                // The downgrade never returns, so the status clears here.
                context.runner.clear_pending();
                context.downgrade(staged).await
            }
        }
    }
}
