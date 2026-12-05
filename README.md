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

The running server provides this guide as UTF-8 Markdown at `GET /docs`,
`GET /docs/`, and `GET /docs/guide.md`. These endpoints return the same
documentation and do not require browser rendering or an external network
connection. For example:

```sh
curl -sS http://127.0.0.1:8080/docs/guide.md
```

The guide is embedded in the server at build time, so it matches the installed
version. The examples below use the default server address; replace it with
the address of the server you are using.

## HTTP API

Lease and resource requests and successful responses use JSON, except successful
release, which has an empty body. Malformed requests may receive a plain-text
error response. Expiration times are Unix epoch milliseconds from the server's
clock. TTLs are integer seconds from 1 to 86400 inclusive. Resource IDs are
1–128 ASCII letters, digits, `-`, `_`, or `.`. Holder and optional purpose are
nonempty, at most 256 UTF-8 bytes, and cannot contain control characters.

Register a resource:

```sh
curl -sS -X POST http://127.0.0.1:8080/resources \
  -H 'Content-Type: application/json' \
  -d '{"id":"shared-browser"}'
```

Acquire a lease:

```sh
curl -sS -X POST http://127.0.0.1:8080/resources/shared-browser/leases \
  -H 'Content-Type: application/json' \
  -d '{"holder":"operator-1","purpose":"maintenance","ttl_seconds":300}'
```

A successful request returns `201 Created` and, for example:

```json
{"lease_id":"550e8400-e29b-41d4-a716-446655440000","expires_at_ms":1796451000000}
```

Save the returned lease ID securely. If the resource is already leased, the
response is `409 Conflict` with the current `holder`, `purpose` (possibly
`null`), and `expires_at_ms`. No lease is granted to the requester.

Renew with the returned ID:

```sh
curl -sS -X POST "http://127.0.0.1:8080/resources/shared-browser/leases/$LEASE_ID/renew" \
  -H 'Content-Type: application/json' -d '{"ttl_seconds":300}'
```

A successful renewal returns `200 OK` with `lease_id` and the new
`expires_at_ms`. Release as soon as the resource is no longer needed:

```sh
curl -sS -X DELETE "http://127.0.0.1:8080/resources/shared-browser/leases/$LEASE_ID"
```

A successful release returns `204 No Content`. A stale, expired, or incorrect
lease ID returns `409 Conflict` with `{"error":"lease_inactive"}` for both
renewal and release. A client must not treat a failed or uncertain renewal as
permission to keep operating beyond its last confirmed expiry.

Inspect one resource or list all resources:

```sh
curl -sS http://127.0.0.1:8080/resources/shared-browser
curl -sS http://127.0.0.1:8080/resources
```

Each resource has an `id` and either a `lease` containing holder, purpose,
and expiry or `null` when available. Unknown resources return `404`; duplicate
registration returns `409`. Invalid input returns `400` (malformed JSON may
return `400` or `422`). Storage or clock failures return `503` and do not grant
a lease. Failed or interrupted responses can leave the outcome unknown; inspect
state and avoid assuming an operation succeeded or failed.

## Development

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```

Licensed under the [MIT License](LICENSE).
