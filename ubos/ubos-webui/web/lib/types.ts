// Shared domain types for the board API. These mirror the JSON shapes
// the REST listener returns (the `ubos-api` crate) and the mock
// fixtures in `dev/mock.ts`. Fields the board may leave out of a given
// response are optional here, so a partial poll still type-checks and
// the components guard with `?.` / `??` rather than trusting presence.

/** The names in the `GET /api/system/info` body that the page shows. */
export interface SystemInfo {
  hostname: string;
}

/** The names in the `GET /api/system/hardware` body that the page shows. */
export interface Hardware {
  brandName: string | null;
  hardwareId: string | null;
  psuModel: string | null;
  /** The hashboard of each chain by its index; `null` for a chain the board could not read. */
  hashboards: ({ serial: string } | null)[] | null;
}

/** OTA slot state, nested in the `GET /api/info` body. */
export interface Ota {
  runningSlot: string;
  maxImageBytes: number;
}

/** One hashboard chain slot, nested in the `GET /api/info` body. */
export interface ChainInfo {
  chain: number;
  state: 'present' | 'absent' | 'faulted' | 'unknown';
  chips: number;
  frequency_khz: number;
  hashrate: number;
  hottest_chip_c: number | null;
  mean_chip_c: number | null;
  /** The pool slot whose work the chain was last given; `null` when it has none. */
  pool?: number | null;
}

/** `GET /api/info` — the body the dashboard polls every two seconds. */
export interface Info {
  name: string;
  hashrate?: number;
  uptime?: number;
  fan_rpm?: number;
  fan_pwm?: number;
  /** The wall power the supply draws; `null` before the first reading and where it is not measured. */
  wall_power_mw?: number | null;
  /** The rail power the supply delivers; `null` before the first reading and where it is not measured. */
  rail_power_mw?: number | null;
  /** The wall power the power tuner plans for; `null` until it plans its first step. */
  power_target_mw?: number | null;
  psu_voltage_set_mv?: number;
  psu_voltage_measured_mv?: number;
  psu_fault?: boolean;
  /** Bitmask of live pool slots: bit N set means slot N is alive. */
  pools?: number;
  net_confirm_seconds?: number;
  running?: boolean;
  /** The miner's lifecycle state; `null` before its first publish. */
  mining_state?: MiningState | null;
  stopped?: boolean;
  /** The manager's dominant reason for the stop; `null` when running. */
  stop_reason?: StopReason | null;
  ip?: string;
  mac?: string;
  time?: string;
  /** The build id the board stamped: the tip it was built from and the build time. */
  build?: string;
  /** The machine's name as its maker gives it. `null` on a board that does not report one. */
  product_name?: string | null;
  /** The hashrate in H/s its maker rates the machine at. `null` on a board that does not report one. */
  nominal_hashrate?: number | null;
  ota?: Ota;
  chains: ChainInfo[];
}

/**
 * `GET /api/system/temperature` — polled beside `/api/info`. The coolest,
 * the mean and the hottest reading of each kind in the last sample in °C,
 * `null` for a kind it did not read.
 */
export interface Temperature {
  chipMax: number | null;
  chipMin: number | null;
  chipMean: number | null;
  hashboardMax: number | null;
  hashboardMin: number | null;
  hashboardMean: number | null;
  /** Ambient temperature near the board. `null` on a board without a sensor for it. */
  ambient: number | null;
  /** The kind the fan follows; `null` under a fixed duty or while a failsafe holds the fan at full. */
  controlSource: Source | null;
}

// The reasons the board stops mining for, as the API spells them. The
// board treats these strings as an enum and `ApiStopReason` in
// `ubos-api/src/schema/state.rs` is their source; a rename there is a
// schema change. Every reader of `stop_reason` types against this union and
// takes its label from the map below, so a misspelling on this page is
// a type error rather than a control that silently never enables. The
// guard is one-sided: it covers what this page writes, not what the
// board sends, so a reader that displays a reason still falls back for
// one the map lacks.
export type StopReason =
  | 'dangerousTemperature'
  | 'temperatureUnreadable'
  | 'chainFailed'
  | 'otaUpdate'
  | 'userRequest';

export const STOP_LABEL: Record<StopReason, string> = {
  dangerousTemperature: 'Stopped - Overheating',
  temperatureUnreadable: 'Stopped - No temperature reading',
  chainFailed: 'Stopped - Chain failed',
  otaUpdate: 'Stopped - Updating',
  userRequest: 'Stopped - User',
};

// The miner's lifecycle states, as the API spells them. `ApiMiningState`
// in `ubos-api/src/schema/state.rs` is their source, so a rename there
// is a schema change. The fallback for a state this page lacks is a plain
// stop, the same way `STOP_LABEL` falls back.
export type MiningState =
  | 'waitingForPool'
  | 'starting'
  | 'running'
  | 'stopped'
  | 'noTemperature'
  | 'chainFailed';

export const MINING_STATE_LABEL: Record<MiningState, string> = {
  waitingForPool: 'Waiting for pool',
  starting: 'Starting',
  running: 'Running',
  stopped: 'Stopped',
  noTemperature: 'Stopped - No temperature reading',
  chainFailed: 'Stopped - Chain failed',
};

// The status class each state renders with. Waiting for a pool and
// bring-up are warnings rather than stops: the board is up and the
// chips are not hashing yet. A stop for a missing temperature or for a
// failed chain is a warning too, because the operator did not ask for it.
export const MINING_STATE_CLASS: Record<MiningState, string> = {
  waitingForPool: 'warn',
  starting: 'warn',
  running: 'running',
  stopped: 'stopped',
  noTemperature: 'warn',
  chainFailed: 'warn',
};

