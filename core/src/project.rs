use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};

use crate::remote::{Hosts, parse_remote_with};
use crate::status::{Status, files, numstat, status, summary};
use crate::{ChangeSummary, Error, FileStatus, Project, Remote, Worktree, git, gitx};

/// Days in `Project::activity`.
pub const ACTIVITY_DAYS: usize = 14;

/// Reads everything the dashboard shows about one repository.
///
/// `path` is the main worktree. `Project::root` is set to the name of its parent folder;
/// use [`scan`] to get the name of the search root instead.
///
/// # Errors
///
/// When `path` is not a repository or git cannot read it.
pub fn load_project(path: &Path) -> Result<Project, Error> {
    load_project_with(path, &Hosts::default())
}

/// As [`load_project`], with `hosts` to tell the origin's GitLab or GitHub server.
///
/// # Errors
///
/// As [`load_project`].
pub fn load_project_with(path: &Path, hosts: &Hosts) -> Result<Project, Error> {
    let path = fs::canonicalize(path).map_err(|e| Error::io(path, &e))?;
    if !path.join(".git").is_dir() {
        return Err(Error::NotARepo(path));
    }
    let root = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let p = path.as_path();

    std::thread::scope(|s| {
        // `git status` is the slow part: start it first, then read the rest with gix meanwhile.
        let main_state = s.spawn(move || worktree_state(p));
        let repo = gitx::open(p)?;
        let linked: Vec<_> = gitx::linked_worktrees(&repo)
            .into_iter()
            .filter(|l| !same_path(l, p))
            .map(|l| s.spawn(move || worktree_state(&l).map(|st| (l, st))))
            .collect();

        let last_commit = repo.head_commit().ok().as_ref().and_then(gitx::to_commit);
        let activity = activity(&repo);
        let (latest_tag, commits_since_tag) = gitx::latest_tag(&repo);
        let remote = gitx::origin_url(&repo).and_then(|u| parse_remote_with(&u, hosts));
        let default = gitx::default_branch(&repo);
        let default_short = default.as_deref().map(short_ref);

        let (main_status, main_changes) = main_state
            .join()
            .unwrap_or_else(|_| Err(Error::NotARepo(path.clone())))?;
        let mut states = vec![(path.clone(), true, main_status, main_changes)];
        for h in linked {
            // A broken linked worktree is skipped rather than failing the project.
            if let Ok(Ok((l, (st, changes)))) = h.join() {
                states.push((l, false, st, changes));
            }
        }

        // Ancestor check in-process; the squash check needs `git patch-id`, so it runs in threads.
        let checks: Vec<_> = states
            .iter()
            .map(|(_, _, st, _)| {
                let (Some(b), Some(d)) = (&st.branch, &default) else {
                    return Ok(false);
                };
                if Some(b) == default_short.as_ref() {
                    return Ok(false);
                }
                let Some(info) = gitx::merge_info(&repo, d, b) else {
                    return Ok(false);
                };
                if info.ancestor || info.fresh {
                    return Ok(info.ancestor);
                }
                let Some(base) = info.base else {
                    return Ok(false);
                };
                let d = d.clone();
                let key = (path.clone(), info.branch_tip, info.default_tip);
                Err(s.spawn(move || squash_merged_cached(p, key, &base, &d)))
            })
            .collect();
        let worktrees: Vec<Worktree> = states
            .into_iter()
            .zip(checks)
            .map(|((wt_path, is_main, st, changes), check)| {
                let merged = check.unwrap_or_else(|h| h.join().unwrap_or(false));
                Worktree {
                    path: wt_path,
                    branch: st.branch,
                    is_main,
                    changes,
                    sync: st.sync,
                    merged,
                }
            })
            .collect();
        let main = &worktrees[0];
        Ok(Project {
            id: path.to_string_lossy().into_owned(),
            name: display_name(&path, remote.as_ref()),
            path: path.clone(),
            root,
            branch: main.branch.clone().unwrap_or_else(|| "(detached)".into()),
            changes: main.changes.clone(),
            sync: main.sync,
            last_commit,
            activity,
            stashes: stash_count(p),
            latest_tag,
            commits_since_tag,
            remote,
            default_branch: default_short,
            worktrees,
        })
    })
}

