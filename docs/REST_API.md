# REST API Reference

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

Documents the HTTP surface served by the firmware. Targets two audiences:
operators driving the on-device SPA and machine clients (e.g. Braiins
Deck) speaking REST. The schema is ours, not reference-device's; the shape mirrors
reference-miner where compatibility costs nothing.

## Servers

| Port | Crate             | Purpose                                                |
|------|-------------------|--------------------------------------------------------|
| 80   | `ubos-webui`      | dashboard SPA, login, logout, logos                    |
| 80   | `ubos-api`        | JSON REST API (`/api/*`)                               |
| 8081 | `ubos-prometheus` | Prometheus text-format exposition at `/metrics`        |

Port 8081 and `_prometheus._tcp.local.` exist only in a build with the
`metrics` feature, as `METRICS.md` describes.

Port 80 carries both surfaces behind one router. A path that starts with
`/api/` reaches `ubos-api`. Every other path reaches `ubos-webui`.

Discoverable via mDNS: `_http._tcp.local.` (port 80),
`_ubos._tcp.local.` (port 80), `_prometheus._tcp.local.` (port 8081).
Two service types name one port. This is valid mDNS.

CAUTION: The firmware no longer binds port 8080. A machine client that
holds port 8080 in its configuration must move to port 80. A client that
finds the board over mDNS reads the port from the SRV record and needs no
change.

## Crate map

| Crate             | Role                                                                      |
|-------------------|---------------------------------------------------------------------------|
| `ubos-http`       | TCP accept loop, per-connection state machine, `Service` trait, `PrefixRouter`, the port 80 listener constants; `Status`, which pairs each status code with its reason phrase, and `StatusMessage`, which pairs a status with the message of its body; generic response helpers (`read_body`, `start_response`, `write_json_response`, `write_response`, `write_message`, `MAX_RESPONSE_HEADERS`) |
| `ubos-auth`       | shared HTTP middleware: allow-list, auth, sessions, CSRF, CSPRNG          |
| `ubos-api`        | REST handlers, `REST_API_SERVICE` mDNS entry, schema types                |
| `ubos-prometheus` | the port 8081 scrape service and its `_prometheus` mDNS entry             |
| `ubos-webui`      | Zopfli-gzipped `index.html` / `login.html`, `dashboard-logo.svg` and `login-logo.svg`, with the brand's tab icon inlined into each page; dashboard handler; `WEBUI_SERVICE` mDNS entry |
| `ubos-mdns`       | DNS-SD responder; per-service registration via `declare_service!`         |
| `ubos-metrics`    | Metric types, the metric store and its render                             |

Each listener is served by a fixed pool of accept-loop workers spawned
through `ubos_http::http_worker_task!` (see `docs/HTTP_LISTENERS.md`).
Port 80 serves a `ubos_http::PrefixRouter` over
`ubos_api::RestApiService` (`ubos-api/src/rest.rs`), constructed with
`RestApiService::new`, and `ubos_webui::DashboardService`
(`ubos-webui/src/dashboard.rs`). Each handler seeds its credentials at
boot through `ubos_api::seed_api_credentials` and
`ubos_webui::seed_webui_credentials`. Port 8081 serves
`ubos_prometheus::PrometheusMetricsService` (`ubos-prometheus/src/lib.rs`);
a separate `ubos_metrics::metrics::run_ingest` task drains the push channel into
the shared metric map the service renders.

## Request lifecycle

The router reads the request path first. A path that starts with `/api/`
reaches the REST handler. Every other path reaches the dashboard
handler. The two route tables do not overlap. Each handler then runs its
own chain, and the two chains differ only where this section says so.

### Dashboard handler

1. **IP allow-list** (`ubos-auth/src/allow_list.rs`). Off-list peers get
   `401` with body `{"message":"Client not in allowed network range"}`,
   before any auth attempt.
2. **Authentication** (`ubos_auth::auth::authenticate`,
   `ubos-auth/src/auth.rs`). Anonymous routes (`/login`, `/dashboard-logo.svg`,
   `/login-logo.svg`) skip. Everything else requires either `Authorization: Basic …` or a
   valid `session=` cookie. Failure: `401`,
   `WWW-Authenticate: Basic realm="ubos"`.
