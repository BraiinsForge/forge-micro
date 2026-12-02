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

//! What the live [`Config`] adds to its schema: the factory defaults of
//! a board, the schema hash and the validation of a whole config.

use crate::{
    ApiConfig, Config, CoolingConfig, DEFAULT_POOL_HOST, DEFAULT_POOL_PORT, DEFAULT_POOL_USER,
    DefaultTuning, FanMode, HashboardDefaults, MinerConfig, MiningBounds, NetworkConfig, PidConfig,
    PoolEntry, ThermalConfig, cooling, pool, thermal, versions,
};

impl Config {
    /// Factory defaults for a board that hands in `defaults`, with
    /// `default_tuning` as the tuning.
    ///
    /// Not a `const fn` because [`ApiConfig`]'s default cannot be `const`
    /// (heapless 0.9 `String::push_str` is not `const fn`). The value is
    /// computed once at boot; it is cheap.
    #[must_use]
    pub fn for_board(defaults: &HashboardDefaults, default_tuning: DefaultTuning) -> Self {
        let mut host = heapless::String::new();
        host.push_str(option_env!("POOL_HOST").unwrap_or(DEFAULT_POOL_HOST))
            .expect("BUG: POOL_HOST exceeds PoolEntry::host capacity");
        let mut user = heapless::String::new();
        user.push_str(option_env!("POOL_USER").unwrap_or(DEFAULT_POOL_USER))
            .expect("BUG: POOL_USER exceeds PoolEntry::user capacity");
        let port = option_env!("POOL_PORT")
            .and_then(|raw| raw.parse().ok())
            .unwrap_or(DEFAULT_POOL_PORT);
        let entry = PoolEntry {
            host,
            port,
            user,
            protocol: pool::default_protocol(option_env!("POOL_PROTOCOL")),
            weight: 0,
        };
        let mut pool = heapless::Vec::new();
        pool.push(entry)
            .expect("BUG: single default pool entry exceeds Config::pool capacity");
        Self {
            pool,
            thermal: ThermalConfig {
                // The stop thresholds come from the board rather than from
                // a single hardcoded default, so a board comes up with a
                // threshold for each kind of reading it measures: its chip
                // family's junction ceiling, the temperature its hashboard
                // may reach, or both.
                dangerous: defaults.dangerous,
                cooldown_temp: thermal::DEFAULT_COOLDOWN_TEMP,
            },
            cooling: CoolingConfig {
                // A fixed duty is an operator choice, never a default.
                mode: FanMode::Auto,
                // The board states its own setpoint. It is editable at
                // run time through the UI afterwards.
                target: defaults.cooling_target,
                fixed_fan_pwm: cooling::DEFAULT_FIXED_FAN_PWM,
                pid: PidConfig {
                    min_fan_pwm: defaults.min_fan_pwm.percent(),
                    ..PidConfig::default()
                },
            },
            miner: MinerConfig {
                tuning: default_tuning.tuning(defaults),
            },
            api: ApiConfig::default(),
            network: NetworkConfig::default(),
        }
    }

    /// Schema fingerprint, FNV1a-64 over the postcard schema. Any field
    /// change shifts it, and the boot reads a record only under this hash
    /// or the hash of a version it upgrades from, so a firmware update
    /// falls back to defaults instead of misreading flash.
    pub const SCHEMA_HASH: [u8; 8] = versions::schema_hash::<Config>();

    /// Validate operator-tunable fields against their per-domain bounds.
    ///
    /// Runs the pool, thermal, miner, api, and network
    /// sub-validators, bounds both cooling duties, and enforces the
    /// cross-field rule that `cooling.target` names a kind of reading in
    /// `thermal` and stays below its dangerous temperature.
    /// Stored blobs pass through serde and can carry out-of-range or
    /// non-finite floats in those fields; [`crate::load::load_initial`]
    /// calls this after [`crate::decode_blob`] so a corrupted blob falls
    /// back to defaults instead of feeding consumers values that bypass
    /// per-update validation.
    ///
    /// `min_fan_pwm` sits under `cooling.pid` but is operator-tunable through
    /// [`crate::CoolingUpdate::min_fan_pwm`] and so reaches flash from the UI; it is
    /// bounded here alongside `cooling.fixed_fan_pwm`. The remaining
    /// `cooling.pid` gains have no [`crate::ConfigUpdate`] path and enter flash only
    /// via [`Config::for_board`]; they are not re-validated here.
    ///
    /// # Errors
    ///
    /// The first failing rule, as an operator-readable string.
    pub fn validate(&self, bounds: &MiningBounds) -> Result<(), &'static str> {
        for (slot, entry) in self.pool.iter().enumerate() {
            entry.validate(slot)?;
        }
        self.thermal.validate()?;
        self.miner.validate(bounds)?;
        self.api.validate()?;
        self.network.validate()?;
        CoolingConfig::validate_target(self.cooling.target, self.thermal.dangerous)?;
        CoolingConfig::validate_fixed_fan_pwm(self.cooling.fixed_fan_pwm)?;
        CoolingConfig::validate_min_fan_pwm(self.cooling.pid.min_fan_pwm)?;
        Ok(())
    }
}
