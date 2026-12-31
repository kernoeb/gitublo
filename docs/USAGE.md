# Using Gitublo

This page covers everything the [README](../README.md) leaves out. Gitublo opens on the last project you looked at.

## What the window shows

The project list is always on the left. The project you pick fills the rest.

- **Project list**: your favourites first. **Changed** shows the projects with uncommitted changes in any worktree, the most recent first, with the number of changed files. **All** shows every project, grouped by the server of its `origin` remote, such as `github.com` or your GitLab server. Projects with no remote go in "Local only".
- **Project names**: each project shows the name of its repository on the server, else the name of its folder. When 2 projects show the same name, such as one repository cloned twice, a grey hint tells them apart: the folder name, else the end of the folder path. Point at a project to see its folder.
- **Groups and menu**: press a group's heading to fold it. Right-click a project to star it, move it to a category of your own, hide it or show it in Finder.
- **Branches and worktrees**: each worktree, and each branch with an open merge request, with its pipeline: ✓ passed, ✕ failed, • running. A branch with no merge request, such as `main`, shows its own latest pipeline. A worktree whose branch is already merged, by a merge commit or a squash, says "merged" so you can clean it up. A worktree with no branch says "Detached HEAD", with its folder and its commit. "1 behind" means that the remote branch has 1 commit that yours lacks, as of the last fetch: Gitublo never fetches.
- **Uncommitted changes and the whole branch**: the changes of the selected worktree, or every change of its branch since it left the default branch.
- **History**: the commits of the branch, with their type, their authors and their profile pictures from GitLab, GitHub or Gravatar. A commit whose pipeline ran shows its state. Select a commit to read its full message and its files. Shift-click another one to see the changes of all the commits from one to the other as a single diff. Commits of 2 branches that are not merged together have no single diff: Gitublo then says so.
- **Diffs down to the character**: one file at a time, unified or side by side, with changes highlighted by line, word or character. **Diff options** also hides whitespace changes, wraps long lines or shows the whole file. Gitublo keeps your choices.
- **Automatic refresh**: Gitublo watches your repositories and updates as soon as a file changes, even when its window is in the background.
- **Find anything**: press ⌘K, or click **Find a project**, to find a project, a branch, a merge request, one of the last 200 commits of each project, or an action. Letters can be skipped and one typo is forgiven: `gtblo` and `gitbulo` both find `gitublo`. Before you type, it lists the projects you opened lately, under **Recent**.

## Big files

Files and diffs over 5 MB open as plain numbered lines, read a few at a time. A 200 MB log opens in under a second.

## Folders and repositories

On the first launch, Gitublo suggests the usual code folders in your home folder, such as `~/code` or `~/WebstormProjects`, with how many repositories each holds. Add a whole folder, or only its repositories changed in the last 30 days.

You can also drop folders or repositories on the window, or pick them in Finder. A linked worktree adds its main repository. A folder that holds several repositories becomes a new folder to search.

To see what Gitublo watches, open the settings menu. There you can choose how deep it looks in each folder, add more or remove some. A removed folder leaves the list at once. To take one repository off the list, you can also right-click it and choose "Remove from Gitublo".

To change the folders later, click the settings button at the bottom of the project list, then **Change folders…**.

### Open a repository from a terminal

On macOS, `open -a Gitublo .` opens the repository you are in, from any folder inside it. On Linux, run `Gitublo .`. If Gitublo is already open, it switches to that repository. A repository it did not show yet is added to the list.

To make it one letter, add an alias to your shell. In fish or zsh: `alias g='open -a Gitublo .'`.

## Merge requests and pipelines

