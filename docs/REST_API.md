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
handler. The two route tables do not overlap. Each handler then runs the
same four steps, and the rustdoc of the item in the second column holds
the rules of each step.

| Step | Item | Answer on failure |
|------|------|-------------------|
| IP allow-list | `ubos_auth::gate::gate_identity` | `401`, `{"message":"Client not in allowed network range"}` |
| Authentication | `ubos_auth::gate::gate_identity` | `401` with `WWW-Authenticate: Basic realm="ubos"` |
| CSRF | `ubos_auth::gate::check_csrf` | `403`, `{"message":"CSRF token invalid or missing"}` |
| Routing | `system::route` in `ubos-api`, and the dashboard handler in `ubos-webui/src/dashboard.rs` | `404` for an unknown path, `405` for a wrong method |

The two handlers differ in two steps:

- **Authentication.** Every route under `/api/` requires authentication.
  The dashboard handler admits an anonymous request to `/login`,
  `/dashboard-logo.svg` and `/login-logo.svg`.
- **Routing.** The REST handler reads every path from one table,
  `system::ROUTES`. A query string takes no part in the match. Its `405`
  carries an `Allow` header that lists the methods of that path.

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
Each board builds its `ThermalInfo` from its hashboard descriptor. A
dangerous range in it is `null` for a kind of reading that the board
does not measure. The temperature sensors of the hashboard and the chip
descriptor tell which kinds the board measures.
`ConfigUpdate` (the `/api/config` GET response and POST body) uses
serde's default snake_case naming so the wire shape matches the
ubos-config field names; consumers of `/api/config` decode keys like
`cooldown_temp` and `fixed_fan_pwm`. Bodies are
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

The rustdoc of `ubos-config` holds the meaning and the rules of each
section of `/api/config`, and `openapi.json` carries the same text as
the description of each field. This table names the owner of each
section.

| Section | Types | Rules |
|---------|-------|-------|
| `pool`, `fee`, `fee_permille` | `PoolEntry`, and the fields of `ConfigUpdate` | `PoolEntry::validate`, `MAX_POOL_WEIGHT` |
| `thermal` | `ThermalConfig`, `TemperatureDescriptor` | `ThermalConfig::validate`, `ConfigUpdate::validate` |
| `cooling` | `CoolingUpdate`, `PidTarget`, `FanMode` | `CoolingConfig::validate_target` and the two duty validators |
| `miner` | `Tuning`, `PowerTarget`, `FrequencyVoltageTarget` | `Tuning::validate`, with the bounds of `/api/system/asic` |

`miner.tuning` has the variant name as its one key. A fixed target is
`{"Fixed":{"frequency_khz":525000,"voltage_mv":1400}}`. A power target
is `{"Power":{"input_power_mw":44000,"efficiency_mj_per_th":40000}}`.

`miner.allow_failed_chains` is a boolean, and a `miner` object must
hold it. If it is `true`, the machine mines without a chain that the
bring-up did not find present. If it is `false`, one failed chain
stops the machine. See "The failed chain stop" in `docs/MINING.md`.

`cooling.target` is one object:

```json
{"source": "chip", "statistic": "max", "temp": 80000}
```

Each temperature is an integer in millicelsius, so `67000` is 67 °C.

A dangerous limit of `thermal` that is `null` is off, and it does not
stop mining. The operator turns a limit off with a `POST` of `null`,
and turns it on again with a `POST` of a temperature. The firmware does
not keep the temperature of a limit that is off. The firmware refuses a
`thermal` in which both limits are `null`, so one limit stays on. It
also refuses a temperature for a kind of reading that the board does
not measure. `GET /api/system/thermal` tells which kinds the board
measures: the dangerous range of each other kind is `null`.

A firmware that reads an older config has no limit that is off. After
an OTA downgrade that keeps the config, each limit is on. A limit that
was off takes the factory value of the board. The downgrade lowers a
hashboard limit above the chip limit to the chip limit. It then lowers
a cooldown or a cooling target that is not below its limit. The older
firmware refuses a config without these changes. A machine that ran
above a limit that was off then stops, until the operator raises that
limit. This is intended: such a firmware stops at every limit of a
kind that the board measures.
`docs/OTA.md` tells which downgrade keeps the config.

`cooling.target.source` must name a kind of reading that the board
measures. `cooling.target.temp` must be less than the dangerous limit
of that kind, while that limit is on. The limit of the other kind does
not bound it, and the two limits have no order between them.

Nothing reads `thermal.cooldown_temp` yet: an overheat stop clears on
an acknowledge alone, however far the board cools. The config keeps the
value because the work that follows the limit switches needs it. The
firmware holds it in its range and below the highest dangerous limit
that is on.

