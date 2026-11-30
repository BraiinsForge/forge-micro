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

//! Critical-path manager task.

use ubos_logging::info;
use ubos_mining::Handle as MiningHandle;

use crate::Runner;
use crate::pause::{Edge, PauseReason, PauseReasons};

#[cfg(test)]
#[path = "tests/manager.rs"]
mod tests;

/// Record the event that names the cause of a halt, so the operator
/// reads why mining stopped.
fn record_halt(reason: PauseReason) {
    match reason {
        PauseReason::BrokenFan => crate::events::mining_halted_broken_fan(),
        PauseReason::UserRequest => crate::events::mining_halted_user_request(),
        PauseReason::OtaUpdate => crate::events::mining_halted_ota_update(),
        PauseReason::TunerFault => crate::events::mining_halted_tuner_fault(),
    }
}

/// Run the manager loop forever.
///
/// Drains the command channel fed by `Handle::send`, interprets each
/// [`Message`](crate::Message) through [`PauseReasons::step`], publishes
/// the new mask, and carries out the [`Edge`] it returns.
pub async fn run_manager(runner: &mut Runner, mining: MiningHandle) -> ! {
    let publisher = runner.publisher();
    let mut reasons = PauseReasons::default();

    info!("manager: started");

    loop {
        let message = runner.next_message().await;
        let (next, edge) = reasons.step(message);
        reasons = next;
        publisher.send(reasons);
        match edge {
            Edge::Halt(reason) => {
                record_halt(reason);
                mining.halt().await;
            }
            Edge::Resume => {
                crate::events::mining_resumed();
                mining.resume().await;
            }
            Edge::Wake => mining.resume().await,
            Edge::Hold => {}
        }
    }
}

/// Task shell around [`run_manager`].
#[macro_export]
macro_rules! manager_task {
    () => {
        #[embassy_executor::task]
        async fn manager_task(mut runner: ubos_manager::Runner, mining: ubos_mining::Handle) -> ! {
            ubos_manager::run_manager(&mut runner, mining).await
        }
    };
}