/// Discovers the repositories under `roots` and loads them all in parallel.
///
/// The name a project shows: its repository's, the last part of the origin
/// remote's path, else its folder's. A clone in `~/work/memodou` of
/// `acme/trimanote` is "trimanote".
#[must_use]
pub fn display_name(path: &Path, remote: Option<&Remote>) -> String {
    let from_remote = remote
        .and_then(|r| r.path.rsplit('/').next())
        .map(|n| n.strip_suffix(".git").unwrap_or(n))
        .filter(|n| !n.is_empty());
    match from_remote {
        Some(n) => n.to_owned(),
        None => folder_name(path),
    }
}

/// The last part of a path, as the file manager shows it.
#[must_use]
pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Each project's `root` is the name of the root it was found under.
/// The order follows `discover`.
#[must_use]
pub fn scan(roots: &[PathBuf], max_depth: usize) -> Vec<Result<Project, Error>> {
    let canon_roots: Vec<(PathBuf, String)> = roots
        .iter()
        .map(|r| {
            let name = r
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (fs::canonicalize(r).unwrap_or_else(|_| r.clone()), name)
        })
        .collect();
    let paths = crate::discover(roots, max_depth);
    load_all(&paths, |p| {
        let mut project = load_project(p)?;
        if let Some((_, name)) = canon_roots
            .iter()
            .filter(|(r, _)| p.starts_with(r))
            .max_by_key(|(r, _)| r.as_os_str().len())
        {
            project.root.clone_from(name);
        }
        Ok(project)
    })
}

/// Runs `f` on every path with a small pool of threads. Keeps the input order.
pub(crate) fn load_all<T: Send>(paths: &[PathBuf], f: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let workers = std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .min(paths.len().max(1));
    let next = AtomicUsize::new(0);
    // Each result goes in as soon as it is ready: a worker that panics loses one path, not all of its own.
    let out = Mutex::new(Vec::with_capacity(paths.len()));
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = paths.get(i) else { break };
                        let t = f(p);
                        out.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push((i, t));
                    }
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
    });
    let mut out = out
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, t)| t).collect()
}

fn worktree_state(dir: &Path) -> Result<(Status, ChangeSummary), Error> {
    let st = status(dir)?;
    // A clean tree needs no diff: most repositories are clean, and diff is the slow part.
    let stats = if st.entries.iter().any(|e| e.status != FileStatus::Untracked) {
        numstat(dir, st.has_head)?
    } else {
        HashMap::default()
    };
    let changes = summary(dir, &files(dir, &st, &stats));
    Ok((st, changes))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || fs::canonicalize(a).ok().as_deref() == Some(b)
}

fn short_ref(r: &str) -> String {
    r.strip_prefix("refs/heads/")
        .or_else(|| r.strip_prefix("refs/remotes/origin/"))
        .unwrap_or(r)
        .to_string()
}

type SquashKey = (PathBuf, String, String);

/// Squash checks cost up to 200 ms on big branches; the answer only changes when one of the two tips moves.
fn squash_merged_cached(path: &Path, key: SquashKey, base: &str, default: &str) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<SquashKey, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return *v;
    }
    let merged = squash_merged(path, base, &key.1, default);
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, merged);
    merged
}

/// Detects a squash merge: the branch's whole diff equals one commit on the default branch.
/// Uses patch ids, so it only reads. Looks at the last 300 commits of the default branch.
fn squash_merged(path: &Path, base: &str, branch_ref: &str, default: &str) -> bool {
    const PATCH: &[&str] = &["--no-ext-diff", "--no-textconv", "--no-renames"];
    let Some(names) = git::try_run(
        path,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            base,
            branch_ref,
        ],
    ) else {
        return false;
    };
    let names = git::text(names);
    let mut wanted: Vec<&str> = names.split('\0').filter(|n| !n.is_empty()).collect();
    wanted.sort_unstable();
    if wanted.is_empty() || wanted.len() > 500 {
        return false;
    }
    // Cheap first pass on file names. The pathspec cuts each commit's list down to the
    // branch's files, so a candidate touches all of them and maybe others too.
    // Only candidates get their patch read, which keeps most commits out of the work.
    let range = format!("{base}..{default}");
    let mut args = vec![
        "log",
        "--no-merges",
        "-n300",
        "--no-renames",
        "--name-only",
        "-z",
        "--format=%x01%H",
        &range,
        "--",
    ];
    let specs: Vec<String> = wanted.iter().map(|n| format!(":(literal){n}")).collect();
    args.extend(specs.iter().map(String::as_str));
    let Some(log) = git::try_run(path, &args) else {
        return false;
    };
    let log = git::text(log);
    let candidates: Vec<&str> = log
        .split('\x01')
        .filter_map(|rec| {
            let mut fields = rec.split(['\0', '\n']).filter(|f| !f.is_empty());
            let sha = fields.next()?;
            let mut files: Vec<&str> = fields.collect();
            files.sort_unstable();
            (files == wanted).then_some(sha)
        })
        .collect();
    if candidates.is_empty() {
        return false;
    }
    let mut args = vec!["diff"];
    args.extend_from_slice(PATCH);
    args.extend([base, branch_ref]);
    let Some(diff) = git::try_run(path, &args) else {
        return false;
    };
    let Some(want) = patch_ids(path, &diff).into_iter().next() else {
        return false;
    };
    let mut args = vec!["show", "--format=commit %H"];
    args.extend_from_slice(PATCH);
    args.extend(candidates.iter().copied());
    let Some(shown) = git::try_run(path, &args) else {
        return false;
    };
    patch_ids(path, &shown).contains(&want)
}

