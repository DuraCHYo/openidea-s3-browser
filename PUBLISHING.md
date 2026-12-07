# Publishing S3 Browser

The plugin is published as a signed `.oiplugin` package through the community
registry at [l0ng-ai/openidea-plugins](https://github.com/l0ng-ai/openidea-plugins).

## Identity

- plugin id: `depishev.s3-browser`
- display name: `S3 Browser`
- publisher id: `depishev`
- signing key: `depishev.key` (secret)
- public key: `rgXOBOjQ/KRRv4EOeMMJB3A75j1XzGIMsm916uWK8ns=`

This is the **same publisher and key** as `depishev.ai-completion`. If you
already published that plugin, the `publishers/depishev.toml` entry exists and
you only add a new plugin entry below.

## 1. Build and sign

```sh
./pack.sh depishev.key
shasum -a 256 depishev.s3-browser-0.1.0.oiplugin
```

`pack.sh` runs the tests, builds `dist/plugin.wasm`, runs
`openidea-plugin check` and writes the signed package.

## 2. Put the repository on GitHub

From the plugin directory:

```sh
gh repo create <github-login>/openidea-s3-browser --public --source=. --remote=origin --push
```

## 3. Attach the package to a release

```sh
gh release create v0.1.0 \
  depishev.s3-browser-0.1.0.oiplugin \
  --title "S3 Browser 0.1.0" \
  --notes "First release."
```

The asset URL becomes:

```text
https://github.com/<github-login>/openidea-s3-browser/releases/download/v0.1.0/depishev.s3-browser-0.1.0.oiplugin
```

> **“We don’t support that file type” on GitHub.** Drop the `.oiplugin` into
> the **Attach binaries** area at the bottom of the release form, not the
> description box. If it still refuses, rename it to `.zip` — the package is
> already a zip with the manifest at its root:
> ```sh
> cp depishev.s3-browser-0.1.0.oiplugin depishev.s3-browser-0.1.0.zip
> openidea-plugin check depishev.s3-browser-0.1.0.zip
> ```
> Upload the `.zip` and use its URL/SHA-256 in the registry entry.

## 4. Add the registry entry

Fork and clone `l0ng-ai/openidea-plugins`, then add (if the publisher entry is
not already there from `depishev.ai-completion`):

`publishers/depishev.toml`

```toml
name = "depishev"
owners = ["<github-login>"]
keys = ["rgXOBOjQ/KRRv4EOeMMJB3A75j1XzGIMsm916uWK8ns="]
revoked-keys = []
```

`plugins/depishev.s3-browser.toml`

```toml
repository = "https://github.com/<github-login>/openidea-s3-browser"

[[versions]]
version = "0.1.0"
package = "https://github.com/<github-login>/openidea-s3-browser/releases/download/v0.1.0/depishev.s3-browser-0.1.0.oiplugin"
sha256 = "<sha-256 from step 1>"
```

Commit, push and open the pull request:

```sh
git checkout -b add-s3-browser
git add publishers/depishev.toml plugins/depishev.s3-browser.toml
git commit -m "Add S3 Browser"
gh pr create --title "Add S3 Browser" --body "Signed plugin package."
```

The registry CI downloads the package, checks the SHA-256, verifies the
signature and runs `openidea-plugin check`. The marketplace picks up the index
within the hour.

## 5. Release a new version

1. Bump `version` in `plugin.toml` and `Cargo.toml`.
2. Run `./pack.sh depishev.key`.
3. Create a new GitHub release with the new `.oiplugin`.
4. Add a new `[[versions]]` entry to `plugins/depishev.s3-browser.toml`.

## Key safety

`depishev.key` is the only thing that can sign updates. Back it up somewhere
safe; losing it means future updates cannot be signed by the same publisher.
