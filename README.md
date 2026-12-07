<p align="center">
  <img src="assets/icon-macos.png" width="128" height="128" alt="Gitublo icon">
</p>

<h1 align="center">Gitublo</h1>

<p align="center">A read-only view of every Git repository on your Mac or Linux machine.</p>

<p align="center">
  <img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue" alt="Licence: MIT or Apache 2.0">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey" alt="Platform: macOS and Linux">
  <img src="https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust" alt="Rust 1.88 or later">
  <img src="https://img.shields.io/badge/built%20with-NSH-6f42c1" alt="Built with NSH">
</p>

![A project: its branches and history, the files of the selected change, and a character-level diff](docs/screenshots/project.png)

## What it shows

Gitublo has one window. The project list is always on the left, and the project you pick fills the rest.

- **Project list**: your favourites first. **Changed** shows the projects with uncommitted changes in any worktree, the most recent first, with the number of changed files. **All** shows every project, grouped by the server of its `origin` remote, such as `github.com` or your GitLab server. Projects with no remote go in "Local only". Press a group's heading to fold it. Right-click a project to star it, move it to a category of your own, hide it or show it in Finder.
- **Branches and worktrees**: each worktree, and each branch with an open merge request, with its pipeline: ✓ passed, ✕ failed, • running. A worktree whose branch is already merged, by a merge commit or a squash, says "merged" so you can clean it up.
- **Uncommitted changes and the whole branch**: the changes of the selected worktree, or every change of its branch since it left the default branch.
- **History**: the commits of the branch, with their type, their authors and their profile pictures from GitLab or GitHub. Select a commit to read its full message and its files.
- **Diffs down to the character**: one file at a time, unified or side by side, with changes highlighted by line, word or character. **Diff options** also hides whitespace changes, wraps long lines or shows the whole file. Gitublo keeps your choices.
- **Merge requests and pull requests**: the title, who merges what, the pipeline with its stages and failed jobs, and the description.
- **Issues**: a key such as `SHOP-142` in the branch name, the merge request's title or its description opens the issue. See `issue_url` in the configuration.
- **Automatic refresh**: Gitublo watches your repositories and updates as soon as a file changes, even when its window is in the background.
- **Find anything**: press ⌘K, or click **Find a project**, to find a project, a branch, a merge request, one of the last 200 commits of each project, or an action. Letters can be skipped and one typo is forgiven: `gtblo` and `gitbulo` both find `gitublo`.
- **Big files**: files and diffs over 5 MB open as plain numbered lines, read a few at a time: a 200 MB log opens in under a second.
- **Add folders and repositories**: on the first launch, Gitublo suggests the usual code folders in your home folder, such as `~/code` or `~/WebstormProjects`, with how many repositories each holds. Add a whole folder, or only its repositories changed in the last 30 days. You can also drop folders or repositories on the window, or pick them in Finder. A linked worktree adds its main repository. A folder that holds several repositories becomes a new folder to search.
- **Folders and repositories**: in the settings menu, see what Gitublo watches, choose how deep it looks in each folder, add more or remove some. A removed folder leaves the list at once. To take one repository off the list, you can also right-click it and choose "Remove from Gitublo".

Gitublo opens on the last project you looked at.

## Merge requests and pull requests

Gitublo reads the open merge requests of GitLab projects and the open pull requests of GitHub projects. It calls the GitLab and GitHub APIs directly, with a token for each server.

Each branch shows the pipeline of its merge request. The merge request button at the top right, or ⇧⌘M, opens a panel with the description, the pipeline and what blocks the merge. For a big pipeline the panel shows a bar with one segment per stage, the counts of jobs, the failed and running jobs, and the full list of jobs by stage on request.

![The merge request panel: its pipeline and its description](docs/screenshots/merge-request.png)

Gitublo makes these requests:

- one per project, for the list of open merge requests
- one more per merge request of a local branch, for its pipeline (2 on GitHub: the pull request, then its checks). For the project on screen, one more per open merge request.
- when a project opens: one for its visibility (private, internal or public), at most once a day
- when the merge request panel opens: the pipeline and its jobs (100 jobs per request), then again every 10 seconds while the pipeline runs
- once per person: their profile picture. Gitublo keeps it on disk at the size it is drawn, and shows initials for people with no picture.

It reads the merge requests after each scan, every 3 minutes, and when the branches of a project move. Every request is a GET: Gitublo never changes anything on the server.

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
| ⌘K | Find a project, branch, merge request, commit or action |
| ⌥⌘1 and ⌥⌘2 | Show the projects with changes, or all projects |
| ⌘R | Scan again and read the merge requests |
| ⌘1, ⌘2, ⌘3 | Filter branches, commits or files, then use ↑, ↓ and Enter in that list |
| ↑ and ↓ | Move in the list you used last |
| ⇧⌘M | Open or close the merge request |
| ⇧⌘F | Show the worktree's folder in Finder |
| ⌘I | Open the issue |
| ⌘O | Open the merge request, or the project, in the browser |
| ⌥⌘D | Diff options |
| ⇧⌘D | Unified or side by side diff |
| Esc | Close the menu or the merge request |