3. **CSRF** (session-authenticated, state-changing only). `POST` from a
   session client carrying a prior session cookie must include an
   `X-CSRF-Token` header matching a token bound to that session. Basic
   clients are exempt. Anonymous `POST /login` (no active session
   cookie) is exempt. Failure: `403`,
   `{"message":"CSRF token invalid or missing"}`.
4. **Routing**. Known paths: `/`, `/login`, `/logout`, `/dashboard-logo.svg`,
   `/login-logo.svg`.
   Wrong method on a known path → `405`. Unknown path → `404`.

### REST handler

1. **IP allow-list** (`ubos-auth/src/allow_list.rs`). Same check as the
   dashboard handler.
2. **Authentication** (`ubos_auth::auth::authenticate`,
   `ubos-auth/src/auth.rs`). Every route under `/api/` requires auth.
   There are no anonymous endpoints. Anonymous requests receive `401`
   with `WWW-Authenticate: Basic realm="ubos"`.
3. **CSRF** (session-authenticated, state-changing only). `POST`,
   `PATCH`, `DELETE` from a session client must carry an `X-CSRF-Token`
   header matching a token bound to that session. Basic clients are
   exempt. Failure: `403`,
   `{"message":"CSRF token invalid or missing"}`.
4. **Routing**. `/api/system/*` is dispatched first (`system::dispatch`),
   then `/api/info` and `/api/config`. Wrong method on a known path →
   `405`. Unknown path → `404`.

Both handlers share the credential store, the session table and the CSRF
table, so a session started on the login form authenticates an API call
from the same page.

## Endpoints

`Auth` column: **none** = anonymous, **any** = Basic or session,
**+CSRF** = session also needs `X-CSRF-Token`.

### Pages

| Method | Path           | Auth        | Description                                                       |
|--------|----------------|-------------|-------------------------------------------------------------------|
| GET    | `/`            | session     | Dashboard SPA; gzipped; issues fresh `X-CSRF-Token` header |
| GET    | `/login`       | none        | Login form; gzipped                                          |
| POST   | `/login`       | none        | Form `username=&password=`; sets `session=` cookie on success     |
| POST   | `/logout`      | session     | Invalidates session, clears cookie                                |
| GET    | `/dashboard-logo.svg` | none | The wordmark of the dashboard; `Cache-Control: public, max-age=86400` |
| GET    | `/login-logo.svg`     | none | The wordmark of the login page; `Cache-Control: public, max-age=86400` |

Anonymous `GET /` is rewritten to `302 Found → /login`.

### REST API

The `/api/*` surface is described in [`ubos/ubos-api/openapi.json`](../ubos/ubos-api/openapi.json).
That file is an OpenAPI 3.1 document. The `ubos-api` host tests
generate it from the request and response types, and the test
`committed_document_is_current` fails when the file and the types
disagree. The generator is built only with the `schema` feature, so a
plain `cargo test` writes nothing. To regenerate the file, run this in
the `host` shell from `ubos/ubos-api`, then commit the file:

```sh
UBOS_OPENAPI_WRITE=1 cargo test --no-default-features --features schema
```

The OTA upload routes and their headers are in that document. The
flash layout is in `docs/OTA.md`.

### Events

`GET /api/system/events` and `GET /api/system/events/catalog` serve the
event ring. The crate documentation of `ubos-events`, in
[`ubos/ubos-events/src/lib.rs`](../ubos/ubos-events/src/lib.rs),
describes the answer of each route, the `since` query and the width of
each argument in the catalog.

### Metrics (port 8081)

| Method | Path       | Description                                                |
|--------|------------|------------------------------------------------------------|
| GET    | `/metrics` | Prometheus text exposition (`text/plain; version=0.0.4`)   |

No auth, no allow-list. Any other path → `404`; any other method on
`/metrics` → `405 Allow: GET`.

## Schemas

`/api/system/*` response structs derive `serde::Serialize` with
`#[serde(rename_all = "camelCase")]`. ubos-api-owned schemas live in
their own modules under `ubos-api/src/schema/`; `MiningInfo`,
`ThermalInfo`, and `CoolingInfo` live in `ubos-config` (alongside the
bounds they carry) and are served at `/api/system/asic`,
`/api/system/thermal`, and `/api/system/cooling`.
`ConfigUpdate` (the `/api/config` GET response and POST body) uses
serde's default snake_case naming so the wire shape matches the
ubos-config field names; consumers of `/api/config` decode keys like
`sample_interval_ms` and `fixed_fan_pwm`. Bodies are
serialized with `serde-json-core`. The `/api/system/*` handlers share
one 2 KiB stack scratch buffer (`SCRATCH_SIZE`,
`ubos-api/src/system.rs`). `/api/config` serializes into its own,
larger buffer (`CONFIG_RESPONSE_BUFFER_SIZE`, `ubos-api/src/rest.rs`),
sized from a measured worst-case body.

