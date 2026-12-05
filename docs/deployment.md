# Deployment

Yuzuri is a single process that keeps lease state in a SQLite database. The
process and the database need durable storage; no external service is required.

## Release flow

1. Set the package version in `Cargo.toml`.
2. Run the local verification commands below.
3. Merge the version change into `main`.
4. Create and push an annotated tag named `v<package-version>` at that merge
   commit.
5. The Release workflow checks that the tag and package versions match and that
   the tagged commit is reachable from `main`. It builds archives for Linux
   x86_64 and macOS on Apple Silicon and Intel, creates `SHA256SUMS`, then
   creates a GitHub Release with the archives and manifest.

The workflow does not deploy to a host. Releasing an archive and choosing a
host deployment are intentionally separate actions, because Yuzuri does not
own the resources that its clients coordinate.

Pull requests use the same build matrix and checksum verification. Their
artifacts carry the immutable SHA of GitHub's checked-out test merge commit,
so the archive identifies the revision that the workflow actually built and
tested. They are retained only as workflow artifacts; they never create a
GitHub Release or receive write permissions.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
git tag -a v0.1.0 -m 'Release v0.1.0'
git push origin v0.1.0
```

Before creating the tag, confirm that the commit is the intended `main`
revision. Do not retag or replace an already published release: issue a new
version instead.

## Host installation

Download the host archive and `SHA256SUMS` from the same GitHub Release. The
archives contain one executable named `yuzuri`. Verify exactly the archive you
will install before extracting it:

```sh
release=v0.1.0
target=x86_64-unknown-linux-gnu
base="https://github.com/kitsuyui/yuzuri/releases/download/$release"
curl -fLO "$base/yuzuri-$target-$release.tar.gz"
curl -fLO "$base/SHA256SUMS"
grep "  yuzuri-$target-$release.tar.gz$" SHA256SUMS | sha256sum -c -
```

On macOS, replace the final command with:

```sh
grep "  yuzuri-$target-$release.tar.gz$" SHA256SUMS | shasum -a 256 -c -
```

The manifest detects an accidental or altered archive relative to the release
asset that supplied it. It is not signed and does not by itself provide a
provenance or publisher-identity guarantee. Obtain the release from the
expected repository and apply any stronger verification policy required by the
host operator.

Store the SQLite database outside the extracted release directory. This makes
binary upgrades replaceable without moving active lease state. The account that
runs the service must have exclusive read/write access to the database and its
adjacent SQLite `-wal` and `-shm` files.

Use a loopback bind address unless an authenticated and encrypted proxy is in
front of Yuzuri. The server has no built-in authentication or TLS, and a lease
ID authorizes renewal and release.

## Example service unit

The following systemd unit is an example only. Adapt its account, paths,
backup policy, and network access controls to the host. It intentionally uses
a stable data directory and a versioned executable location.

```ini
[Unit]
Description=Yuzuri cooperative lease registry
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=yuzuri
Group=yuzuri
StateDirectory=yuzuri
Environment=YUZURI_BIND=127.0.0.1:8080
Environment=YUZURI_DB=/var/lib/yuzuri/leases.sqlite
ExecStart=/opt/yuzuri/current/yuzuri
Restart=on-failure
RestartSec=2
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/yuzuri

[Install]
WantedBy=multi-user.target
```

After creating or updating the unit, use the host's normal service-management
procedure to reload the unit files and start the service. A production unit
should be supervised by one service manager; do not run multiple Yuzuri
processes against the same database.

## Upgrade, backup, and recovery

1. Record the current release and back up the SQLite database using a
   SQLite-consistent backup method. Copying only the main database file while a
   WAL is active is not sufficient.
2. Stop the managed service so no process can write the database.
3. Replace the executable while retaining the database path and ownership.
4. Start the service through the same supervisor.
5. Check `GET /resources` through the intended access path.

There is no migration mechanism in the initial schema. Test a new binary with
a copy of production state before any future schema-changing release. Because
leases are based on the server wall clock, keep the host clock synchronized and
avoid restoring a database onto a host with a materially different clock.

Yuzuri cannot stop clients whose leases expire. After an outage or uncertain
request result, clients must inspect the resource state, acquire a new lease
when required, and inspect the actual resource before resuming work.
