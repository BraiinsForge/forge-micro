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

//! The partial update that the API takes and answers with.

use crate::{
    ApiConfig, Config, CoolingConfig, FanMode, MinerConfig, MiningBounds, NetworkConfig, PidTarget,
    PoolEntry, ThermalBounds, ThermalConfig, pool,
};

#[cfg(test)]
#[path = "tests/validation.rs"]
mod tests;

/// Partial-update cooling section of the config update.
///
/// Only the operator-tunable cooling fields are on the wire; the PID
/// gains are factory-set and never patched. Each key is optional so one
/// can be set without the others. `mode` and `fixed_fan_pwm` are separate
/// keys rather than one payload variant so the UI can edit the duty
/// without leaving auto control.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CoolingUpdate {
    /// The fan mode; a missing key leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<FanMode>,
    /// The reading the auto-mode PID follows and the temperature it holds;
    /// a missing key leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<PidTarget>,
    /// The duty held in fixed mode, 0 to 100; a missing key leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_fan_pwm: Option<u8>,
    /// The fan floor in auto mode and the duty of an idle fan, 0 to 100;
    /// a missing key leaves it. A floor of 0 stops an idle fan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_fan_pwm: Option<u8>,
}

/// Partial-update wire shape for `GET` and `POST /api/config`.
///
/// Every key is optional, so a caller can patch one section at a time
/// without round-tripping unrelated state. A missing key leaves that
/// section unchanged; the POST handler merges only the keys present into
/// the running config. A GET response carries every section with
/// `api.password` blanked, so the stored secret never leaves the device.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigUpdate {
    /// The pool slots; a missing key leaves them unchanged. An empty array
    /// means no pools configured and clears every persisted slot, which is
    /// what the web UI sends when every URL input is blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<&[PoolEntry]>", length(max = pool::MAX_POOLS)))]
    pub pool: Option<heapless::Vec<PoolEntry, { pool::MAX_POOLS }>>,
    /// The entry the fee slot runs, which the board states and the
    /// operator cannot edit. `GET` carries it beside the operator's
    /// list, and leaves it out on a board with no fee slot. A `POST`
    /// carries it back as served and the field is not even parsed, so
    /// a `POST` of the `GET` body is an identity whatever the entry
    /// holds.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub fee: Option<PoolEntry>,
    /// The share of the work the fee slot takes, in thousandths, which
    /// the board states with the entry. `GET` carries it beside `fee`
    /// and leaves it out with it, and a `POST` carries it back as
    /// served and the field is not parsed, as `fee` is not.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub fee_permille: Option<i64>,
    /// The thermal section; a missing key leaves it unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<ThermalConfig>,
    /// Partial cooling update: mode, setpoint, fixed duty and fan floor.
    /// A missing key leaves the section unchanged. The PID gains are
    /// factory-tuned and are not on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooling: Option<CoolingUpdate>,
    /// The miner section; a missing key leaves it unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miner: Option<MinerConfig>,
    /// The API section; a missing key leaves it unchanged.
    ///
    /// On `GET`, `password` is an empty string so the stored secret never
    /// leaves the device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<ApiConfig>,
    /// The network section; a missing key leaves it unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkConfig>,
}

impl ConfigUpdate {
    /// Merge the `Some` fields into `target`.
    pub fn apply(self, target: &mut Config) {
        if let Some(pool) = self.pool {
            target.pool = pool;
        }
        if let Some(thermal) = self.thermal {
            target.thermal = thermal;
        }
        if let Some(cooling) = self.cooling {
            if let Some(mode) = cooling.mode {
                target.cooling.mode = mode;
            }
            if let Some(pid_target) = cooling.target {
                target.cooling.target = pid_target;
            }
            if let Some(pwm) = cooling.fixed_fan_pwm {
                target.cooling.fixed_fan_pwm = pwm;
            }
            if let Some(pwm) = cooling.min_fan_pwm {
                target.cooling.min_fan_pwm = pwm;
            }
        }
        if let Some(miner) = self.miner {
            target.miner = miner;
        }
        if let Some(api) = self.api {
            target.api = api;
        }
        if let Some(network) = self.network {
            target.network = network;
        }
    }

    /// The base of the `GET /api/config` body, with the password blanked.
    /// A `Config` holds no fee slot, so [`crate::Handle::view`] fills `fee`.
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let mut api = config.api.clone();
        api.password = heapless::String::new();
        Self {
            pool: Some(config.pool.clone()),
            fee: None,
            fee_permille: None,
            thermal: Some(config.thermal.clone()),
            cooling: Some(CoolingUpdate {
                mode: Some(config.cooling.mode),
                target: Some(config.cooling.target),
                fixed_fan_pwm: Some(config.cooling.fixed_fan_pwm),
                min_fan_pwm: Some(config.cooling.min_fan_pwm),
            }),
            miner: Some(config.miner.clone()),
            api: Some(api),
            network: Some(config.network.clone()),
        }
    }

    /// Validate the present fields against `bounds`, against
    /// `thermal_bounds` and against `current`, the config they merge into.
    /// An incoming `thermal` must name the reading kinds of `current`,
    /// because they belong to the machine. The cooling target must name a
    /// kind the machine reads and stay below its dangerous temperature,
    /// checked whichever side the update carries, against the incoming
    /// value where present.
    ///
    /// # Errors
    ///
    /// The first failing rule, as an operator-readable string.
    pub fn validate(
        &self,
        current: &Config,
        bounds: &MiningBounds,
        thermal_bounds: &ThermalBounds,
    ) -> Result<(), &'static str> {
        if let Some(pool) = &self.pool {
            for (slot, entry) in pool.iter().enumerate() {
                entry.validate(slot)?;
            }
        }
        if let Some(thermal) = &self.thermal {
            thermal.validate(thermal_bounds)?;
            if !thermal.dangerous.same_kinds(&current.thermal.dangerous) {
                return Err(
                    "thermal must set a dangerous temperature for each reading kind of the machine, and for no other kind",
                );
            }
        }
        if let Some(miner) = &self.miner {
            miner.validate(bounds)?;
        }
        if let Some(api) = &self.api {
            api.validate()?;
        }
        if let Some(network) = &self.network {
            network.validate()?;
        }
        let cooling_target = self.cooling.as_ref().and_then(|cooling| cooling.target);
        if let Some(pwm) = self
            .cooling
            .as_ref()
            .and_then(|cooling| cooling.min_fan_pwm)
        {
            CoolingConfig::validate_min_fan_pwm(pwm)?;
        }
        if let Some(pwm) = self
            .cooling
            .as_ref()
            .and_then(|cooling| cooling.fixed_fan_pwm)
        {
            CoolingConfig::validate_fixed_fan_pwm(pwm)?;
        }

        if self.thermal.is_some() || cooling_target.is_some() {
            let thermal = self.thermal.as_ref().unwrap_or(&current.thermal);

            if let Some(target) = cooling_target {
                CoolingConfig::validate_target(target, thermal, thermal_bounds)?;
            } else if CoolingConfig::validate_target(
                current.cooling.target,
                thermal,
                thermal_bounds,
            )
            .is_err()
            {
                return Err(
                    "current cooling.target.temp must remain less than the dangerous temperature of its kind",
                );
            }
        }

        Ok(())
    }
}
