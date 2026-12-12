# REST API Reference

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

Documents the HTTP surface served by the firmware. The rustdoc of
`ubos-api` holds the `/api/*` surface: the request lifecycle, the
authentication, CSRF, CORS, the IP allow-list, the schemas and
`/api/config`.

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
through `ubos_http::http_worker_task!` (see the crate documentation of `ubos-http`).
Port 80 serves a `ubos_http::PrefixRouter` over
`ubos_api::RestApiService` (`ubos-api/src/rest.rs`), constructed with
`RestApiService::new`, and `ubos_webui::DashboardService`
(`ubos-webui/src/dashboard.rs`). Each handler seeds its credentials at
boot through `ubos_api::seed_api_credentials` and
`ubos_webui::seed_webui_credentials`. Port 8081 serves
`ubos_prometheus::PrometheusMetricsService` (`ubos-prometheus/src/lib.rs`);
a separate `ubos_metrics::metrics::run_ingest` task drains the push channel into
the shared metric map the service renders.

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
the page is open. See the crate documentation of `ubos-http` for the capacity model,
the depths of each board, and the RAM bound that caps them.

The last row is the exposition map and its render buffer. Each
board states them in its own `config.rs`. Every board in this tree
holds 128 series, except `esp32s3` and `rp2040`, which hold 64. The RAM
of those boards does not hold the larger map, and both ship without the
store. On every board, the buffer has
`METRIC_LINE_BYTES` for each series, so it holds a full map.
See "Footprint" in `docs/STRUCTURE.md`.