fn patch_ids(path: &Path, diff: &[u8]) -> Vec<String> {
    git::run_stdin(path, &["patch-id", "--stable"], Some(diff))
        .map(|o| {
            git::text(o)
                .lines()
                .filter_map(|l| l.split(' ').next().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Commits per local day for the last 14 days, oldest first. Counts HEAD and every local branch.
fn activity(repo: &gix::Repository) -> Vec<u32> {
    let mut days = vec![0u32; ACTIVITY_DAYS];
    let today = Local::now().date_naive();
    let first = today - chrono::Days::new(ACTIVITY_DAYS as u64 - 1);
    for t in gitx::commit_times_since(repo, local_midnight(first)) {
        let Some(day) = Local.timestamp_opt(t, 0).single().map(|d| d.date_naive()) else {
            continue;
        };
        if let Some(slot) = usize::try_from((day - first).num_days())
            .ok()
            .and_then(|i| days.get_mut(i))
        {
            *slot = slot.saturating_add(1);
        }
    }
    days
}

/// Days since 1970-01-01 in the local time zone: two times on the same local day give the same number.
#[must_use]
pub fn local_day(time: i64) -> i64 {
    let offset = Local
        .timestamp_opt(time, 0)
        .single()
        .map_or(0, |d| i64::from(d.offset().local_minus_utc()));
    time.saturating_add(offset).div_euclid(86_400)
}

/// The local hour and minute of Unix time `time`.
#[must_use]
pub fn local_hour_minute(time: i64) -> (i64, i64) {
    let offset = Local
        .timestamp_opt(time, 0)
        .single()
        .map_or(0, |d| i64::from(d.offset().local_minus_utc()));
    let minutes = time.saturating_add(offset).rem_euclid(86_400) / 60;
    (minutes / 60, minutes % 60)
}

fn local_midnight(day: NaiveDate) -> i64 {
    let midnight = day.and_time(NaiveTime::MIN);
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map_or(0, |d| d.timestamp())
}

/// Each stash is one line of the stash reflog: reading it avoids a process.
fn stash_count(path: &Path) -> u32 {
    fs::read(path.join(".git/logs/refs/stash")).map_or(0, |d| {
        u32::try_from(memchr::memchr_iter(b'\n', &d).count()).unwrap_or(u32::MAX)
    })
}

#[cfg(test)]
mod naming_tests {
    use super::*;
    use crate::RemoteKind;

    fn remote(path: &str) -> Remote {
        Remote {
            host: "github.com".into(),
            path: path.into(),
            kind: RemoteKind::GitHub,
            web_url: format!("https://github.com/{path}"),
        }
    }

    #[test]
    fn a_project_is_named_after_its_repository() {
        let folder = Path::new("/Users/ann/superconductor/projects/memodou");
        assert_eq!(
            display_name(folder, Some(&remote("acme/trimanote"))),
            "trimanote"
        );
        assert_eq!(
            display_name(folder, Some(&remote("acme/tools/trimanote.git"))),
            "trimanote"
        );
        assert_eq!(display_name(folder, None), "memodou");
        assert_eq!(folder_name(folder), "memodou");
    }
}