The old top-level `tuning` and `miner.algorithm` fields no longer apply.
The configuration schema hash changes. No version in
`ubos/ubos-config/src/versions/` has the schema from before this change, so
the firmware cannot upgrade a configuration stored before it.
The firmware loads the defaults instead.

`miner.tuning` uses serde's externally tagged enum shape. A fixed target
is `{"Fixed":{"frequency_khz":525000,"voltage_mv":1400}}`; a power target
is `{"Power":{"input_power_mw":44000,"efficiency_mj_per_th":40000}}`.

The input power must lie in `bounds.inputPowerMw` of `/api/system/asic`.
The efficiency is the input power for each TH/s of theoretical hashrate,
which is one hash for each core in each clock cycle.
The tuner stops its ramp at the frequency that gives this efficiency
at the target power. The API refuses a zero efficiency.

Each `pool` entry carries an optional `weight` (unsigned integer,
`0..=100000`) that sets its share of dispatched work in the ratio
scheduler. An absent key defaults to 0, which marks the slot
backup-only: it is mined solely when no weighted slot has work, so a
weightless pool list keeps the primary-plus-backups behavior. When
every entry is 0 the first slot is treated as weighted. Weights take
effect at runtime on the same config-watch publish that restarts the
pool sessions; the delivered split is observable via the
`pool_work_shares{pool=...}` metric.

A board that runs a fee slot serves its entry as `fee`, one entry of
the same shape as a `pool` entry, beside the operator's list, and the
share of the work the slot takes as `fee_permille`, in thousandths.
The board states both and the operator cannot edit them. A `GET` on a
board that runs no fee slot has neither key. A `POST` that carries
`fee` or `fee_permille` back is accepted and the fields are ignored,
so a `POST` of the `GET` body leaves the list as it was.

The `thermal` section has a dangerous temperature for each kind of
reading that the machine measures. `dangerous_chip_temp` is the halt
threshold of the chip readings, and `dangerous_hashboard_temp` is the
halt threshold of the hashboard readings. If a machine does not read a
kind, the field of that kind is `null`. The API refuses a `thermal` that
adds or removes a kind. If the machine reads both kinds,
`dangerous_hashboard_temp` must not be above `dangerous_chip_temp`.

The `cooling` section carries `mode`, either `"auto"` or `"fixed"`,
alongside `fixed_fan_pwm` and `min_fan_pwm`, both 0-100. Each duty is
validated on its own, independently of the mode, so one can be edited
while the other governs the fan. The thermal thresholds and the target
temperature are integers in millicelsius, so `67000` is 67 °C. A fixed
duty of 0 is accepted. The mining halt protects the board.

`target` is the one reading that the PID follows, and the temperature
that the PID holds it at:

```json
{"source": "chip", "statistic": "max", "temp": 80000}
```

`source` is `"chip"` or `"hashboard"`, and the machine must measure that
kind. `statistic` is `"max"` or `"mean"` of the readings of that kind.
`temp` is validated under both modes. It must stay below the dangerous
temperature of its kind, and that rule is what bounds how low that
dangerous temperature can be set. If there are readings, but none of
the target's kind, the fan runs at full. If the window of the thermal
filter holds no readings, the fan also runs at full. In both cases, the
fan runs at full until the target's kind reads again. This applies under
both modes.

Under `"fixed"` the fan holds `fixed_fan_pwm`. No PID runs, so
`min_fan_pwm`, which bounds PID output, does not apply, and
`target` does not steer the fan. It steers the
fan again from the first thermal reading after the mode returns to
`"auto"`. Until that reading lands, the control tick raises the duty to
`min_fan_pwm` but never lowers it. A fixed duty below the floor does not
survive the switch. A duty above the floor is held until the PID takes
over. The cooling failsafes do not depend on the mode — a sensor fault,
a stalled thermal task and an idle board force the fan to full under
either. An idle board does so when the window of the thermal filter
holds no readings, because it publishes no temperature to steer by.

