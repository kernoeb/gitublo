<p align="center">
  <img src="assets/icon-macos.png" width="128" height="128" alt="Gitublo icon">
</p>

<h1 align="center">Gitublo</h1>

<p align="center">A read-only dashboard for every Git repository on your Mac or Linux machine.</p>

<p align="center">
  <img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue" alt="Licence: MIT or Apache 2.0">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey" alt="Platform: macOS and Linux">
  <img src="https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust" alt="Rust 1.88 or later">
  <img src="https://img.shields.io/badge/built%20with-NSH-6f42c1" alt="Built with NSH">
</p>

![The dashboard: every repository with its branch, changes, sync state and last commit](docs/screenshots/dashboard.png)

## What it shows

- **Dashboard**: every repository found in your folders, with its branch, changed files, worktrees, commits ahead and behind, last commit and the last 14 days of activity. Cards at the top point to what needs a look: uncommitted work, merged worktrees, branches behind or not pushed.
- **Merge requests and pull requests**: the open merge request of each branch, with its pipeline, its merge status and its description. Cards point to a failed pipeline or to conflicts.
- **Worktrees**: each linked worktree with its own branch, changes and sync state. A worktree whose branch is already merged, by a merge commit or a squash, is marked so you can clean it up.
- **Diffs down to the character**: the working tree diff and the diff of any commit, split or unified, with changes highlighted by line, word or character.
- **Automatic refresh**: Gitublo watches your repositories and updates as soon as a file changes, even when its window is in the background.
- **Search everything**: press ⌘K on any screen, or click **Search…** at the top, to find a project, a branch, a merge request, one of the last 200 commits of each project, or an action. Letters can be skipped and one typo is forgiven: `gtblo` and `gitbulo` both find `gitublo`. On the project list, the table behind the search shows only the projects that match, until you close it.
- **Big files**: files and diffs over 5 MB open as plain numbered lines, read a few at a time: a 200 MB log opens in under a second.
- **Favourites and categories**: projects are grouped by the server of their `origin` remote, such as `github.com` or your GitLab server. Projects with no remote go in "Local only". Right-click a project to star it, hide it or move it to a category of your own. Sort the list by category to see each category under its own heading.
- **Drag and drop**: drop a repository folder on the window to add it. A linked worktree adds its main repository. A folder that holds several repositories becomes a new folder to search. To take an added repository off the dashboard, right-click it and choose "Remove from Gitublo".

![A project: its worktrees, changed files, history and a character-level diff](docs/screenshots/project.png)

## Merge requests and pull requests

Gitublo reads the open merge requests of GitLab projects and the open pull requests of GitHub projects. It calls the GitLab and GitHub APIs directly, with a token for each server.

For each project, the dashboard shows the merge request of the current branch, with a dot for its pipeline: green passed, red failed, blue running, grey none. The project screen has a **Merge request** tab next to **Changes**. It shows the description, the pipeline, what blocks the merge, and every other open merge request of the project.

![The merge request of a branch: its status and its description](docs/screenshots/merge-request.png)

Gitublo makes these requests:

- one per project, for the list of open merge requests
- one more per merge request of a local branch, for its pipeline (2 on GitHub: the pull request, then its checks)

It reads them after each scan, every 3 minutes, and when the branches of a project move. Every request is a GET: Gitublo never changes anything on the server.

### Where the token comes from

Gitublo looks for the token of each server in this order, and uses the first it finds:

