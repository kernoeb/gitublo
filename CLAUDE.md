# Gitublo

A read-only Git dashboard for macOS and Linux. Rust 2024, Rust 1.91+, NSH 0.8.1. Licence: MIT OR Apache-2.0. User docs: [docs/USAGE.md](docs/USAGE.md).

## Layout

Cargo workspace with 2 crates: the app (`.`, package `nsh-app-gitublo`) and `core/` (`gitublo-core`).

`core/src/` holds the data, with no UI. The UI depends only on the types in `model.rs`.
- `git.rs`: runs read-only `git` commands. `gitx.rs`: reads refs, commits and config in-process with gix.
- `status.rs`, `commits.rs`, `diff.rs`, `bigfile.rs`: worktree state, history, diffs, files over 5 MB.
- `discover.rs`, `project.rs`, `recent.rs`, `remote.rs`, `watch.rs`: finding repositories, one project, recent folders, remotes, file watching.
- `forge.rs`, `http.rs`, `token.rs`: merge and pull requests, GET requests, tokens per host.
- `avatar.rs`: profile pictures on disk, resampled to the drawn size.
- `error.rs`, `lib.rs`, `model.rs`.

`src/` holds the UI.
- `lib.rs`: the `App` root. `main.rs`: runs the app on the native backend.
- `data.rs`: prefs, roots, scan, watcher, project details. `forge.rs`: keeps merge requests fresh on its own thread.
- `sidebar.rs`, `project.rs`, `mr_panel.rs`, `merge_requests.rs`, `issue.rs`: main views.
- `palette.rs`, `search.rs`: the ⌘K palette and what it searches. `keys.rs`, `nav.rs`: shortcuts and pane navigation.
- `add_sheet.rs`, `adding.rs`, `folders.rs`, `watched.rs`, `first_run.rs`: adding and listing folders.
- `diff_menu.rs`, `style.rs`, `icons.rs`, `widgets.rs`, `theme.json`.

Other files: `nsh.json` (app metadata), `deny.toml` (allowed licences), `clippy.toml`, `App.test.tsx` (headless UI test), `tools/test-home.sh` (test home folder), `tools/make-icon.swift`, `assets/` (icons), `docs/screenshots/`.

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

- Without `--sign`, the macOS app is ad hoc signed: its identity is the code hash, so macOS asks again for folder access after every build. Sign with an Apple Development identity: `nsh package --target macos --sign "Apple Development: <name> (<team id>)"`. List yours with `security find-identity -v -p codesigning`. The signed app's designated requirement is its bundle id plus the certificate, which stays the same across builds (`codesign -d -r- <app>`).
- `nsh package` builds its runner in a workspace of its own (`.nsh/rust`), so the root `[profile.release]` never reaches it. `.cargo/config.toml` holds the `runner` profile (`opt-level = "s"`, `strip = true`), and cargo reads it there.
- Linux needs the development files of GTK 4.14+, Pango and WebKitGTK 6.0 (`libgtk-4-dev libpango1.0-dev libwebkitgtk-6.0-dev` on Ubuntu 24.04). `--format deb` also writes a Debian package.
- CI: `.github/workflows/build.yml` checks and packages on every push and pull request (macOS arm64 on `macos-26`, Linux x86_64 on `ubuntu-24.04`). A `v*` tag or a published release attaches `Gitublo-<tag>-macos-arm64.zip`, `Gitublo-<tag>-linux-x86_64.tar.gz` and `gitublo-<tag>-amd64.deb`, with the version from the tag. CI builds are signed ad hoc: users remove the quarantine flag (`xattr -dr com.apple.quarantine`). Cut a release only when the user asks: `git tag v0.1.0 && git push origin v0.1.0`.
- Actions are pinned to the full commit SHA of their latest release, with the version in a comment.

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

## Conventions

- Comments: simple English, explain why not what, 3 lines at most above a line of code. Match the density of the file.
- UI text: British spelling, sentence case.
- Clippy is strict (see above). No `unwrap` or `expect` outside tests, no `println!`.
- No network call except GET.

## NSH notes

- No `panic = "abort"` in `[profile.release]`: NSH catches panics in components and reactive code and keeps the app running.
- Release size, measured: `opt-level = "s"` is 17% smaller than 3 with no slower diff. `"z"` is 38% smaller but uses about 15% more CPU.
- `DiffView` needs `nsh-base` with the `editor` feature, and highlighting needs `highlight`.
- `open(".")` in `App.test.tsx` starts the root component.