`API_VARIANT = "ubos-0.3"` (`ubos-api/src/schema/mod.rs:51`) ships on
every versioned response. Clients dispatch on this string rather than
treating ubos as a reference-device; the minor bumps on each schema-breaking
change while pre-1.0.

## Authentication

Two paths share a single credential store
(`pub static CREDENTIALS` at `ubos-auth/src/auth.rs:113`, seeded from
the persisted `config.api` section at boot via `set_credentials` and
refreshed on each config watch publish; `init_credentials` supplies the
`root` / `root` fallback only when the store is empty).

**HTTP Basic** — `Authorization: Basic <base64>`. Stateless,
re-validated per request, exempt from CSRF. Use this for machine
clients. Credentials are compared in constant time.

**Session cookie** — `POST /login` with a form body issues a 32-char
base64url token in `Set-Cookie: session=<token>; HttpOnly;
SameSite=Lax; Path=/`. The token is looked up in a fixed
`FnvIndexMap<_, _, 8>` with 24 h TTL; the oldest entry is evicted on
overflow so a tab refresh cannot lock out parallel tabs. See
`ubos-auth/src/session.rs`.
Lax still sends the cookie on a cross-site top-level GET navigation,
and a cookie ignores the port. So every GET route on the dashboard and
on the API server must have no side effects.

Credentials are plaintext, not hashed. They are seeded from the
persisted `config.api` section at boot and refreshed whenever the
config watch publishes, so a `POST /api/config` change takes effect at
runtime and persists across reboots.

## CSRF

State-changing requests from session clients carry `X-CSRF-Token`.
The token is minted on `GET /` (single-use, bound to the issuing
session, 1 h TTL) and stored in `FnvIndexMap<_, _, 16>` at
`ubos-auth/src/csrf.rs`. Mismatched session id or expired token → `403`.

Basic auth bypasses the check; the `Authorization` header already
proves identity per request without any ambient browser credentials to
forge.

## CORS

The firmware sends no CORS headers on port 80 and answers no preflight.
The SPA and the API share one origin, so the browser applies no
cross-origin restriction and each API call costs one request.

CAUTION: Do not return a CORS header on port 80. The earlier design on
port 8080 echoed the request origin with
`Access-Control-Allow-Credentials: true`. Every page in the browser then
had read access to the API.

The session cookie was not what that echo reached, because
`dashboard.rs` sets it `SameSite=Lax`, which a cross-site fetch
never carries. It reached the `Basic`
credentials. The API answers a 401 with
`WWW-Authenticate: Basic realm="ubos"`, so the browser sends the
credentials it holds for that origin on its own. One origin needs no such
header.

The metrics listener on port 8081 is the one cross-origin surface. It
answers with a wildcard `Access-Control-Allow-Origin` and takes no
credentials.

The IP allow-list is the security boundary: only clients on the RFC 1918
LAN can reach the surface at all.

## IP allow-list

Network-level screen applied before auth (`ubos-auth/src/allow_list.rs`).
Default ranges (`DEFAULT_ALLOW_LIST`):

- `10.0.0.0/8`
- `172.16.0.0/12`
- `192.168.0.0/16`
- `169.254.0.0/16`

IPv4-mapped IPv6 (`::ffff:x.x.x.x`) is unwrapped and checked as IPv4.
Native IPv6 is rejected until a v6 list is added.

## mDNS

Each service-owning crate declares its advertisement at the call site
that owns the port:

```rust
ubos_mdns::declare_service!(
    pub REST_API_SERVICE = ubos_mdns::ServiceEntry {
        service: "_ubos",
        port: ubos_http::consts::Http::PORT,
        txt_keys:   &["path"],
        txt_values: &["/api/"],
    }
);
```

A board names its own entries to `ubos_firmware::mdns_services!`, which
adds `PROMETHEUS_SERVICE` only in a build with the `metrics` feature,
and passes the slice it returns to `ubos_mdns::run_mdns`. Responder code in
`ubos-mdns/src/responder.rs` runtime-appends `board=` and `mcu=` TXT
pairs per service. No `linkme` is used.

Today the workspace advertises:

