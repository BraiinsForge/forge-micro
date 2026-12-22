// Dev-only middleware: answers /api/* and the port-80 CSRF HEAD from
// in-memory fixtures so the UI runs with no board attached. Excluded
// from the production bundle (imported only by rsbuild.config.ts, never
// by the app). Set VITE_API_BASE to bypass this and proxy to a live
// board. It is registered through Rsbuild's `dev.setupMiddlewares`.

import type { IncomingMessage, ServerResponse } from 'node:http';
import type { ChainInfo, MiningState, StopReason } from '../web/lib/types';

type Middleware = (req: IncomingMessage, res: ServerResponse, next: () => void) => void;

let uptime = 1234;
let tick = 0;

// Dev session state for the mock. Starts armed so the dashboard loads
// without a login round-trip; POST /logout and the GET /api/__mock/expire
// toggle clear it, after which every /api/* answers 401; POST /login
// re-arms it.
let authed = true;

// The stop states `info()` cycles through, `null` (running) included.
const STOP_CYCLE: Array<StopReason | null> = [null, 'dangerousTemperature', 'temperatureUnreadable', 'chainFailed'];

// A plausible /api/info body with light jitter so the chart animates.
function info() {
  tick += 1;
  uptime += 2;
  // The machine hashrate is the chains' own hashrates summed, rather than
  // an independent figure, so the dashboard's total and per-chain rows
  // never disagree.
  const hashrate = CHAINS.reduce((sum, chain) => sum + chain.hashrate, 0);
  const wallPower = 3200 + Math.round(Math.sin(tick / 7) * 120);
  const stopReason = stopAt(tick);
  return {
    // The board name the API reports, not the brand: the brand reaches
    // the page from the declared brand directory, and a fixture that
    // named one would disagree with it.
    name: 'Mock Board',
    hashrate,
    uptime,
    fan_rpm: 4200,
    fan_pwm: 65,
    wall_power_mw: wallPower * 1000,
    rail_power_mw: (wallPower - 180) * 1000,
    power_target_mw: 3200 * 1000,
    psu_voltage_set_mv: 12000,
    psu_voltage_measured_mv: 11940,
    psu_fault: false,
    pools: 0b001, // slot 0 alive
    net_confirm_seconds: 0,
    running: stopReason === null,
    stopped: stopReason !== null,
    stop_reason: stopReason,
    mining_state: miningStateOf(stopReason),
    ip: '192.168.1.50',
    mac: 'de:ad:be:ef:00:01',
    time: new Date().toISOString().slice(0, 19).replace('T', ' '),
    build: '2026.12.rc.1.261210143015.9b41c07',
    product_name: 'Example Miner 1',
    nominal_hashrate: 2.4e12,
    ota: { runningSlot: 'A', maxImageBytes: 952 * 1024 },
    chains: CHAINS,
  };
}

// The lifecycle state the board reports beside `stopReason`. Only the
// stops that mining holds by itself have a state of their own.
function miningStateOf(stopReason: StopReason | null): MiningState {
  if (stopReason === null) return 'running';
  if (stopReason === 'temperatureUnreadable') return 'noTemperature';
  return stopReason === 'chainFailed' ? 'chainFailed' : 'stopped';
}

// Cycles the stop so the thermal clear control and the
// temperatureUnreadable label stay reachable against the mock, the same
// way the temperatures cycle without a live board.
function stopAt(at: number): StopReason | null {
  return STOP_CYCLE[Math.floor(at / 20) % STOP_CYCLE.length];
}

// The temperatures of the tick `info()` last counted. No kind reads
// while a stop stands, and the chip, the kind the mock's target names,
// also goes quiet for a stretch, so the hold while the fan control has no reading
// stays reachable.
function temperatures() {
  const temperature = 62 + Math.round(Math.sin(tick / 9) * 3);
  const stale = stopAt(tick) !== null;
  const chipQuiet = stale || Math.floor(tick / 15) % 3 === 2;
  return {
    chipMax: chipQuiet ? null : temperature + 8,
    chipMin: chipQuiet ? null : temperature - 2,
    chipMean: chipQuiet ? null : temperature + 4,
    hashboardMax: stale ? null : temperature - 15,
    hashboardMin: stale ? null : temperature - 20,
    hashboardMean: stale ? null : temperature - 17,
    ambient: 28 + Math.round(Math.sin(tick / 13) * 2),
    controlSource: chipQuiet ? null : 'chip',
  };
}

