# S3 Browser

A browser for S3-compatible storage (MinIO, AWS S3, and any compatible server)
for OpenIDEA. It opens as a tool window (`location = "right"`) with a
"buckets → folders → objects" tree and toolbar buttons for interacting with the
storage.

> **Русская версия:** [README.ru.md](README.ru.md)

## Features

- **List buckets** — root `GET /`.
- **List objects** — `ListObjectsV2` with `delimiter=/`; folders show as
  separate nodes, and the tree expands lazily.
- **Create bucket** — "Create bucket" button + a name prompt.
- **Upload** — pick a local file and upload it into the selected bucket/folder.
- **Download** — text objects are saved into the currently open project (with an
  overwrite confirmation); binary objects go to the plugin's private directory.
  The notification has an **Open folder** button (macOS) that reveals the save
  location in Finder.
- **Delete** — an object or bucket, only after confirmation (`host::confirm`).

Every request is signed with **AWS Signature V4** (HMAC-SHA256) implemented in
pure Rust (`sha2` + `hmac`) — the plugin is self-contained and needs no external
CLI.

## Build

```sh
rustup target add wasm32-wasip2
cargo test
cargo build --release --target wasm32-wasip2
cp target/wasm32-wasip2/release/depishev_openidea_s3_browser.wasm dist/plugin.wasm
```

The SDK is pinned to OpenIDEA `v0.1.58` (plugin API 1.21).

## Install for development

The plugin is linked, not installed from the marketplace:

- run `openidea-plugin link /path/to/openidea-s3-browser`, or
- add the folder to `links.json` in the IDE's plugins directory:

```json
{ "paths": ["/Users/depishev/Documents/pet-projects/openidea-s3-browser/openidea-s3-browser"] }
```

Then open **Settings › Plugins › Reload** and approve the requested capabilities.

## Package

```sh
./pack.sh depishev.key
```

`pack.sh` builds the component, runs `openidea-plugin check` and writes the
signed `.oiplugin` (publisher `depishev`).

## Configure

In **Settings › Plugins › S3 Browser**:

- **Endpoint** — base URL of the storage. Defaults to `http://localhost:9000`
  (MinIO). Use `https://s3.amazonaws.com` for AWS S3.
- **Region** — the region used for signing. MinIO accepts any value
  (`us-east-1`).
- **Access key / Secret key** — credentials.
- **Session token** — optional, for temporary credentials.
- **Timeout (ms)** — timeout for one request (default `30000`).

> **About the secret.** Because AWS Signature V4 must be computed inside the
> plugin, the secret key is stored in the IDE settings in plain text (not in the
> system keychain). Use scoped/dedicated credentials and, ideally, global
> settings so the key never ends up in a project's git.

For local testing, bring up silo (an open MinIO fork):

```sh
docker run -d --name silo -p 9000:9000 -p 9001:9001 \
  -e MINIO_ROOT_USER=minioadmin \
  -e MINIO_ROOT_PASSWORD=change-me-long-password \
  -v "$PWD/data:/data" \
  docker.io/pgsty/silo:RELEASE.2026-11-12T00-00-00Z server /data --console-address ":9001"
```

then set `endpoint = http://localhost:9000`, `region = us-east-1`,
`accessKey = minioadmin`, `secretKey = change-me-long-password`.

Live signature tests (run while silo is up): `cargo test -- --ignored`.

## Capabilities

- `storage`, `events` — required (settings cache, reacting to settings changes).
- `net:setting:endpoint` / `net.http:setting:endpoint` — the host from the
  `endpoint` setting (HTTPS / plain HTTP), approved when applied.
- `net:localhost` — the MinIO default on the loopback.
- `net:s3.amazonaws.com` — the AWS default.
- `fs.read:~` — reading the file chosen for upload (under the home directory).
- `project.read`, `project.write` — saving downloaded text objects into the
  open project.
- `process:uname`, `process:open` / `process:xdg-open` / `process:explorer` —
  the "Open folder" notification action (detects the OS and opens the folder in
  Finder / the file manager).

## Limitations (v0.1.0)

- Path-style addressing only (fine for MinIO; virtual-host not yet).
- No pagination: at most 1000 objects per listing level.
- Objects are downloaded/uploaded whole; the host response limit is 16 MiB.
- Deleting a bucket requires it to be empty (as in S3).
