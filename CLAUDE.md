# Gitublo

A read-only Git dashboard for macOS and Linux. Rust 2024, Rust 1.97+, NSH 0.12.0. Licence: MIT OR Apache-2.0. User docs: [docs/USAGE.md](docs/USAGE.md).

## Layout

Cargo workspace with 2 crates: the app (`.`, package `nsh-app-gitublo`) and `core/` (`gitublo-core`).

`core/src/` holds the data, with no UI. The UI depends only on the types in `model.rs`.
- `git.rs`: runs read-only `git` commands. `gitx.rs`: reads refs, commits and config in-process with gix.
- `status.rs`, `commits.rs`, `diff.rs`, `bigfile.rs`: worktree state, history, diffs, files over 5 MB.
- `discover.rs`, `project.rs`, `recent.rs`, `remote.rs`, `watch.rs`: finding repositories, one project, recent folders, remotes, file watching.
- `forge.rs`, `http.rs`, `token.rs`: merge and pull requests, GET requests (the APIs and the app's updates), tokens per host.
- `avatar.rs`: profile pictures on disk, resampled to the drawn size.
- `error.rs`, `lib.rs`, `model.rs`.

`src/` holds the UI.
- `lib.rs`: the `App` root. `main.rs`: runs the app on the native backend.
- `data.rs`: prefs, roots, scan, watcher, project details. `forge.rs`: keeps merge requests fresh on its own thread.
- `update.rs`: the app's own updates, with `nsh-updater`: check, download, install on restart or quit.
- `sidebar.rs`, `project.rs`, `commit_pipeline.rs`, `mr_panel.rs`, `merge_requests.rs`, `issue.rs`: main views.
- `palette.rs`, `search.rs`: the ⌘K palette and what it searches. `keys.rs`, `nav.rs`: shortcuts and pane navigation.
- `add_sheet.rs`, `adding.rs`, `folders.rs`, `watched.rs`, `first_run.rs`: adding and listing folders.
- `diff_menu.rs`, `style.rs`, `icons.rs`, `widgets.rs`, `theme.json`.

Other files: `nsh.json` (app metadata), `deny.toml` (allowed licences), `clippy.toml`, `App.test.tsx` (headless UI test), `tools/test-home.sh` (test home folder), `tools/demo/` (demo data for screenshots), `tools/make-icon.swift`, `assets/` (icons), `docs/screenshots/`.

## Build, test and check

```sh
cargo run --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo deny check licenses
nsh check
```

- Clippy lints are in `Cargo.toml`: `pedantic` plus `unwrap_used`, `expect_used`, `dbg_macro`, `todo`, `print_stdout` and more, all `warn`. `-D warnings` makes them errors. Tests may unwrap (`clippy.toml`).
- `nsh test` builds the crate and runs `App.test.tsx` headless. Set `GITUBLO_ROOTS` to a folder of test repositories for the full test.
- The add sheet and config form tests need a home folder of their own. Run `tools/test-home.sh /tmp/gitublo-home`, then `HOME=/tmp/gitublo-home nsh test`. Run the script again before each run: the add test changes the config.
- `cargo deny check licenses` fails when a dependency uses a licence not listed in `deny.toml`.

## Package

```sh
nsh package --target macos    # or linux
```

- `nsh package --target macos` signs only with `--sign`: without it the app is unsigned and no update archive is written. `--sign -` signs ad hoc: the identity is then the code hash, so macOS asks again for folder access after every build. Sign with an Apple Development identity: `nsh package --target macos --sign "Apple Development: <name> (<team id>)"`. List yours with `security find-identity -v -p codesigning`. The signed app's designated requirement is its bundle id plus the certificate, which stays the same across builds (`codesign -d -r- <app>`).
- `nsh package` builds its runner in a workspace of its own (`.nsh/rust`), so the root `[profile.release]` never reaches it. `.cargo/config.toml` holds the `runner` profile (`opt-level = "s"`, `strip = true`), and cargo reads it there.
- Linux needs the development files of GTK 4.14+, Pango and WebKitGTK 6.0 (`libgtk-4-dev libpango1.0-dev libwebkitgtk-6.0-dev` on Ubuntu 24.04). `--format deb` also writes a Debian package.
- CI: `.github/workflows/build.yml` checks and packages on every push and pull request, and runs `nsh test` headless on Linux (macOS arm64 on `macos-26`, Linux x86_64 on `ubuntu-24.04`). A `v*` tag or a published release attaches `Gitublo-<tag>-macos-arm64.zip`, `Gitublo-<tag>-linux-x86_64.tar.gz` and `gitublo-<tag>-amd64.deb`, and fails if the tag differs from `version` in `nsh.json`. CI signs the macOS app with a self-signed certificate (see below). It is not notarised, so users still remove the quarantine flag (`xattr -dr com.apple.quarantine`). Cut a release only when the user asks (see below).
- CI packages pushes and pull requests without LTO (`CARGO_PROFILE_RUNNER_LTO=off`, 16 codegen units) to save time; tags and releases get the full `runner` profile (fat LTO, 1 unit).
- Actions are pinned to the full commit SHA of their latest release, with the version in a comment.
- `nsh package` builds with `CARGO_TARGET_DIR=target` by default and honours a preset one. CI sets `target-package`, so rust-cache can cache the root workspace (`target`) and the runner workspace (`.nsh/rust`) apart. Each is cleaned against its own crate list, and a shared folder would lose crates.

## macOS signing in CI

CI signs with a self-signed code signing certificate, "Gitublo self-signed", valid until 2036. The app's designated requirement is then its bundle id plus that certificate, so macOS keeps folder access across updates. Gatekeeper does not trust it: it changes nothing for quarantine.
- the `MACOS_CERT_P12` (base64 `.p12`) and `MACOS_CERT_PASSWORD` Actions secrets hold it. The maintainer's copy is `~/.config/gitublo-release/codesign.p12`, with `codesign.p12.password` and `codesign.cer.pem`. Never print them, log them or copy them into the repository.
- the "Signing keychain" step imports it into a temporary keychain. `codesign` takes an untrusted certificate by its SHA-1 hash, not its name, so the step passes the hash to `nsh package --sign`.
- without the secret, as in pull requests from forks, the step does nothing and the package step passes `--sign -`: the app is signed ad hoc.
- if the key is lost or replaced, make a new certificate with the same name: installed apps ask for folder access once more, nothing else breaks.

## Releases and updates

The app updates itself from GitHub Releases (`"updater"` in `nsh.json`, code in `src/update.rs`). It reads `releases/latest/download/latest.json`, checks its signature with `updater.publicKey`, and only offers a newer version.

`version` in `nsh.json` is the only place that holds the version: the `Cargo.toml` files have none. Test builds use it too, so it must never be older than the latest release, or the updater replaces them.

To release, only when the user asks: set `version` in `nsh.json`, commit and push, then tag that commit: `git tag v0.2.0 && git push origin v0.2.0`. CI refuses a tag that differs from `nsh.json`. The `publish` job then:
- downloads the previous release's update archives, for patches (`--previous`)
- writes `CHANGES.md` with GitHub's generated notes
- runs `nsh update-manifest`, signed with the `NSH_UPDATE_KEY` secret
- attaches the zip, tar.gz, deb, update archives, patches and `CHANGES.md`, then `latest.json` and `latest.json.sig` last.

The signing key:
- the secret key is `~/.config/gitublo-release/update.secret` on the maintainer's Mac, and the `NSH_UPDATE_KEY` Actions secret holds the same file's contents. Never print it, log it or copy it into the repository.
- the public key is `updater.publicKey` in `nsh.json` (`~/.config/gitublo-release/update.pub`).
- if the secret key is lost, installed apps refuse every new manifest and never update again. Users must then download a new build by hand. Keep a backup.

Updates never run in a debug build, without a packaged `nsh-updater.json` (`cargo run`), or with `GITUBLO_ROOTS` or `GITUBLO_FORGE_FIXTURE` set.

To test an update locally, without publishing anything:
1. `nsh package --target macos --app-version 0.1.0 -o /tmp/upd/old`, and the same with `0.1.1` into `/tmp/upd/new`.
2. `nsh update-manifest` takes the version from `nsh.json`, not from the archive: copy it with the new version, `jq '.version = "0.1.1"' nsh.json > /tmp/upd/entry/nsh.json`.
3. `nsh update-manifest /tmp/upd/new/Gitublo-0.1.1-macos-aarch64.tar.gz --previous /tmp/upd/old/Gitublo-0.1.0-macos-aarch64.tar.gz --notes <file> --key ~/.config/gitublo-release/update.secret --base-url http://127.0.0.1:8799 --entry /tmp/upd/entry -o /tmp/upd/feed`, then copy the new archive into `/tmp/upd/feed`.
4. Serve it: `python3 -m http.server 8799 --bind 127.0.0.1 -d /tmp/upd/feed`.
5. Copy the 0.1.0 app to a folder of its own with `ditto` (never over `/Applications/Gitublo.app`). Run its executable with `HOME=<test home>` (`tools/test-home.sh`) and `GITUBLO_UPDATE_URL=http://127.0.0.1:8799/latest.json`. The variable only takes a loopback HTTP URL, and the manifest must still be signed with the release key.

**Restart to update** restarts through `open -n <app>`, which does not pass your test `HOME`: the new version would read your real config and cache. Start the test app from a parent that does not reap it (a `perl` that forks, execs the app and sleeps): the restart helper (`/bin/sh -c … /usr/bin/open -n <app>`) then waits up to 10 seconds on the exited app. Stop the helper by its pid in that time, then start the new executable yourself with the test `HOME`. A kill (`SIGTERM`) does not install a downloaded update; a normal quit does.

## Read-only rules

Gitublo never writes to a repository or a server.
- Every `git` command runs with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`, so even `git status` does not rewrite the index.
- `core.fsmonitor=false` stops Git from starting a file system monitor that writes into `.git`.
- Automatic garbage collection and maintenance are off for each command.
- Most reads (history, branches, tags, merge checks) go through [gix](https://github.com/GitoxideLabs/gitoxide), which reads files directly.
- A test checks that loading a project leaves every file under `.git` unchanged.
- Network: GET only. Tokens stay in memory, are never written to disk and never logged.

## Environment variables for demos and tests

- `GITUBLO_ROOTS`: folders separated by `:`, replaces `roots` for one run. Changes are not saved.
- `GITUBLO_SCREEN=project`: opens the project named by `GITUBLO_PROJECT` (or the first project) once loaded. For screenshots and tests.
- `GITUBLO_FORGE_FIXTURE=<dir>`: reads `<dir>/<host>/<endpoint>.json` in place of the APIs, for example `gitlab.example.com/projects/acme/shop/merge_requests.json`.
- `GITUBLO_TIMING=1`: logs the time of each search and the size of the index.
- `GITUBLO_PALETTE_COMMITS=<n>`: commits indexed per project in the palette (default 200).
- `GITUBLO_UPDATE_URL=http://127.0.0.1:<port>/latest.json`: checks this manifest for updates instead of GitHub, to test a packaged app. Loopback HTTP only.

## README screenshots

`docs/screenshots/` holds 2 screenshots of invented data, 1440 × 900 points on a Retina screen (2880 × 1800 pixels). To make them again:
1. Build the demo: `tools/demo/mkdemo.sh /tmp/gitublo-demo` (repositories and config, macOS only) and `tools/demo/mkfixture.py /tmp/gitublo-demo-fixture /tmp/gitublo-demo` (merge requests, the pipelines of the demo's commits, pipelines, pictures).
2. Run `HOME=/tmp/gitublo-demo GITUBLO_FORGE_FIXTURE=/tmp/gitublo-demo-fixture GITUBLO_SCREEN=project GITUBLO_PROJECT=shop-frontend cargo run`.
3. Size the window to 1440 × 900 on the Retina screen, focus it, and capture it with `screencapture -x -o -l <window id>`.
- `project.png`: as it opens, on the uncommitted changes.
- `merge-request.png`: pick the commit "suggest products while typing", then press ⇧⌘M. Clicks sent with `osascript` do not reach the app; keys do: ⌘2, type "suggest products", ↓ twice, then ⌘2, ⌘A and Delete to clear the filter.

## Conventions

- Comments: simple English, explain why not what, 3 lines at most above a line of code. Match the density of the file.
- UI text: British spelling, sentence case.
- Clippy is strict (see above). No `unwrap` or `expect` outside tests, no `println!`.
- No network call except GET. The update check and download are GETs too.

## NSH notes

- No `panic = "abort"` in `[profile.release]`: NSH catches panics in components and reactive code and keeps the app running.
- Release size, measured: `opt-level = "s"` is 17% smaller than 3 with no slower diff. `"z"` is 38% smaller but uses about 15% more CPU.
- `DiffView` needs `nsh-base` with the `editor` feature, and highlighting needs `highlight`.
- `open(".")` in `App.test.tsx` starts the root component.