// One present, one absent, one faulted, and one unknown chain, so the
// dev loop shows every state the Hashboards card renders. Four entries
// is one more than MAX_CHAINS allows; a real board never reports the
// fourth. The mock runs the whole card, not the machine limit.
const CHAINS: ChainInfo[] = [
  { chain: 0, state: 'present', chips: 105, frequency_khz: 500000, hashrate: 6e11, hottest_chip_c: 68, mean_chip_c: 63, pool: 0 },
  { chain: 1, state: 'absent', chips: 0, frequency_khz: 0, hashrate: 0, hottest_chip_c: null, mean_chip_c: null, pool: null },
  { chain: 2, state: 'faulted', chips: 0, frequency_khz: 0, hashrate: 0, hottest_chip_c: null, mean_chip_c: null, pool: null },
  { chain: 3, state: 'unknown', chips: 0, frequency_khz: 0, hashrate: 0, hottest_chip_c: null, mean_chip_c: null, pool: null },
];

const CONFIG = {
  pool: [
    {
      host: 'stratum.example.com',
      port: 3333,
      user: 'worker.001',
      protocol: { Sv1: { password: 'x' } },
      weight: 1,
    },
    {
      host: 'backup.example.com',
      port: 3333,
      user: 'worker.002',
      protocol: { Sv2: { pool_pubkey: null } },
      weight: 0,
    },
    null,
  ],
  // The fee pool the board installs, served beside the operator's list.
  fee: {
    host: 'fee.example.com',
    port: 4444,
    user: 'fee.worker',
    protocol: { Sv2: { pool_pubkey: null } },
    weight: 0,
  },
  fee_permille: 25,
  thermal: {
    dangerous_hashboard_temp: 85000,
    cooldown_temp: 75000,
    dangerous_chip_temp: 105000,
  },
  cooling: {
    mode: 'auto',
    target: { source: 'chip', temp: 65000 },
    fixed_fan_pwm: 60,
    min_fan_pwm: 20,
  },
  miner: { tuning: { Fixed: { frequency_khz: 500000, voltage_mv: 1200 } }, allow_failed_chains: false },
  api: { username: 'admin', password: '' },
  network: { mode: 'Dhcp', hostname: '', address: [192, 168, 1, 50], prefix_len: 24, gateway: [192, 168, 1, 1], dns: [] },
};

const ASIC = {
  defaultFrequencyKhz: 525000,
  defaultVoltageMv: 1400,
  defaultEfficiencyMjPerTh: 40000,
  defaultTuning: 'Fixed',
  bounds: {
    frequencyKhz: { start: 200000, end: 700000 },
    voltageMv: { start: 1000, end: 1400 },
    inputPowerMw: { start: 19000, end: 67000 },
    tuners: [{ Fixed: { name: 'Fixed' } }, { Power: { name: 'PowerRamp', readsEfficiency: true } }],
  },
};
const THERMAL = { bounds: { dangerousHashboardTemp: { start: 70000, end: 110000 }, cooldownTemp: { start: 50000, end: 90000 }, dangerousChipTemp: { start: 90000, end: 125000 } } };
const COOLING = { bounds: { targetTemp: { start: 40000, end: 85000 }, minFanPwm: { start: 0, end: 100 }, fixedFanPwm: { start: 0, end: 100 } } };
const SYSTEM_INFO = { hostname: 'miner-01' };
const HARDWARE = {
  brandName: null,
  productName: 'Example Miner 1',
  hardwareId: 'e6614103e7655a2f',
  psuModel: 'Example PSU A',
  hashboards: [{ serial: 'HB0123456789', voltageDomains: null, chipsPerDomain: null, eeprom: null }, null, null],
};
const NETWORK = { mode: 'Dhcp', address: [192, 168, 1, 50], prefix_len: 24, gateway: [192, 168, 1, 1], dns: [[8, 8, 8, 8]] };
// One entry for each pool slot of CONFIG, the fee slot last.
const POOLS = [
  { sharesAccepted: 1284, sharesRejected: 3, workAccepted: 5259264, workRejected: 12288 },
  { sharesAccepted: 0, sharesRejected: 0, workAccepted: 0, workRejected: 0 },
  { sharesAccepted: 0, sharesRejected: 0, workAccepted: 0, workRejected: 0 },
  { sharesAccepted: 33, sharesRejected: 0, workAccepted: 135168, workRejected: 0 },
];