// A pool's stratum protocol, a single-key tagged union in the JSON. The
// board carries the Sv2 pubkey as a base58check string over JSON and
// accepts a null Sv1 password, so both inner fields are nullable. A null
// pubkey means the operator chose to skip the authority check.
export type PoolProtocol =
  | { Sv1: { password: string | null } }
  | { Sv2: { pool_pubkey: string | null } };

export interface PoolConfig {
  host: string;
  port: number;
  user: string;
  protocol?: PoolProtocol;
  weight?: number;
}

/** Millicelsius in one degree. The API carries every config temperature in millicelsius. */
export const MC_PER_C = 1000;

// The dangerous thresholds are stop thresholds, one for each kind of
// reading the machine measures. A threshold is null for a kind the machine
// does not read, and while the operator has it off. The board judges each
// kind against its own threshold.
export interface ThermalConfig {
  dangerous_hashboard_temp: number | null;
  cooldown_temp: number;
  dangerous_chip_temp: number | null;
}

// The fan takes the duty of the heat balance at the target under `auto`
// and holds the fixed duty under `fixed`, the two wire names of the
// config enum.
export type FanMode = 'auto' | 'fixed';

/** What a temperature reading measures. */
export type Source = 'chip' | 'hashboard';
export const SOURCES: Source[] = ['chip', 'hashboard'];
export const SOURCE_LABEL: Record<Source, string> = { chip: 'Chip', hashboard: 'Hashboard' };

/**
 * What the fan holds in auto mode: the hottest reading of one kind, at
 * `temp` in millicelsius. That kind is the only reading it follows.
 */
export interface ControlTarget {
  source: Source;
  temp: number;
}

export interface CoolingConfig {
  mode: FanMode;
  target: ControlTarget;
  fixed_fan_pwm: number;
  min_fan_pwm: number;
}

export interface FixedTarget {
  /** Target clock in kHz. The PLL grid steps by a fraction of a megahertz. */
  frequency_khz: number;
  voltage_mv: number;
}

export interface PowerTarget {
  wall_power_mw: number;
  efficiency_mj_per_th: number;
}

// Externally tagged: exactly one key is present.
export interface Tuning {
  Fixed?: FixedTarget;
  Power?: PowerTarget;
}

export interface MinerConfig {
  tuning: Tuning;
  /** Mine with the chains that are present when another chain failed. */
  allow_failed_chains: boolean;
}

export interface ApiCredentials {
  username: string;
  password: string;
}

export interface NetworkConfig {
  mode: string;
  hostname?: string;
  address: number[];
  prefix_len: number;
  gateway: number[];
  dns: number[][];
}

/** `GET /api/config`. */
export interface Config {
  pool: (PoolConfig | null)[];
  /** The entry the fee slot runs, stated by the board and ignored on POST. Absent on a board with no fee pool. */
  fee?: PoolConfig | null;
  /** The share of the work the fee slot takes, in thousandths, served with `fee` and ignored on POST. */
  fee_permille?: number;
  thermal: ThermalConfig;
  cooling: CoolingConfig;
  miner: MinerConfig;
  api: ApiCredentials;
  network: NetworkConfig;
}

// A config write is a partial document: each settings tab POSTs only
// the slice it owns. The board merges it, so the values are opaque here.
export type ConfigPatch = Partial<Record<keyof Config, unknown>>;

/** An inclusive numeric range, the shape every bounds endpoint uses. */
export interface Range {
  start: number;
  end: number;
}

// One tuner the machine offers, externally tagged by the tuning it
// reads: exactly one key is present.
export interface TunerInfo {
  Fixed?: { name: string };
  Power?: { name: string; readsEfficiency: boolean };
}

export interface AsicBounds {
  frequencyKhz: Range;
  voltageMv: Range;
  /** Absent when no offered tuner reads a power target. */
  inputPowerMw: Range | null;
  /** The tuners the machine offers, in the order the form shows them. */
  tuners: TunerInfo[];
}

// The tuning a new config starts on: the board's fixed operating
// point, or a power target.
export type DefaultTuning = 'Fixed' | { Power: { inputPowerMw: number } };

/** The board's defaults, as `/api/system/asic` reports them. */
export interface AsicDefaults {
  defaultFrequencyKhz?: number;
  defaultVoltageMv?: number;
  defaultEfficiencyMjPerTh?: number;
  defaultTuning?: DefaultTuning;
}

export interface ThermalBounds {
  /** `null` on a machine that reads no hashboard temperature. */
  dangerousHashboardTemp: Range | null;
  cooldownTemp: Range;
  /** `null` on a machine that reads no die temperature. */
  dangerousChipTemp: Range | null;
}

export interface CoolingBounds {
  targetTemp: Range;
  minFanPwm: Range;
  fixedFanPwm: Range;
}

export type EventSeverity = 'info' | 'warn' | 'error';

// A width name, or for a cause the words that its byte numbers.
export type EventCatalogArg = string | { cause: string[] };

export interface EventCatalogEntry {
  code: number;
  fmt: string;
  args: EventCatalogArg[];
}

export interface EventEntry {
  seq: number;
  code: number;
  args: string;
  sev: EventSeverity;
  ts: number;
}

export interface EventsResponse {
  events: EventEntry[];
}

export type ToastKind = 'success' | 'error';

export interface Toast {
  id: number;
  kind: ToastKind;
  title: string;
  text?: string;
}

// A pending network change, staged by the network form and read by the
// confirm/revert overlay. `mode` is DHCP (a bare string) or a static
// assignment carrying the full IPv4 configuration.
export type NetMode =
  | 'Dhcp'
  | { Static: { address: number[]; prefix_len: number; gateway: number[]; dns: number[][] } };

export interface NetChange {
  mode: NetMode;
  hostname?: string;
  appliedHostname?: string;
  confirmAfter?: boolean;
}