In the sheets that add folders and repositories:

| Keys | What they do |
|---|---|
| ⌘O | Pick folders or repositories in Finder |
| ⌘Enter | Add what is selected |
| ⌘N | Add folders or repositories, from the list of watched ones |
| Esc | Cancel, or close the list of watched ones |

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

On the first launch, Gitublo asks which folders to search. To change them later, click the settings button at the bottom of the project list, then **Change folders…**.

## Configuration

Gitublo keeps its settings in `~/.config/gitublo/config.json` (or `$XDG_CONFIG_HOME/gitublo/config.json`). The app writes it when you add or remove folders, or change a favourite, a category or a hidden project. You can also edit it by hand:

```json
{
  "roots": [{ "path": "~/code" }, { "path": "~/work", "depth": 1 }],
  "projects": ["~/elsewhere/notes"],
  "depth": 3,
  "gitlab_hosts": ["git.example.com"],
  "github_hosts": ["github.example.com"],
  "favourites": [],
  "categories": [],
  "assignments": {},
  "hidden": [],
  "issue_url": "https://issues.example.com/browse/{key}"
}
```

| Key | What it does |
|---|---|
| `roots` | Folders to search for repositories. `~` means your home folder. Each folder can have its own `depth`. A plain path, such as `"~/code"`, also works: older versions wrote that form. |
| `projects` | Repositories added one by one: dropped on the window, or added as recent. |
| `depth` | How many folders down the search goes, for folders without their own. Default: 3. 1 looks only in the folder's direct subfolders. |
| `gitlab_hosts` | Self-hosted GitLab servers, by host name. A host with "gitlab" in its name is found without this. |
| `github_hosts` | GitHub Enterprise servers, by host name. A host with "github" in its name is found without this. |
| `favourites` | Starred projects, by path. |
| `categories` | Categories you created. Each server is a category too. |
| `assignments` | Project path to category, when it is not the project's server. |
| `hidden` | Projects left out of the lists, by path. |
| `issue_url` | Where an issue key such as `SHOP-142` opens, with `{key}` where the key goes. Without it, a link that holds the key in the merge request's description opens, else a `#123` opens that issue on GitLab or GitHub. |

The app also keeps your choices here: the list mode, folded groups and the diff options.

The host lists say which API Gitublo calls for a server, GitLab or GitHub. **Open the config file** in the settings menu opens this file.

The environment variable `GITUBLO_ROOTS` replaces `roots` for one run. It takes a list of folders separated by `:`. Folders you add or remove during that run are not saved.

Gitublo also keeps the last list of projects and their merge requests in a cache, so the list shows at once on the next launch: `~/Library/Caches/gitublo/projects.json` on macOS, `~/.cache/gitublo/projects.json` on Linux. The same folder keeps the last project you looked at (`last-project`), the projects' visibility (`visibility.json`) and the profile pictures (`avatars`).

## Tests

```sh
cargo test --workspace
nsh test
```

`nsh test` runs `App.test.tsx` against the app, headless. Set `GITUBLO_ROOTS` to a folder of test repositories to run the full test.

The tests of the add sheet and of the config forms need a home folder of their own, so they never change your settings. Make one, then run the tests with it:

```sh
tools/test-home.sh /tmp/gitublo-home
HOME=/tmp/gitublo-home nsh test
```

To try the merge request views without a server, set `GITUBLO_FORGE_FIXTURE` to a folder of JSON answers. Gitublo then reads `<folder>/<host>/<endpoint>.json` in place of calling the APIs, for example `gitlab.example.com/projects/acme/shop/merge_requests.json`.

## Licence

Gitublo is licensed under either of:

- [Apache License 2.0](LICENSE-APACHE)
- [MIT licence](LICENSE-MIT)

at your option.

The icons come from [Lucide](https://lucide.dev), drawn by [nsh-icon](https://github.com/huacnlee/nsh-icon). Lucide is under the [ISC licence](https://github.com/lucide-icons/lucide/blob/main/LICENSE), copyright (c) Lucide Icons and Contributors. Some Lucide icons come from [Feather](https://feathericons.com), under the MIT licence, copyright (c) 2013-present Cole Bemis. The GitLab and GitHub marks are drawn after Feather's.

Source code: [github.com/kernoeb/gitublo](https://github.com/kernoeb/gitublo).