A change of a pool `weight` takes effect when the config watch restarts
the pool sessions. The metric `pool_work_shares{pool=...}` shows the
split that the scheduler delivers.

The rustdoc of `ubos-cooling` says what the fan does with the cooling
values: under each mode, at a switch between the modes, while a
failsafe holds the fan at full, while the fan keeps its duty because
the PID temperature is missing, and while the rail is off. The crate
documentation in `ubos/ubos-cooling/src/lib.rs` names the item that
holds each rule.

`API_VARIANT = "ubos-0.5"` (`ubos-api/src/schema/mod.rs`) ships on
every versioned response. Clients dispatch on this string rather than
treating ubos as a reference-device; the minor bumps on each schema-breaking
change while pre-1.0.

## Authentication

A client authenticates in one of two ways. Both read one credential
store, which the firmware fills from the `config.api` section. A
`POST /api/config` that changes the credentials takes effect at once and
persists across a reboot. A board with an empty store accepts `root` /
`root`.

- **HTTP Basic.** Send `Authorization: Basic <base64>` with each
  request. The firmware checks it on each request and applies no CSRF
  step. Use this for a machine client.
- **Session cookie.** `POST /login` with a form body sets a `session=`
  cookie with `HttpOnly; SameSite=Lax; Path=/`. A session lasts 24 h.

CAUTION: Do not give a `GET` route a side effect. A `SameSite=Lax`
cookie travels on a cross-site top-level `GET` navigation, and a cookie
ignores the port.

The rustdoc of `ubos-auth` holds the rules: the `auth` module for the
credential store and the compare, and the `session` module for the
session table.

## CSRF

A session client must send `X-CSRF-Token` with each `POST`, `PATCH` and
`DELETE`. The firmware issues the token in the `X-CSRF-Token` header of
`GET /`. A token is valid for one request, for 1 h, and only for the
session that received it. A Basic client needs no token, because the
`Authorization` header proves the identity on each request.

The rustdoc of the `csrf` module in `ubos-auth` holds the rules of the
token table.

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

The firmware checks the peer address before the authentication. The
default list is the RFC 1918 private ranges and the link-local range
`169.254.0.0/16`. The firmware refuses a native IPv6 peer.
`DEFAULT_ALLOW_LIST` and `is_allowed` in `ubos-auth/src/allow_list.rs`
hold the list and the rule.

## mDNS

Each crate that owns a service declares its entry with
`ubos_mdns::declare_service!`. The rustdoc of that macro shows the form,
and the rustdoc of `ubos-mdns/src/responder.rs` describes the `board=`
and `mcu=` TXT pairs that the responder adds. A board names its entries
to `ubos_firmware::mdns_services!`, which adds `PROMETHEUS_SERVICE` only
in a build with the `metrics` feature.

The workspace advertises these services:

| Service        | Port | Declared in                                  |
|----------------|------|----------------------------------------------|
| `_http`        | 80   | `ubos-webui/src/dashboard.rs`                |
| `_ubos`        | 80   | `ubos-api/src/rest.rs`                       |
| `_prometheus`  | 8081 | `ubos-prometheus/src/lib.rs`, `metrics` only |

Each firmware composes its hostname in its `config.rs` from the
`MDNS_HOSTNAME_BASE` const and the last MAC byte.

## Static assets

`ubos-webui` owns the pages and the logos. The rustdoc of
`ubos-webui/build.rs` describes how the build compresses the pages and
why the tab icon rides inside each page. The module doc of
`ubos-webui/src/dashboard.rs` lists the routes. `brand/README.md` gives
the cost that the Forge brand accepts on Safari.

## Limits and timeouts

Each limit is a constant, and the rustdoc of the constant gives its
reason. This table names the owner of each group.

| Limits | Owner |
|--------|-------|
| Port, buffer sizes and the two timeouts of port 80 | `ubos_http::consts::Http` |
| Port, buffer sizes and timeouts of port 8081 | `ubos_prometheus::Prometheus` |
| Session count and session lifetime | `ubos-auth/src/session.rs` |
| CSRF token count and token lifetime | `ubos-auth/src/csrf.rs` |
| Pool depths, `HttpPoolSizes` | `ubos-machine/src/control_board.rs` |
| `MAX_METRICS`, `METRICS_RESPONSE_BYTES`, `METRICS_CHANNEL_DEPTH` | the `src/config.rs` of each board |

A fixed pool of accept-loop workers serves each listener. Port 80 keeps
a connection alive, so an open dashboard holds one slot for as long as
the page is open. See `docs/HTTP_LISTENERS.md` for the capacity model,
the depths of each board, and the RAM bound that caps them.

The last row is the exposition map and its render buffer. Each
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
