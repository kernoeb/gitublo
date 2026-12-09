//! Reads refs, commits and config in-process with gix. Opening a repository and walking
//! a few hundred commits costs about 2 ms, against 30 ms or more for the same `git` calls.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice;
use gix::revision::walk::{CommitTimeOrder, Sorting};

use crate::commits::{co_author_entries, parse_conventional};
use crate::{Commit, Error, Unpushed};

fn err(path: &Path, what: &str, e: impl std::fmt::Display) -> Error {
    Error::Git {
        path: path.to_path_buf(),
        command: format!("{what} (gix)"),
        message: e.to_string(),
    }
}

pub(crate) fn open(path: &Path) -> Result<gix::Repository, Error> {
    let mut repo = gix::open(path).map_err(|e| err(path, "open", e))?;
    // Commit walks read each commit more than once; a small cache avoids decompressing it again.
    repo.object_cache_size_if_unset(4 * 1024 * 1024);
    Ok(repo)
}

pub(crate) fn to_commit(c: &gix::Commit<'_>) -> Option<Commit> {
    let author = c.author().ok()?;
    let time = author.time().map_or(0, |t| t.seconds);
    let msg = c.message().ok()?;
    let subject = msg.summary().to_str_lossy().into_owned();
    let body = msg
        .body
        .map(|b| b.to_str_lossy().into_owned())
        .unwrap_or_default();
    let conv = parse_conventional(&subject);
    let mut authors = vec![author.name.trim().to_str_lossy().into_owned()];
    let mut emails = vec![author.email.trim().to_str_lossy().into_owned()];
    for (name, email) in co_author_entries(&body) {
        if !authors.contains(&name) {
            authors.push(name);
            emails.push(email);
        }
    }
    let sha = c.id.to_string();
    Some(Commit {
        short_sha: sha.chars().take(7).collect(),
        sha,
        kind: conv.kind,
        scope: conv.scope,
        subject: conv.subject,
        authors,
        emails,
        time,
        body: body.trim().to_owned(),
        is_merge: c.parent_ids().nth(1).is_some(),
    })
}

/// Newest first, by commit time, like `git log`.
pub(crate) fn log(path: &Path, rev: Option<&str>, limit: usize) -> Result<Vec<Commit>, Error> {
    let repo = open(path)?;
    let start = match rev {
        None => match repo.head_id() {
            Ok(id) => id.detach(),
            // No commit yet.
            Err(_) => return Ok(Vec::new()),
        },
        Some(r) => {
            let id = match repo.rev_parse_single(r) {
                Ok(id) => id,
                Err(_) if is_unborn_branch(&repo, r) => return Ok(Vec::new()),
                Err(e) => return Err(err(path, "rev-parse", e)),
            };
            let commit = id
                .object()
                .and_then(gix::Object::peel_to_commit)
                .map_err(|e| err(path, "peel", e))?;
            commit.id
        }
    };
    let walk = repo
        .rev_walk([start])
        .sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
        .all()
        .map_err(|e| err(path, "log", e))?;
    let mut out = Vec::new();
    for info in walk.take(limit) {
        let Ok(info) = info else { break };
        if let Some(c) = info.object().ok().as_ref().and_then(to_commit) {
            out.push(c);
        }
    }
    Ok(out)
}

/// True when `rev` names the branch HEAD points to and that branch has no commit yet.
fn is_unborn_branch(repo: &gix::Repository, rev: &str) -> bool {
    let Ok(head) = repo.head() else { return false };
    if !head.is_unborn() {
        return false;
    }
    head.referent_name()
        .is_some_and(|n| n.as_bstr() == rev || n.shorten() == rev)
}

/// The author times of commits reachable from HEAD or a local branch, committed since `since`.
pub(crate) fn commit_times_since(repo: &gix::Repository, since: i64) -> Vec<i64> {
    let mut tips = Vec::new();
    if let Ok(id) = repo.head_id() {
        tips.push(id.detach());
    }
    if let Ok(refs) = repo.references()
        && let Ok(branches) = refs.local_branches()
    {
        tips.extend(
            branches
                .flatten()
                .filter_map(|mut r| r.peel_to_id().ok().map(gix::Id::detach)),
        );
    }
    if tips.is_empty() {
        return Vec::new();
    }
    let Ok(walk) = repo
        .rev_walk(tips)
        .sorting(Sorting::ByCommitTimeCutoff {
            order: CommitTimeOrder::NewestFirst,
            seconds: since,
        })
        .all()
    else {
        return Vec::new();
    };
    walk.filter_map(Result::ok)
        .filter_map(|info| {
            info.object()
                .ok()?
                .author()
                .ok()?
                .time()
                .ok()
                .map(|t| t.seconds)
        })
        .collect()
}

/// The newest author time among the commits HEAD and the local branches point to.
pub(crate) fn newest_tip(repo: &gix::Repository) -> Option<i64> {
    let mut tips = Vec::new();
    if let Ok(id) = repo.head_id() {
        tips.push(id.detach());
    }
    if let Ok(refs) = repo.references()
        && let Ok(branches) = refs.local_branches()
    {
        tips.extend(
            branches
                .flatten()
                .filter_map(|mut r| r.peel_to_id().ok().map(gix::Id::detach)),
        );
    }
    tips.into_iter()
        .filter_map(|id| {
            let commit = repo.find_object(id).ok()?.try_into_commit().ok()?;
            commit.author().ok()?.time().ok().map(|t| t.seconds)
        })
        .max()
}

