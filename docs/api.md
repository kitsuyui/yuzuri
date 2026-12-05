# Yuzuri HTTP API

Yuzuri tracks time-limited, cooperative leases for named resources. Any client
can use the API: holder names and resource IDs are application-defined strings.
The API uses JSON requests and responses except where noted.

For the project overview, installation, and development information, see the
[README on GitHub](https://github.com/kitsuyui/yuzuri#readme).

## Before using a resource

1. Register the resource if it does not exist; inspect its current state.
2. Acquire a lease before starting work. Keep the returned `lease_id` secret.
3. Renew before the confirmed expiration if more time is needed.
4. Stop using the resource and release the lease as soon as the work finishes.

A resource has at most one active lease in Yuzuri's registry. This is a
cooperative agreement: Yuzuri does not monitor, stop, or physically prevent
resource use.

## Choosing, renewing, and releasing a lease

Treat `lease: null` as an observation, not permission to use the resource.
Request a lease and wait for `201 Created` before starting work. If the request
returns `409 Conflict`, do not use the resource.

Choose a TTL with enough time for the planned work, normal response delays, and
finishing any operation already started. For work that may take a long or
uncertain time, choose a reasonable initial TTL and renew as often as needed;
do not rely on one lease covering the whole task.

Renew well before the confirmed expiry whenever the remaining time may be
insufficient to finish the current work and release the resource. After a
successful renewal, use the returned `expires_at_ms` as the new confirmed
expiry. If renewal fails or its result is uncertain, do not start a new
operation. Finish safely and release while the last confirmed expiry is still
valid when possible. After expiry, stop using the resource; acquire a new
lease and inspect the actual resource before resuming.

When work finishes early, wait until any operation already started has
completed and the resource is no longer being used, then release the lease
promptly. Explicit release makes the resource available immediately instead of
making another client wait for expiry.

Expiry does not prove that a previous holder or its external operations have
stopped. Clients must choose adequate time, renew before it is needed, and not
continue resource use after their confirmed lease expires.

The API has no authentication, authorization, or TLS. Anyone who can reach it
can register resources, request leases, and read holder and purpose fields. A
lease ID is a bearer capability for renewal and release; do not expose it in
logs or shell history. Use a trusted local connection or a separately secured
access layer.

## Requests and values

Set `BASE_URL` to the origin through which you reached this server. For example,
the default local server uses `http://127.0.0.1:8080`; a gateway may use a
different origin. The examples below use `"$BASE_URL"`.

```sh
BASE_URL=http://127.0.0.1:8080
```

Replace this value with the origin that serves the API guide when using a
gateway or another access path.

- Resource IDs contain 1–128 ASCII letters, digits, `-`, `_`, or `.`.
- `holder` and optional `purpose` must contain non-whitespace text, be at most
  256 UTF-8 bytes, and contain no control characters.
- `ttl_seconds` is an integer from 1 to 86400 inclusive. The server calculates
  expiration using its wall clock; `expires_at_ms` is Unix epoch milliseconds.
- A lease is active only while server time is strictly earlier than its expiry.
  Clock adjustments can change when it is considered active.

## Register and inspect resources

```sh
curl -sS -X POST "$BASE_URL/resources" \
  -H 'Content-Type: application/json' \
  -d '{"id":"shared-resource"}'

curl -sS "$BASE_URL/resources"
curl -sS "$BASE_URL/resources/shared-resource"
```

Registration returns `201 Created` with a resource object; a duplicate ID
returns `409 Conflict` with `{"error":"resource_exists"}`. The list endpoint
returns an array, and an unknown resource returns `404 Not Found`. An individual
resource has this shape when available:

```json
{"id":"shared-resource","lease":null}
```

`lease: null` means there is no active lease in the registry. While leased,
`lease` contains `holder`, `purpose` (possibly `null`), and `expires_at_ms`.
Neither listings nor conflict responses disclose the lease ID.

## Acquire a lease

```sh
curl -sS -X POST "$BASE_URL/resources/shared-resource/leases" \
  -H 'Content-Type: application/json' \
  -d '{"holder":"operator-1","purpose":"maintenance","ttl_seconds":300}'
```

Success returns `201 Created`:

```json
{"lease_id":"550e8400-e29b-41d4-a716-446655440000","expires_at_ms":1796451000000}
```

Store the returned lease ID securely. If another active lease exists, the
server returns `409 Conflict` with its `holder`, `purpose`, and
`expires_at_ms`; no lease is granted. That expiry is not a reservation or a
promise of availability: the current holder may renew before it expires.
If the response to a successful acquisition is lost, the lease ID cannot be
recovered from the registry; wait for the lease to expire before trying again.

## Renew and release

Use the lease ID returned by acquisition as `LEASE_ID`:

```sh
curl -sS -X POST "$BASE_URL/resources/shared-resource/leases/$LEASE_ID/renew" \
  -H 'Content-Type: application/json' -d '{"ttl_seconds":300}'

curl -sS -X DELETE "$BASE_URL/resources/shared-resource/leases/$LEASE_ID"
```

A successful renewal returns `200 OK` with `lease_id` and `expires_at_ms`.
The new expiration is the later of the current expiry and server time plus the
requested TTL; renewal never shortens an existing lease. Renewal after expiry
is rejected and the client must acquire a new lease.

A successful release returns `204 No Content` with an empty body. A stale,
expired, or incorrect lease ID returns `409 Conflict` with
`{"error":"lease_inactive"}` for either renewal or release. A stale ID cannot
renew or release a later user's lease. There is no queue or fairness guarantee.

## Errors and uncertain results

Invalid input generally returns `400 Bad Request`; malformed or incompatible
JSON may return `400` or `422`, sometimes with a plain-text response. Storage
or clock failures return `503 Service Unavailable` and do not grant a lease.
A failed, interrupted, or timed-out request can have an unknown outcome.
Inspect the resource state and do not assume an uncertain request succeeded or
failed. Lease IDs are deliberately not recoverable through inspection.
