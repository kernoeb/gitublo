# Gitublo

Gitublo is a read-only dashboard for every Git repository on your Mac or Linux machine.

![The dashboard: every repository with its branch, changes, sync state and last commit](docs/screenshots/dashboard.png)

## What it shows

- **Dashboard**: every repository found in your folders, with its branch, changed files, worktrees, commits ahead and behind, last commit and the last 14 days of activity. Cards at the top point to what needs a look: uncommitted work, merged worktrees, branches behind or not pushed.
- **Merge requests and pull requests**: the open merge request of each branch, with its pipeline, its merge status and its description. Cards point to a failed pipeline or to conflicts.
- **Worktrees**: each linked worktree with its own branch, changes and sync state. A worktree whose branch is already merged, by a merge commit or a squash, is marked so you can clean it up.
- **Diffs down to the character**: the working tree diff and the diff of any commit, split or unified, with changes highlighted by line, word or character.
- **Automatic refresh**: Gitublo watches your repositories and updates as soon as a file changes, even when its window is in the background.
- **Big files**: files and diffs over 5 MB open as plain numbered lines, read a few at a time: a 200 MB log opens in under a second.
- **Favourites and categories**: right-click a project to star it, hide it or move it to a category of your own.

![A project: its worktrees, changed files, history and a character-level diff](docs/screenshots/project.png)

## Merge requests and pull requests

Gitublo reads the open merge requests of GitLab projects and the open pull requests of GitHub projects. It uses the official command line tools, [glab](https://gitlab.com/gitlab-org/cli) and [gh](https://cli.github.com), so it never reads or stores a token. Log in once with `glab auth login` or `gh auth login`.

For each project, the dashboard shows the merge request of the current branch, with a dot for its pipeline: green passed, red failed, blue running, grey none. The project screen has a **Merge request** tab next to **Changes**. It shows the description, the pipeline, what blocks the merge, and every other open merge request of the project.

![The merge request of a branch: its status and its description](docs/screenshots/merge-request.png)

Gitublo makes these requests:

- one per project, for the list of open merge requests
- one more per merge request of a local branch, for its pipeline (2 on GitHub: the pull request, then its checks)

It reads them after each scan, every 3 minutes, and when the branches of a project move. A tool that is missing, or not logged in for a host, turns the feature off for that host. Every request is a GET: Gitublo never changes anything on the server.

## Keyboard shortcuts

On Linux, use Ctrl where macOS uses ⌘. Press ⌘/ in the app to see this list.

| Keys | What they do |
|---|---|
| ⌘K | Search projects. Esc clears the search, then leaves it. |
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
| `depth` | How many folders down the search goes. Default: 3. |
| `gitlab_hosts` | Self-hosted GitLab servers, by host name. A host with "gitlab" in its name is found without this. |
| `github_hosts` | GitHub Enterprise servers, by host name. A host with "github" in its name is found without this. |
| `favourites` | Starred projects, by path. |
| `categories` | Categories you created. Each search folder is a category too. |
| `assignments` | Project path to category, when it is not the project's search folder. |
| `hidden` | Projects left out of the lists, by path. |

The host lists say which tool reads the merge requests of a server, `glab` or `gh`, and which button a project shows: **Open in GitLab** or **Open in GitHub**.

The environment variable `GITUBLO_ROOTS` replaces `roots` for one run. It takes a list of folders separated by `:`.

Gitublo also keeps the last list of projects and their merge requests in a cache, so the dashboard shows at once on the next launch: `~/Library/Caches/gitublo/projects.json` on macOS, `~/.cache/gitublo/projects.json` on Linux.

## Tests

```sh
cargo test --workspace
nsh test
```

`nsh test` runs `App.test.tsx` against the app, headless. Set `GITUBLO_ROOTS` to a folder of test repositories to run the full test.

To try the merge request views without a server, set `GITUBLO_FORGE_FIXTURE` to a folder of JSON answers. Gitublo then reads `<folder>/<host>/<endpoint>.json` in place of calling `glab` or `gh`, for example `gitlab.example.com/projects/acme/shop/merge_requests.json`.

## Licence

Gitublo is licensed under either of:

- [Apache License 2.0](LICENSE-APACHE)
- [MIT licence](LICENSE-MIT)

at your option.

Source code: [github.com/kernoeb/gitublo](https://github.com/kernoeb/gitublo).
