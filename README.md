# Yuzuri

Yuzuri is a small, cooperative lease registry for shared resources. A client
acquires a time-limited lease, renews it while needed, and releases it when
finished. If a client disappears, the lease expires and another client can
acquire the resource.

Resources and holders are application-defined strings. Yuzuri does not know
what a resource represents or what kind of client is using it. For example, a
team may coordinate access to a shared browser or another interactive session.

## Guarantees and boundaries

- For each registered resource, at most one lease is active in the registry at a time. SQLite transactions serialize competing acquisitions, including requests from separate Yuzuri processes using the same database on a filesystem with working SQLite locking.
- A lease is active while the server's current wall-clock time is strictly less than its expiration. Renewal and release require its lease ID and an unexpired lease. A lease cannot be revived after expiration; a stale ID cannot change a subsequent lease.
- Yuzuri records permission to use a resource. It does **not** monitor or stop resource usage, enforce exclusivity outside the registry, or guarantee that an operation has finished when a lease expires. Participants must acquire before use, stop initiating operations if they cannot confirm renewal before expiry, and re-acquire and inspect the resource before resuming after expiry.
- Renewal sets the expiry to the later of the current expiry and server time plus the requested TTL; it never shortens a lease. There is no queue, fairness guarantee, or maximum total tenure. A reported expiry can move if the holder renews.
- Expirations use the host wall clock. Keep the clock accurate and avoid backward clock adjustments: a clock jump can alter when leases are considered active. Use one reliable host clock for all processes sharing a database.
- A successful write is stored in SQLite across restarts. If the response to an acquisition is lost, the client cannot recover its lease ID and must wait for the lease to expire before acquiring again.

## Run

Requires Rust and Cargo. From a checkout:

```sh
cargo run --release
```

The server binds to `127.0.0.1:8080` and creates `yuzuri.db` in the current
directory. Set `YUZURI_BIND` to a socket address or `YUZURI_DB` to a database
path to change these defaults. For example:

```sh
YUZURI_BIND=127.0.0.1:9000 YUZURI_DB=./leases.sqlite cargo run --release
```

For release, installation, backup, and upgrade guidance, see
[Deployment](docs/deployment.md).

Yuzuri has **no authentication, authorization, or TLS**. The default loopback
binding is intended for a trusted local environment. Anyone who can reach the
API can register resources, claim leases, and read holder and purpose fields.
Do not expose it to untrusted networks without an authenticated, encrypted
access layer. A lease ID is a bearer capability for renewing or releasing that
lease: keep it secret, including from HTTP access logs and shell history. The
API deliberately excludes lease IDs from resource listings and conflict
responses.

## HTTP-accessible documentation

The running server provides the [HTTP API guide](docs/api.md) as UTF-8
Markdown at `GET /docs`, `GET /docs/`, and `GET /docs/guide.md`. These
endpoints return the same guide without requiring browser rendering or an
external network connection. `GET /` redirects to `/docs`. For example:

```sh
curl -sS http://127.0.0.1:8080/docs/guide.md
```

The guide is embedded in the server at build time, so it matches the installed
version. The examples below use the default server address; replace it with
the address of the server you are using.

## HTTP API

See the [HTTP API guide](docs/api.md) for requests, responses, and lease
semantics. The running server also serves this guide at `/docs`.

## Development

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```

Licensed under the [MIT License](LICENSE).