1. The system keychain: the item with service `gitublo` and account the host name, for example `gitlab.example.com`.
2. An environment variable: `GITLAB_TOKEN` or `GITLAB_PRIVATE_TOKEN` for GitLab, `GH_TOKEN` or `GITHUB_TOKEN` for github.com, `GH_ENTERPRISE_TOKEN` or `GITHUB_ENTERPRISE_TOKEN` for GitHub Enterprise. A variable goes to one server only: the GitLab server `GITLAB_HOST` names (gitlab.com when it is not set), and the GitHub Enterprise server `GH_HOST` names. An app started from the Finder or the Dock does not see the variables of your shell.
3. The command line tools, if you use them: `glab` ([GitLab CLI](https://gitlab.com/gitlab-org/cli)) and `gh` ([GitHub CLI](https://cli.github.com)). If you already ran `glab auth login` or `gh auth login`, you have nothing to do.

A server with no token is left out, and the app shows no merge requests for it. If a server refuses a token, Gitublo stops using it and looks for a token again in the next round, 3 minutes later.

Gitublo keeps tokens in memory while it runs. It never writes them to disk and never shows them in its logs.

### Add a token to the keychain

Gitublo does not have a sign-in screen yet. To give it a token without the command line tools, add it to the keychain yourself. Create a token on the server with the `read_api` scope on GitLab, or read access to pull requests and checks on GitHub.

On macOS, run this and paste the token when asked:

```sh
security add-generic-password -s gitublo -a gitlab.example.com -w
```

The first time Gitublo reads the item, macOS may ask whether to allow it. Choose **Always Allow**.

On Linux, with a Secret Service keyring such as GNOME Keyring or KWallet:

```sh
secret-tool store --label=gitublo service gitublo username gitlab.example.com
```

Replace `gitlab.example.com` with your server. For github.com, use `github.com`.

## Keyboard shortcuts

On Linux, use Ctrl where macOS uses ⌘. Press ⌘/ in the app to see this list.

| Keys | What they do |
|---|---|
| ⌘K | Search projects, branches, merge requests, commits and actions, from any screen. On the project list, what you type also filters the table. |
| ⌘R | Scan again and read the merge requests |
| ⌘1 to ⌘6 | Pick a view in the sidebar |
| ↑ and ↓, then Enter or ⌘↓ | Select a project in the list and open it |
| ⌘O | Open the merge request of the branch, or the project online |
| Esc or ⌘[ | Back to all projects |
| ↑ and ↓ in a project | Previous or next commit |
| ⇧⌘M | Changes or merge request |
| ⇧⌘W | Next worktree |
| ⇧⌘D | Split or unified diff |
| ⌘L and ⇧⌘L | Lines, words or characters |

In the search:

| Keys | What they do |
|---|---|
| ↑ and ↓ | Move the selection |
| Enter | Open the result: the project, the worktree, the merge request or the commit's diff |
| ⌘Enter | Open the merge request, or the project, on GitLab or GitHub |
| Tab and ⇧Tab | Go to the next or previous group |
| `>` typed first | Show only the actions |
| Esc, or a click outside | Close the search |

## Read-only, always

Gitublo never writes to your repositories. It does not fetch, commit, stage or refresh the index. This is how it keeps that promise:

- every `git` command runs with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`, so even `git status` does not rewrite the index
- `core.fsmonitor=false` stops Git from starting a file system monitor that writes into `.git`
- automatic garbage collection and maintenance are turned off for each command
- most reads (history, branches, tags, merge checks) go through [gix](https://github.com/GitoxideLabs/gitoxide), a Rust library that reads the repository files directly

A test checks that loading a project leaves every file under `.git` unchanged.

## Build and run

You need Rust 1.88 or later.

```sh
cargo run --release
```

To build an app bundle with [NSH](https://nsh.dev):

```sh
nsh package --target macos    # or linux
```

On Linux, Gitublo needs GTK 4.14 or later and its development files.

On the first launch, Gitublo asks which folders to search. You can change them later with **Change folders…** at the bottom of the sidebar.

## Configuration

Gitublo keeps its settings in `~/.config/gitublo/config.json` (or `$XDG_CONFIG_HOME/gitublo/config.json`). The app writes it when you choose folders or change a favourite, a category or a hidden project. You can also edit it by hand:

```json
{
  "roots": ["~/code", "~/work"],
  "projects": ["~/elsewhere/notes"],
  "depth": 3,
  "gitlab_hosts": ["git.example.com"],
  "github_hosts": ["github.example.com"],
  "favourites": [],
  "categories": [],
  "assignments": {},
  "hidden": []
}
```

| Key | What it does |
|---|---|
| `roots` | Folders to search for repositories. `~` means your home folder. |
| `projects` | Repositories added one by one, by dropping them on the window. |
| `depth` | How many folders down the search goes. Default: 3. |
| `gitlab_hosts` | Self-hosted GitLab servers, by host name. A host with "gitlab" in its name is found without this. |
| `github_hosts` | GitHub Enterprise servers, by host name. A host with "github" in its name is found without this. |
| `favourites` | Starred projects, by path. |
| `categories` | Categories you created. Each server is a category too. |
| `assignments` | Project path to category, when it is not the project's server. |
| `hidden` | Projects left out of the lists, by path. |

The host lists say which API Gitublo calls for a server, GitLab or GitHub, and which button a project shows: **Open in GitLab** or **Open in GitHub**.

The environment variable `GITUBLO_ROOTS` replaces `roots` for one run. It takes a list of folders separated by `:`.

Gitublo also keeps the last list of projects and their merge requests in a cache, so the dashboard shows at once on the next launch: `~/Library/Caches/gitublo/projects.json` on macOS, `~/.cache/gitublo/projects.json` on Linux.

## Tests

```sh
cargo test --workspace
nsh test
```

`nsh test` runs `App.test.tsx` against the app, headless. Set `GITUBLO_ROOTS` to a folder of test repositories to run the full test.

To try the merge request views without a server, set `GITUBLO_FORGE_FIXTURE` to a folder of JSON answers. Gitublo then reads `<folder>/<host>/<endpoint>.json` in place of calling the APIs, for example `gitlab.example.com/projects/acme/shop/merge_requests.json`.

## Licence

Gitublo is licensed under either of:

- [Apache License 2.0](LICENSE-APACHE)
- [MIT licence](LICENSE-MIT)

at your option.

Source code: [github.com/kernoeb/gitublo](https://github.com/kernoeb/gitublo).