const EVENTS_CATALOG = [
  { code: 1, fmt: 'Pool {} connected', args: ['u8'] },
  { code: 2, fmt: 'Temperature {}°C exceeds warn threshold', args: ['i16'] },
  { code: 3, fmt: 'Fan {} rpm below floor', args: ['u16'] },
  { code: 4, fmt: 'Update failed: {}', args: [{ cause: ['verify', 'image', 'hardware'] }] },
];

// args are 22-char little-endian hex over an 11-byte payload.
const EVENTS = {
  events: [
    { seq: 1, code: 1, args: '0100000000000000000000', sev: 'info', ts: 1700000000 },
    { seq: 2, code: 2, args: '5a00000000000000000000', sev: 'warn', ts: 1700000600 },
    { seq: 3, code: 3, args: 'e803000000000000000000', sev: 'error', ts: 1700001200 },
    { seq: 4, code: 4, args: '0100000000000000000000', sev: 'error', ts: 1700001800 },
  ],
};

function send(res: ServerResponse, body: unknown, headers?: Record<string, string>) {
  res.setHeader('Content-Type', 'application/json');
  if (headers) for (const [k, v] of Object.entries(headers)) res.setHeader(k, v);
  res.statusCode = 200;
  res.end(JSON.stringify(body));
}

export function mockApi(): Middleware {
  return (req, res, next) => {
    // req.url is undefined only for a malformed request line, which
    // never happens in dev; default to '/' so the split below is safe.
    const url = (req.url ?? '/').split('?')[0];

    // CSRF token endpoint.
    if (url === '/' && req.method === 'HEAD') {
      res.setHeader('X-CSRF-Token', 'dev-csrf-token');
      res.statusCode = 200;
      res.end();
      return;
    }

    // Session endpoints. The mock accepts any
    // credentials: POST /login arms the session and 302-redirects to
    // the dashboard, mirroring the board so the login form's native
    // submit lands on `/`; POST /logout clears it and returns to
    // /login.
    if (url === '/login' && req.method === 'POST') {
      authed = true;
      res.statusCode = 302;
      res.setHeader('Location', '/');
      res.end();
      return;
    }
    if (url === '/logout' && req.method === 'POST') {
      authed = false;
      res.statusCode = 302;
      res.setHeader('Location', '/login');
      res.end();
      return;
    }

    if (!url.startsWith('/api/')) return next();

    // Dev toggle: expire the session so the next /api call 401s,
    // exercising the SPA's redirect-to-login without a board. Open
    // http://localhost:5173/api/__mock/expire in another tab while
    // the dashboard is up; the Sign in button (POST /login) re-arms it.
    if (url === '/api/__mock/expire') {
      authed = false;
      send(res, { authed });
      return;
    }

    // Once expired, every /api/* answers 401 exactly like the board's
    // REST listener does for an anonymous request, driving the SPA's
    // session-expiry redirect.
    if (!authed) {
      res.statusCode = 401;
      res.setHeader('Content-Type', 'application/json');
      res.end(JSON.stringify({ message: 'unauthorized' }));
      return;
    }

    // Mutating endpoints just acknowledge.
    if (req.method === 'POST' || req.method === 'PATCH') {
      send(res, { ok: true });
      return;
    }

    switch (url) {
      case '/api/info': return send(res, info());
      case '/api/config': return send(res, CONFIG);
      case '/api/system/info': return send(res, SYSTEM_INFO);
      case '/api/system/hardware': return send(res, HARDWARE);
      case '/api/system/asic': return send(res, ASIC);
      case '/api/system/thermal': return send(res, THERMAL);
      case '/api/system/temperature': return send(res, temperatures());
      case '/api/system/cooling': return send(res, COOLING);
      case '/api/system/pools': return send(res, POOLS);
      case '/api/system/network': return send(res, NETWORK);
      case '/api/system/events': return send(res, EVENTS);
      case '/api/system/events/catalog': return send(res, EVENTS_CATALOG);
      default:
        res.statusCode = 404;
        res.setHeader('Content-Type', 'application/json');
        res.end(JSON.stringify({ message: 'mock: no route for ' + url }));
    }
  };
}
