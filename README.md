<p align="center">
  <img src="assets/icon-macos.png" width="128" height="128" alt="Gitublo icon">
</p>

<h1 align="center">Gitublo</h1>

<p align="center">A read-only view of every Git repository on your Mac or Linux machine.</p>

<p align="center">
  <img src="https://badgen.net/badge/licence/MIT%20OR%20Apache-2.0/blue" alt="Licence: MIT or Apache 2.0">
  <img src="https://badgen.net/badge/platform/macOS%20%7C%20Linux/grey" alt="Platform: macOS and Linux">
  <a href="https://www.rust-lang.org"><img src="https://badgen.net/badge/Rust/1.97%2B/orange?icon=rust" alt="Rust 1.97 or later"></a>
  <img src="https://badgen.net/badge/built%20with/NSH/6f42c1" alt="Built with NSH">
</p>

Gitublo shows the state of all your projects in one window: what changed, on which branch, and whether the pipeline passed. It is for developers who work on many repositories and want to look, not touch.

![A project: its branches and history, the files of the selected change, and a character-level diff](docs/screenshots/project.png)

## Highlights

- **Read-only by design.** Gitublo never fetches, commits or stages. It does not even refresh the index.
- **One window.** Project list, branches, history, files and a diff that highlights changes down to the character.
- **Made for worktrees.** Every worktree of a project, with its own changes, merge request and pipeline. Worktrees whose branch is already merged are marked, so you know which ones to remove. Handy when coding agents work on several branches at once.
- **Always current.** It watches your repositories and updates when a file changes, even in the background.
- **Merge requests and pipelines** from GitLab and GitHub, next to each branch.
- **Find anything with ⌘K.** Projects, branches, merge requests, commits and actions, with typos forgiven.
- **Keyboard first.** Move between panes with the arrow keys, as in Finder's column view.
- **Light and fast.** Native UI, no browser engine: 68 MB of memory with 146 repositories loaded.

## Merge requests and pipelines

Each branch shows its open merge request or pull request and its pipeline. Press ⇧⌘M to read the description and see which jobs failed, even in a pipeline of 50 jobs.

![The merge request panel: its pipeline and its description](docs/screenshots/merge-request.png)

## Performance

Measured on an Apple M1 Pro (16 GB, macOS 15) with 146 repositories, release build:

| What | Result |
|---|---|
| App size | 26 MB |
| Memory, 146 repositories loaded | 68 MB |
| Memory, 8 repositories | 41 MB |
| Window on screen, list from the cache | about 0.5 s |
| Full scan of 146 repositories | about 2 s |
| Switch to another project | 40 to 240 ms |
| ⌘K search over 111 projects and 12,000 commits | 9 to 14 ms per key |
| Index a 200 MB log file | about 0.5 s, 1 MB of memory |

These are single runs on one machine, not a lab benchmark.

## Install

Download the latest build from [Releases](https://github.com/kernoeb/gitublo/releases): `Gitublo-<version>-macos-arm64.zip` for Apple silicon Macs, a `.deb` for Debian and Ubuntu (`sudo apt install ./gitublo-<version>-amd64.deb`), or `Gitublo-<version>-linux-x86_64.tar.gz` for other Linux distributions, which need GTK 4.14+ and WebKitGTK 6.0.

The Mac app is not notarised (no paid Apple developer account), so macOS blocks it on first launch. Unzip it, move it to Applications, then remove the quarantine flag once:

```sh
xattr -dr com.apple.quarantine /Applications/Gitublo.app
```

The app updates itself from these releases: see [Updates](docs/USAGE.md#updates). The `.deb` does not: install the new `.deb` to update it.

### Build from source

You need Rust 1.97 or later and the [NSH](https://nsh.dev) command line tool. On Linux, you also need the development files of GTK 4.14 or later, Pango and WebKitGTK 6.0.

```sh
cargo run --release           # run from source
nsh package --target macos    # build an app bundle (or linux)
```

## First run

Gitublo suggests the usual code folders in your home folder, with the number of repositories in each. Pick the ones you want, or drop folders on the window. For merge requests, add a token: see [Usage](docs/USAGE.md#tokens).

## Documentation

- [Usage](docs/USAGE.md): settings, tokens, merge requests, profile pictures, shortcuts.
- [CLAUDE.md](CLAUDE.md): project layout, build, tests and rules for contributors and coding agents.

## Licence

Gitublo is licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT), at your option.

The icons come from [Lucide](https://lucide.dev), drawn by [nsh-icon](https://github.com/huacnlee/nsh-icon). Lucide is under the [ISC licence](https://github.com/lucide-icons/lucide/blob/main/LICENSE), copyright (c) Lucide Icons and Contributors. Some Lucide icons come from [Feather](https://feathericons.com), under the MIT licence, copyright (c) 2013-present Cole Bemis. The GitLab and GitHub marks are drawn after Feather's. GitLab and GitHub are trademarks of their owners; their names and marks only say which server a project uses. Gitublo is not affiliated with or endorsed by GitLab or GitHub.

Source code: [github.com/kernoeb/gitublo](https://github.com/kernoeb/gitublo).