Gitublo reads the open merge requests of GitLab projects and the open pull requests of GitHub projects. It calls the GitLab and GitHub APIs directly, with a token for each server. See [Tokens](#tokens).

Each branch shows the pipeline of its merge request. The merge request button at the top right, or ⇧⌘M, opens a panel with the description, the pipeline and what blocks the merge. For a big pipeline the panel shows a bar with one segment per stage, the counts of jobs, the failed and running jobs, and the full list of jobs by stage on request. The panel also shows the title and who merges what.

A commit shows its pipeline too, with or without a merge request. Select the commit, then click the pipeline line under its date to see the stages and the jobs. Esc closes it, and ⌘O opens the pipeline on GitLab or GitHub.

![The merge request panel: its pipeline and its description](screenshots/merge-request.png)

Gitublo makes these requests:

- one per project, for the list of open merge requests
- one more per merge request of a local branch, for its pipeline (2 on GitHub: the pull request, then its checks). For the project on screen, one more per open merge request.
- when a project opens: one for its visibility (private, internal or public), at most once a day
- for the project on screen: one for its last 100 pipelines on GitLab, or its last 50 GitHub Actions runs
- when you select a commit: one for its pipeline (2 on GitLab for a commit that is not in that list), then again every 10 seconds while the pipeline runs. The jobs are read when you open the line. On GitHub this also finds the checks of other tools than Actions, which the list does not have.
- when the merge request panel opens: the pipeline and its jobs (100 jobs per request), then again every 10 seconds while the pipeline runs
- once per person: their profile picture. Gitublo keeps it on disk at the size it is drawn. See [Profile pictures](#profile-pictures).

It reads the merge requests after each scan, every 3 minutes, and when the branches of a project move. Every request is a GET: Gitublo never changes anything on the server.

## Issue links

A key such as `SHOP-142` in the branch name, the merge request's title or its description opens the issue. Press ⌘I. Set `issue_url` in the configuration to say where the key opens. Without it, a link that holds the key in the merge request's description opens, else a `#123` opens that issue on GitLab or GitHub.

## Tokens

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

## Profile pictures

Gitublo looks for each person's picture in this order, and keeps the first it finds:

1. The project's server: GitLab's picture for the email, or the GitHub account that made the commit. This needs a token.
2. GitHub, by email: the picture of the GitHub account that has this email. It also finds co-authors, which the commits API does not name. For github.com projects this needs no token and no setting. For other servers, Gitublo only does it for assistants and bots, such as Claude Code's `noreply@anthropic.com`, so your colleagues' emails stay on your server. Set `github_by_email` to `true` to do it for everyone.
3. [Gravatar](https://gravatar.com), by the SHA-256 of the email. Off unless you set `gravatar` to `true`.

Steps 2 and 3 send the email, or its hash, to GitHub or Gravatar. Every request is a GET with no token. A person with no picture shows their initial. A bot or an assistant with no picture, such as an address that starts with `noreply@` or has `[bot]` in it, shows a robot icon. Gitublo asks again about people with no picture after 7 days.

## Configuration

Gitublo keeps its settings in `~/.config/gitublo/config.json` (or `$XDG_CONFIG_HOME/gitublo/config.json`). The app writes it when you add or remove folders, or change a favourite, a category or a hidden project. You can also edit it by hand. **Open the config file** in the settings menu opens it.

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
  "issue_url": "https://issues.example.com/browse/{key}",
  "gravatar": false,
  "github_by_email": false,
  "updates": true,
  "glass": false
}
```

| Key | What it does |
|---|---|
| `roots` | Folders to search for repositories. `~` means your home folder. Each folder can have its own `depth`. A plain path, such as `"~/code"`, also works: older versions wrote that form. |
| `projects` | Repositories added one by one: dropped on the window, opened from a terminal, or added as recent. |
| `depth` | How many folders down the search goes, for folders without their own. Default: 3. 1 looks only in the folder's direct subfolders. |
| `gitlab_hosts` | Self-hosted GitLab servers, by host name. A host with "gitlab" in its name is found without this. |
| `github_hosts` | GitHub Enterprise servers, by host name. A host with "github" in its name is found without this. |
| `favourites` | Starred projects, by path. |
| `categories` | Categories you created. Each server is a category too. |
| `assignments` | Project path to category, when it is not the project's server. |
| `hidden` | Projects left out of the lists, by path. |
| `gravatar` | Look for profile pictures on Gravatar when the project's server has none. Default: `false`. |
| `github_by_email` | Look for everyone's profile picture on GitHub by email when the project's server has none. Default: `false`: only assistants and bots are looked up. github.com projects always do. |
| `updates` | Check for a newer version of Gitublo at launch and every 6 hours. Default: `true`. See [Updates](#updates). |
| `glass` | macOS only. While the window is active, the sidebar and the top bar show a blur of what is behind the window. The branches, history and diff stay opaque. **Glass** in the settings menu turns it on and off. Default: `false`. |
| `issue_url` | Where an issue key such as `SHOP-142` opens, with `{key}` where the key goes. Without it, a link that holds the key in the merge request's description opens, else a `#123` opens that issue on GitLab or GitHub. |

The app also keeps your choices in this file: the list mode, folded groups and the diff options.

The host lists say which API Gitublo calls for a server, GitLab or GitHub.

## Updates

Gitublo checks for a newer version on [GitHub Releases](https://github.com/kernoeb/gitublo/releases) after it opens, then every 6 hours. To check now, choose **Check for updates…** in the Gitublo menu or with ⌘K.

When a newer version is out, the bottom of the project list says so. Gitublo downloads it in the background, then shows **Restart to update**. If you quit first, the new version opens the next time you start Gitublo. **What's new** opens the release notes.

Gitublo checks that each release is signed with the project's key before it installs it.

The app cannot update itself when it is installed where you cannot write, such as by the `.deb` package. It then only tells you that a newer version is out, with a link to the release.

To turn the automatic checks off, set `"updates": false` in the [configuration](#configuration). **Check for updates…** still works.

## Cache

Gitublo keeps the last list of projects and their merge requests in a cache, so the list shows at once on the next launch. The cache is `~/Library/Caches/gitublo/projects.json` on macOS and `~/.cache/gitublo/projects.json` on Linux.

The same folder keeps the last project you looked at (`last-project`), the projects' visibility (`visibility.json`) and the profile pictures (`avatars`).

## Environment variables

- `GITUBLO_ROOTS` replaces `roots` for one run. It takes a list of folders separated by `:`. Folders you add or remove during that run are not saved.
- Token variables: see [Tokens](#tokens).

## Keyboard shortcuts

On Linux, use Ctrl where macOS uses ⌘. Press ⌘/ in the app to see this list.

| Keys | What they do |
|---|---|
| ⌘K | Find a project, branch, merge request, commit or action |
| ⌥⌘1 and ⌥⌘2 | Show the projects with changes, or all projects |
| ⌘R | Scan again and read the merge requests |
| ⌘1, ⌘2, ⌘3 | Filter branches, commits or files, then use ↑, ↓ and Enter in that list |
| N and ⇧N, or ] and [ | Go to the next or previous change in the diff |
| ⇧⌘M | Open or close the merge request |
| ⇧⌘F | Show the worktree's folder in Finder |
| ⌘I | Open the issue |
| ⌘O | Open the merge request, or the project, in the browser |
| ⌘D | Diff options |
| ⇧⌘D | Unified or side by side diff |

The window has 5 panes, left to right: the projects, the branches, the history, the files and the diff. Gitublo works from the keyboard, as Finder's column view does. The pane the keyboard is in shows its selected row in blue, the others in grey.

| Keys | What they do |
|---|---|
| ← and → | Go to the previous or next pane |
| ↑ and ↓ | Move in the pane: the rest of the window follows at once. In the diff, scroll it. |
| ⇧↑ and ⇧↓, in the history | Select several commits, to see their changes together |
| Page Up and Page Down | Move 10 rows, or a page of the diff |
| Home and End, or ⌥↑ and ⌥↓ | Go to the first or last row |
| Enter | Go to the next pane |
| Esc | Close the menu or the merge request, or go back to one commit when several are selected, else go back one pane. In a filter, clear it, then leave it. |
| Letters, in the project list | Go to the project whose name starts with them |

Opening a project from anywhere, such as the search, selects it in the project list and scrolls the list to it. A project that the list does not show, such as one with no changes in **Changed**, shows alone under "Opened" at the top. The list mode stays as you chose it.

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

## Read-only

Gitublo never writes to your repositories. It does not fetch, commit, stage or refresh the index. See [CLAUDE.md](../CLAUDE.md#read-only-rules) for how it keeps that promise.
