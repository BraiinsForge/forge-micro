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

//! The config task.

use ubos_logging::info;

use crate::load::load_initial;
use crate::{
    FeeSlot, HashboardDefaults, MiningInfo, Runner, Seed, Storage, ThermalInfo, fee, preview,
};

/// The config task. A record an older version stored is upgraded and
/// stored again in the live schema. A `seed` field is written over the
/// config when its fingerprint differs from the one the store last took,
/// so a setting the operator has since changed here stays as they left
/// it. The seed is borrowed, because an async fn that takes it by value
/// holds it twice. `fee` is the slot from [`FeeSlot::last_of`] the handle
/// answers for. A network change runs as the state machine of the
/// `preview` module: a preview is published on the network watch and
/// never persisted, so a reboot mid-window comes up on the committed
/// config, and the committed network stays the revert target while a
/// preview is pending. After a [`crate::Message::Downgrade`] the task
/// drops every command until the reboot, so no write replaces the record
/// the staged image reads.
pub async fn run<S: Storage>(
    runner: &mut Runner,
    mut storage: S,
    defaults: &HashboardDefaults,
    info: &'static MiningInfo,
    thermal_info: &'static ThermalInfo,
    seed: Option<&Seed>,
    fee: Option<FeeSlot>,
) -> ! {
    // Before the first publish, which every reader of the fee slot
    // waits for, so none of them can read an empty slot and park.
    if let Some(fee) = fee {
        fee::install(fee);
    }
    let committed = load_initial(&mut storage, defaults, info, &thermal_info.bounds, seed).await;
    runner.publish(committed.clone());
    info!("config: started");

    preview::run(runner, storage, committed, defaults, info.default_tuning).await
}

/// Task shell around [`run`], which drives the persisted config store.
/// Takes the board's storage backend, which bottoms out in its own flash
/// driver, the [`HashboardDefaults`] of its hashboard, and the firmware's
/// [`MiningInfo`],
/// whose bounds the store validates against and whose default tuning a
/// new config starts on, and the firmware's [`ThermalInfo`], whose bounds
/// name the kinds of temperature that the machine reads. The task's `seed` argument holds the settings
/// the board recovered from the firmware it replaced, when it has any to
/// offer; a board with none spawns it with `None`.
#[macro_export]
macro_rules! config_task {
    ($storage:ty, $defaults:expr, $info:expr, $thermal_info:expr, $fee:expr) => {
        #[embassy_executor::task]
        async fn config_task(
            mut runner: ubos_config::Runner,
            storage: $storage,
            seed: Option<ubos_config::Seed>,
        ) -> ! {
            ubos_config::run(
                &mut runner,
                storage,
                $defaults,
                $info,
                $thermal_info,
                seed.as_ref(),
                $fee,
            )
            .await
        }
    };
}