/// The nearest tag reachable from HEAD, and how many commits came after it.
pub(crate) fn latest_tag(repo: &gix::Repository) -> (Option<String>, u32) {
    let Ok(head) = repo.head_commit() else {
        return (None, 0);
    };
    match head
        .describe()
        .names(gix::commit::describe::SelectRef::AllTags)
        .try_resolve()
    {
        Ok(Some(r)) => (
            r.outcome.name.map(|n| n.to_str_lossy().into_owned()),
            r.outcome.depth,
        ),
        _ => (None, 0),
    }
}

/// Tag names by the sha of the commit they mark, for the commits in `shas` only.
/// Annotated tags are peeled to their commit; names are sorted.
pub(crate) fn tags(path: &Path, shas: &HashSet<&str>) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(repo) = open(path) else { return out };
    let Ok(refs) = repo.references() else {
        return out;
    };
    let Ok(all) = refs.tags() else { return out };
    for mut r in all.flatten() {
        let Ok(id) = r.peel_to_id() else { continue };
        let sha = id.to_string();
        if shas.contains(&sha.as_str()) {
            let name = r.name().shorten().to_str_lossy().into_owned();
            out.entry(sha).or_default().push(name);
        }
    }
    for names in out.values_mut() {
        names.sort();
    }
    out
}

pub(crate) fn origin_url(repo: &gix::Repository) -> Option<String> {
    repo.config_snapshot()
        .string("remote.origin.url")
        .map(|u| u.to_str_lossy().into_owned())
}

/// The full ref name of the default branch: origin/HEAD's target, else main, else master.
pub(crate) fn default_branch(repo: &gix::Repository) -> Option<String> {
    if let Ok(Some(r)) = repo.try_find_reference("refs/remotes/origin/HEAD")
        && let gix::refs::TargetRef::Symbolic(name) = r.target()
    {
        return Some(name.as_bstr().to_str_lossy().into_owned());
    }
    ["refs/heads/main", "refs/heads/master"]
        .into_iter()
        .find(|n| repo.try_find_reference(*n).ok().flatten().is_some())
        .map(str::to_string)
}

pub(crate) struct MergeInfo {
    pub branch_tip: String,
    pub default_tip: String,
    pub base: Option<String>,
    /// The branch tip was merged with a merge commit.
    pub ancestor: bool,
    /// The branch tip sits on the default branch's own line: a new branch with no commit yet.
    pub fresh: bool,
}

pub(crate) fn merge_info(repo: &gix::Repository, default: &str, branch: &str) -> Option<MergeInfo> {
    let id = |name: &str| {
        repo.find_reference(name)
            .ok()?
            .peel_to_id()
            .ok()
            .map(gix::Id::detach)
    };
    let (d, b) = (id(default)?, id(&format!("refs/heads/{branch}"))?);
    let base = if d == b {
        Some(b)
    } else {
        repo.merge_base(b, d).ok().flatten().map(gix::Id::detach)
    };
    let reachable = base == Some(b);
    // A branch merged by a merge commit is a second parent. A tip on the first-parent
    // line was never merged: it is where a new branch started (or a fast-forward).
    let fresh = reachable && on_first_parent_line(repo, d, b);
    Some(MergeInfo {
        branch_tip: b.to_string(),
        default_tip: d.to_string(),
        ancestor: reachable && !fresh,
        fresh,
        base: base.map(|i| i.to_string()),
    })
}

fn on_first_parent_line(repo: &gix::Repository, tip: gix::ObjectId, target: gix::ObjectId) -> bool {
    let Some(since) = repo.find_commit(target).ok().and_then(|c| c.time().ok()) else {
        return false;
    };
    let Ok(walk) = repo
        .rev_walk([tip])
        .first_parent_only()
        .sorting(Sorting::ByCommitTimeCutoff {
            order: CommitTimeOrder::NewestFirst,
            seconds: since.seconds,
        })
        .all()
    else {
        return false;
    };
    walk.filter_map(Result::ok).any(|info| info.id == target)
}

/// Linked worktrees whose folder still exists.
pub(crate) fn linked_worktrees(repo: &gix::Repository) -> Vec<PathBuf> {
    repo.worktrees()
        .map(|list| {
            list.iter()
                .filter_map(|w| w.base().ok())
                .filter(|p| p.exists())
                .collect()
        })
        .unwrap_or_default()
}

/// The commits of `rev` (a full branch ref, or HEAD's branch when None) that
/// its upstream does not have. None when the branch has no upstream, or HEAD
/// is detached.
pub(crate) fn unpushed(path: &Path, rev: Option<&str>, limit: usize) -> Option<Unpushed> {
    let repo = open(path).ok()?;
    let name: gix::refs::FullName = match rev {
        Some(r) => r.try_into().ok()?,
        None => repo.head_name().ok()??,
    };
    let tracking = repo
        .branch_remote_tracking_ref_name(name.as_ref(), gix::remote::Direction::Fetch)?
        .ok()?;
    let id = |n: &gix::refs::FullNameRef| {
        repo.find_reference(n)
            .ok()?
            .peel_to_id()
            .ok()
            .map(gix::Id::detach)
    };
    let (tip, upstream) = (id(name.as_ref())?, id(tracking.as_ref())?);
    let walk = repo
        .rev_walk([tip])
        .with_hidden([upstream])
        .sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
        .all()
        .ok()?;
    let shas = walk
        .take(limit)
        .filter_map(Result::ok)
        .map(|info| info.id.to_string())
        .collect();
    let short = tracking.as_bstr().to_str_lossy();
    Some(Unpushed {
        upstream: short.trim_start_matches("refs/remotes/").to_owned(),
        shas,
    })
}