| Service        | Port | Declared in                                  |
|----------------|------|----------------------------------------------|
| `_http`        | 80   | `ubos-webui/src/lib.rs`                      |
| `_ubos`        | 80   | `ubos-api/src/lib.rs`                        |
| `_prometheus`  | 8081 | `ubos-prometheus/src/lib.rs`, `metrics` only |

Hostnames are composed per-board in each firmware's `config.rs` from
the `MDNS_HOSTNAME_BASE` const and the last MAC byte.

## Static assets

| Asset            | Source                       | Encoding | Cache                       |
|------------------|------------------------------|----------|-----------------------------|
| Dashboard SPA    | `ubos-webui/index.html`      | gzip     | `Cache-Control: no-store`   |
| Login form       | `ubos-webui/login.html`      | gzip     | `Cache-Control: no-store`   |
| Dashboard logo   | `$UBOS_BRAND/dashboard-logo.svg` | gzip | `public, max-age=86400`     |
| Login logo       | `$UBOS_BRAND/login-logo.svg` | gzip     | `public, max-age=86400`     |
| Tab icon         | `$UBOS_BRAND/favicon.*`      | inlined  | rides inside each page      |

Assets are Zopfli-gzipped at build time by `ubos-webui/build.rs` and
embedded via `include_bytes!`; no runtime compression cost. The tab icon
is the exception. It has no path of its own: `build.rs` encodes it into
a `data:` URI that each page links, so a page load asks for the page and
the wordmark and nothing more. A board answers as few as two requests at
once, and a third request costs the page its wordmark. Safari is the
exception on the Forge brand. It does not show an SVG tab icon, and it
can ask the board for `/favicon.ico` instead. `brand/README.md` gives
the reason that the Forge brand accepts this cost.

## Limits and timeouts

| Constant                          | Value      | Location                              |
|-----------------------------------|------------|---------------------------------------|
| `Net::SOCKET_TIMEOUT`             | 10 s       | `ubos-core/src/consts.rs`             |
| `Http::PORT`                      | 80         | `ubos-http/src/consts.rs`             |
| `Http::RX_BUFFER_SIZE`            | 2048 B     | `ubos-http/src/consts.rs`             |
| `Http::TX_BUFFER_SIZE`            | 2048 B     | `ubos-http/src/consts.rs`             |
| `Http::REQUEST_BUFFER_SIZE`       | 2048 B     | `ubos-http/src/consts.rs`             |
| `Http::SOCKET_TIMEOUT`            | 10 s       | `ubos-http/src/consts.rs`             |
| `Http::IDLE_TIMEOUT`              | 3 s        | `ubos-http/src/consts.rs`             |
| `Prometheus::PORT`                | 8081       | `ubos-prometheus/src/lib.rs`          |
| `MAX_SESSIONS`                    | 8          | `ubos-auth/src/session.rs`            |
| `SESSION_TTL_SECS`                | 86 400     | `ubos-auth/src/session.rs`            |
| `MAX_TOKENS` (CSRF)               | 16         | `ubos-auth/src/csrf.rs`               |
| `CSRF_TTL_SECS`                   | 3 600      | `ubos-auth/src/csrf.rs`               |
| `HttpPoolSizes::http`             | 1 to 8     | `ubos-machine/src/control_board.rs`   |
| `HttpPoolSizes::metrics`          | 1 to 5     | `ubos-machine/src/control_board.rs`   |
| `MAX_METRICS`                     | per board  | each board's `src/config.rs`          |
| `METRICS_RESPONSE_BYTES`          | per board  | each board's `src/config.rs`          |
| `METRICS_CHANNEL_DEPTH`           | per board  | each board's `src/config.rs`          |

Each listener is served by a fixed pool of accept-loop workers. Port 80
keeps a connection alive, so an open dashboard holds one slot for as
long as the page is open. See `docs/HTTP_LISTENERS.md` for the capacity
model, the per-board depths, and the RAM bound that caps them.

The last two rows are the exposition map and its render buffer. Each
board states them in its own `config.rs`. Every board in this tree
holds 128 series, except `esp32s3` and `rp2040`, which hold 64. The RAM
of those boards does not hold the larger map, and both ship without the
store. On every board, the buffer has
`METRIC_LINE_BYTES` for each series, so it holds a full map.
See "Footprint" in `docs/STRUCTURE.md`.

## Out of scope

No TLS on either listener. No WiFi or NVS. No log streaming.
Time-series ring buffer behind `/api/system/statistics` is wired but
not yet populated.
