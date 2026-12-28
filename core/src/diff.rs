use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::status::{MAX_TEXT_BYTES, empty_tree, is_binary};
use crate::{BranchBase, ChangedFile, Error, FileStatus, git, gitx};

const DIFF_FLAGS: &[&str] = &[
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "-M",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// The working tree against HEAD as one unified patch, in `git diff` format.
///
/// Holds staged and unstaged changes, then every untracked file as a new file.
/// Binary untracked files, and text files over 2 MB, appear as "Binary files … differ".
///
/// # Errors
///
/// When a git command fails.
pub fn working_diff(worktree_path: &Path) -> Result<String, Error> {
    let base = if has_head(worktree_path) {
        "HEAD".to_string()
    } else {
        empty_tree(worktree_path)?
    };
    let mut args = vec!["diff"];
    args.extend_from_slice(DIFF_FLAGS);
    args.extend([base.as_str(), "--"]);
    let mut patch = git::text(git::run(worktree_path, &args)?);

    let others = git::run(
        worktree_path,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    for rel in git::text(others).split('\0').filter(|p| !p.is_empty()) {
        untracked_patch(worktree_path, rel, &mut patch);
    }
    Ok(patch)
}

/// The patch a commit introduces. A merge commit shows its diff against the first parent.
///
/// # Errors
///
/// When `git show` fails, for example for an unknown `sha`.
pub fn commit_diff(path: &Path, sha: &str) -> Result<String, Error> {
    let mut args = vec!["show", "--format=", "--diff-merges=first-parent"];
    args.extend_from_slice(DIFF_FLAGS);
    args.extend(["--end-of-options", sha, "--"]);
    Ok(git::text(git::run(path, &args)?))
}

fn has_head(path: &Path) -> bool {
    git::try_run(path, &["rev-parse", "--verify", "-q", "HEAD"]).is_some()
}

fn untracked_patch(root: &Path, rel: &str, out: &mut String) {
    let full = root.join(rel);
    let Ok(meta) = fs::symlink_metadata(&full) else {
        return;
    };
    if meta.is_dir() {
        return;
    }
    let (a, b) = (
        quote_path(&format!("a/{rel}")),
        quote_path(&format!("b/{rel}")),
    );
    let (mode, data) = if meta.file_type().is_symlink() {
        let target = fs::read_link(&full)
            .map(|t| t.to_string_lossy().into_owned())
            .unwrap_or_default();
        ("120000", Some(target.into_bytes()))
    } else if meta.len() > MAX_TEXT_BYTES {
        (file_mode(&meta), None)
    } else {
        (file_mode(&meta), fs::read(&full).ok())
    };
    let _ = writeln!(out, "diff --git {a} {b}\nnew file mode {mode}");
    let Some(data) = data.filter(|d| !is_binary(d)) else {
        let _ = writeln!(out, "Binary files /dev/null and {b} differ");
        return;
    };
    if data.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(&data);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let count = if lines.len() == 1 {
        String::new()
    } else {
        format!(",{}", lines.len())
    };
    let _ = writeln!(out, "--- /dev/null\n+++ {b}\n@@ -0,0 +1{count} @@");
    for line in &lines {
        out.push('+');
        out.push_str(line);
    }
    if !text.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

#[cfg(unix)]
fn file_mode(meta: &fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 != 0 {
        "100755"
    } else {
        "100644"
    }
}

#[cfg(not(unix))]
fn file_mode(_: &fs::Metadata) -> &'static str {
    "100644"
}

/// Quotes a path the way git does when it holds a quote, a backslash or a control character.
fn quote_path(p: &str) -> String {
    if !p.chars().any(|c| c == '"' || c == '\\' || c.is_control()) {
        return p.to_string();
    }
    let mut q = String::from("\"");
    for c in p.chars() {
        match c {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            '\n' => q.push_str("\\n"),
            '\t' => q.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(q, "\\{:03o}", c as u32);
            }
            c => q.push(c),
        }
    }
    q.push('"');
    q
}

/// The files a commit changes, with lines added and deleted. A merge commit
/// lists its changes against the first parent.
///
/// # Errors
///
/// When `git show` fails, for example for an unknown `sha`.
pub fn commit_files(path: &Path, sha: &str) -> Result<Vec<ChangedFile>, Error> {
    let run = |what: &str| {
        git::run(
            path,
            &[
                "show",
                "--format=",
                "--diff-merges=first-parent",
                "-M",
                "--no-ext-diff",
                "--no-textconv",
                what,
                "-z",
                "--end-of-options",
                sha,
                "--",
            ],
        )
        .map(git::text)
    };
    Ok(join_files(&run("--name-status")?, &run("--numstat")?))
}

/// The files changed between two commits, with lines added and deleted.
///
/// # Errors
///
/// When `git diff` fails.
pub fn range_files(path: &Path, from: &str, to: &str) -> Result<Vec<ChangedFile>, Error> {
    let run = |what: &str| {
        git::run(
            path,
            &[
                "diff",
                "-M",
                "--no-ext-diff",
                "--no-textconv",
                what,
                "-z",
                "--end-of-options",
                from,
                to,
                "--",
            ],
        )
        .map(git::text)
    };
    Ok(join_files(&run("--name-status")?, &run("--numstat")?))
}

/// The patch between two commits, in `git diff` format.
///
/// # Errors
///
/// When `git diff` fails.
pub fn range_diff(path: &Path, from: &str, to: &str) -> Result<String, Error> {
    let mut args = vec!["diff"];
    args.extend_from_slice(DIFF_FLAGS);
    args.extend(["--end-of-options", from, to, "--"]);
    Ok(git::text(git::run(path, &args)?))
}

/// The two ends to compare to see the changes of `shas` together: what came
/// before them, and the last of them. None when they do not follow each other,
/// as with commits of two branches not merged yet.
///
/// # Errors
///
/// When git cannot read one of the commits.
pub fn commits_ends(path: &Path, shas: &[String]) -> Result<Option<(String, String)>, Error> {
    let picked: HashSet<&str> = shas.iter().map(String::as_str).collect();
    let mut args = vec!["rev-list", "--parents", "--no-walk", "--end-of-options"];
    args.extend(&picked);
    args.push("--");
    let listed = git::text(git::run(path, &args)?);
    let mut tips = picked.clone();
    let mut before: Vec<&str> = Vec::new();
    let mut has_root = false;
    let mut first_parents: HashMap<&str, Option<&str>> = HashMap::new();
    for line in listed.lines() {
        let mut parents = line.split(' ');
        let sha = parents.next().unwrap_or_default();
        let mut parents = parents.peekable();
        first_parents.insert(sha, parents.peek().copied());
        has_root |= parents.peek().is_none();
        for parent in parents {
            tips.remove(parent);
            if !picked.contains(parent) && !before.contains(&parent) {
                before.push(parent);
            }
        }
    }
    let mut tips = tips.into_iter();
    let (Some(tip), None) = (tips.next(), tips.next()) else {
        return Ok(None);
    };
    // Along first parents, a merge counts for all it brought, as when it is
    // shown alone.
    let mut oldest = tip;
    let mut followed = 1;
    while let Some(Some(parent)) = first_parents.get(oldest)
        && picked.contains(parent)
    {
        oldest = parent;
        followed += 1;
    }
    if followed == picked.len() {
        let base = match first_parents.get(oldest).copied().flatten() {
            Some(parent) => parent.to_owned(),
            None => empty_tree(path)?,
        };
        return Ok(Some((base, tip.to_owned())));
    }
    // One commit too many is enough to know.
    let max = format!("--max-count={}", picked.len() + 1);
    let holds = |base: Option<&str>| -> Result<bool, Error> {
        let not = base.map(|b| format!("^{b}"));
        let mut args = vec!["rev-list", max.as_str(), tip];
        args.extend(not.as_deref());
        args.push("--");
        let between = git::text(git::run(path, &args)?);
        Ok(between.lines().count() == picked.len() && between.lines().all(|l| picked.contains(l)))
    };
    for base in before {
        if holds(Some(base))? {
            return Ok(Some((base.to_owned(), tip.to_owned())));
        }
    }
    if has_root && holds(None)? {
        return Ok(Some((empty_tree(path)?, tip.to_owned())));
    }
    Ok(None)
}

/// Where `rev` left the default branch, and how many commits it made since.
/// None on the default branch itself, or when there is no default branch.
///
/// # Errors
///
/// When the repository cannot be read.
pub fn branch_base(path: &Path, rev: &str) -> Result<Option<BranchBase>, Error> {
    let repo = gitx::open(path)?;
    let Some(default) = gitx::default_branch(&repo) else {
        return Ok(None);
    };
    let id = |name: &str| {
        repo.rev_parse_single(name)
            .ok()
            .and_then(|id| id.object().ok()?.peel_to_commit().ok())
            .map(|c| c.id)
    };
    let (Some(tip), Some(main)) = (id(rev), id(&default)) else {
        return Ok(None);
    };
    let name = short_branch(&default);
    let local_default = format!("refs/heads/{name}");
    if tip == main || rev == default || rev == local_default || rev == name {
        return Ok(None);
    }
    let Some(base) = repo
        .merge_base(tip, main)
        .ok()
        .flatten()
        .map(gix::Id::detach)
    else {
        return Ok(None);
    };
    let range = format!("{base}..{tip}");
    let count = git::run(path, &["rev-list", "--count", &range])?;
    let commits = git::text(count).trim().parse().unwrap_or(0);
    Ok(Some(BranchBase {
        name: name.to_owned(),
        base: base.to_string(),
        tip: tip.to_string(),
        commits,
    }))
}

/// The full name of branch `name`: the local one, else origin's. None when
/// the repository has neither.
#[must_use]
pub fn branch_ref(path: &Path, name: &str) -> Option<String> {
    let repo = gitx::open(path).ok()?;
    [
        format!("refs/heads/{name}"),
        format!("refs/remotes/origin/{name}"),
    ]
    .into_iter()
    .find(|r| repo.try_find_reference(r.as_str()).ok().flatten().is_some())
}

/// "refs/remotes/origin/main" and "refs/heads/main" give "main".
fn short_branch(full: &str) -> &str {
    full.strip_prefix("refs/heads/")
        .or_else(|| {
            full.strip_prefix("refs/remotes/")
                .and_then(|r| r.split_once('/').map(|(_, b)| b))
        })
        .unwrap_or(full)
}

/// Joins `--name-status -z` and `--numstat -z` outputs of the same diff.
fn join_files(names: &str, numstat: &str) -> Vec<ChangedFile> {
    let mut counts = HashMap::new();
    let mut it = numstat.split('\0');
    while let Some(rec) = it.next() {
        let mut parts = rec.splitn(3, '\t');
        let (Some(a), Some(d), Some(p)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // A rename has an empty path, then the old and the new path as fields.
        let path = if p.is_empty() {
            let _old = it.next();
            it.next().unwrap_or_default().to_owned()
        } else {
            p.to_owned()
        };
        counts.insert(path, (a.parse().unwrap_or(0), d.parse().unwrap_or(0)));
    }
    let mut out = Vec::new();
    let mut it = names.split('\0');
    while let Some(code) = it.next() {
        let Some(letter) = code.chars().next() else {
            continue;
        };
        let status = match letter {
            'A' => FileStatus::Added,
            'D' => FileStatus::Deleted,
            'R' | 'C' => FileStatus::Renamed,
            _ => FileStatus::Modified,
        };
        if matches!(letter, 'R' | 'C') {
            let _old = it.next();
        }
        let Some(path) = it.next().filter(|p| !p.is_empty()) else {
            continue;
        };
        let (added, deleted) = counts.get(path).copied().unwrap_or((0, 0));
        out.push(ChangedFile {
            path: path.to_owned(),
            status,
            added,
            deleted,
            size_bytes: 0,
        });
    }
    out
}

/// Each file's part of a patch: its path (the new one for a rename) and
/// where its text is. Parts keep the patch's order.
#[must_use]
pub fn split_patch(patch: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let mut starts: Vec<usize> = Vec::new();
    let mut at = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(at);
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).copied().chain([patch.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| (part_path(&patch[start..end]), start..end))
        .collect()
}

/// The path a file's part of a patch is about.
fn part_path(part: &str) -> String {
    let mut lines = part.lines();
    let header = lines.next().unwrap_or_default();
    for line in lines {
        if let Some(p) = line.strip_prefix("rename to ") {
            return p.to_owned();
        }
        if let Some(p) = line.strip_prefix("+++ b/") {
            return p.to_owned();
        }
        if line.starts_with("@@") {
            break;
        }
    }
    // "diff --git a/P b/P": with no rename, both halves are the same path.
    let rest = header.strip_prefix("diff --git a/").unwrap_or_default();
    let half = rest.len().saturating_sub(3) / 2;
    match (rest.get(..half), rest.get(half..)) {
        (Some(p), Some(tail)) if tail.strip_prefix(" b/") == Some(p) => p.to_owned(),
        _ => header
            .rsplit_once(" b/")
            .map(|(_, p)| p.to_owned())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/src/a b.ts b/src/a b.ts\n\
index 1..2 100644\n--- a/src/a b.ts\n+++ b/src/a b.ts\n@@ -1 +1 @@\n-x\n+y\n\
diff --git a/old.ts b/new.ts\nsimilarity index 90%\nrename from old.ts\nrename to new.ts\n\
diff --git a/gone.ts b/gone.ts\ndeleted file mode 100644\n--- a/gone.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-z\n\
diff --git a/logo.png b/logo.png\nnew file mode 100644\nBinary files /dev/null and b/logo.png differ\n";

    #[test]
    fn splits_a_patch_by_file() {
        let parts = split_patch(PATCH);
        let paths: Vec<&str> = parts.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["src/a b.ts", "new.ts", "gone.ts", "logo.png"]);
        let (_, first) = &parts[0];
        assert!(PATCH[first.clone()].ends_with("+y\n"));
        assert!(PATCH[parts[3].1.clone()].starts_with("diff --git a/logo.png"));
        assert_eq!(split_patch(""), []);
    }

    #[test]
    fn joins_name_status_and_numstat() {
        let names = "M\0src/cart.ts\0R087\0old.ts\0new.ts\0A\0logo.png\0D\0gone.ts\0";
        let stats =
            "3\t1\tsrc/cart.ts\0\x32\t0\t\0old.ts\0new.ts\0-\t-\tlogo.png\0\x30\t4\tgone.ts\0";
        let files = join_files(names, stats);
        let got: Vec<(&str, FileStatus, u32, u32)> = files
            .iter()
            .map(|f| (f.path.as_str(), f.status, f.added, f.deleted))
            .collect();
        assert_eq!(
            got,
            [
                ("src/cart.ts", FileStatus::Modified, 3, 1),
                ("new.ts", FileStatus::Renamed, 2, 0),
                ("logo.png", FileStatus::Added, 0, 0),
                ("gone.ts", FileStatus::Deleted, 0, 4),
            ]
        );
    }

    #[test]
    fn short_names_of_default_branches() {
        assert_eq!(short_branch("refs/remotes/origin/main"), "main");
        assert_eq!(short_branch("refs/heads/master"), "master");
        assert_eq!(short_branch("trunk"), "trunk");
    }
}
