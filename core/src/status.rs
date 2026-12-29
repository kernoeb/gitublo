//! Working tree state of one worktree: branch, sync and changed files.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::{ChangeSummary, ChangedFile, Error, FileStatus, Sync, git};

/// Untracked files above this size are not read to count their lines.
pub(crate) const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct Status {
    /// None when detached.
    pub branch: Option<String>,
    /// False before the first commit.
    pub has_head: bool,
    /// The full sha of HEAD. None before the first commit.
    pub head: Option<String>,
    pub sync: Option<Sync>,
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub path: String,
    pub orig: Option<String>,
    pub status: FileStatus,
}

pub(crate) fn status(dir: &Path) -> Result<Status, Error> {
    let out = git::run(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ],
    )?;
    Ok(parse_status(&git::text(out)))
}

pub(crate) fn parse_status(out: &str) -> Status {
    let mut s = Status {
        has_head: true,
        ..Status::default()
    };
    let mut upstream = false;
    let mut fields = out.split('\0');
    while let Some(rec) = fields.next() {
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(v) = h.strip_prefix("branch.oid ") {
                s.has_head = v != "(initial)";
                s.head = s.has_head.then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.head ") {
                s.branch = (v != "(detached)").then(|| v.to_string());
            } else if h.starts_with("branch.upstream ") {
                upstream = true;
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut it = v.split(' ');
                let ahead = it
                    .next()
                    .and_then(|a| a.trim_start_matches('+').parse().ok())
                    .unwrap_or(0);
                let behind = it
                    .next()
                    .and_then(|b| b.trim_start_matches('-').parse().ok())
                    .unwrap_or(0);
                if upstream {
                    s.sync = Some(Sync { ahead, behind });
                }
            }
            continue;
        }
        let kind = rec.as_bytes().first().copied();
        match kind {
            Some(b'1') => {
                // 1 XY sub mH mI mW hH hI path
                let parts: Vec<&str> = rec.splitn(9, ' ').collect();
                if parts.len() == 9 {
                    s.entries.push(Entry {
                        path: parts[8].into(),
                        orig: None,
                        status: xy_status(parts[1]),
                    });
                }
            }
            Some(b'2') => {
                // 2 XY sub mH mI mW hH hI Xscore path, then the original path as its own field.
                let parts: Vec<&str> = rec.splitn(10, ' ').collect();
                let orig = fields.next().map(str::to_string);
                if parts.len() == 10 {
                    s.entries.push(Entry {
                        path: parts[9].into(),
                        orig,
                        status: FileStatus::Renamed,
                    });
                }
            }
            Some(b'u') => {
                let parts: Vec<&str> = rec.splitn(11, ' ').collect();
                if parts.len() == 11 {
                    s.entries.push(Entry {
                        path: parts[10].into(),
                        orig: None,
                        status: FileStatus::Modified,
                    });
                }
            }
            Some(b'?') => {
                s.entries.push(Entry {
                    path: rec[2..].into(),
                    orig: None,
                    status: FileStatus::Untracked,
                });
            }
            _ => {}
        }
    }
    s
}

fn xy_status(xy: &str) -> FileStatus {
    if xy.contains('D') {
        FileStatus::Deleted
    } else if xy.starts_with('A') {
        FileStatus::Added
    } else {
        FileStatus::Modified
    }
}

/// Lines added and deleted per path, tracked files only, against HEAD.
pub(crate) fn numstat(dir: &Path, has_head: bool) -> Result<HashMap<String, (u32, u32)>, Error> {
    let base = if has_head {
        "HEAD".to_string()
    } else {
        empty_tree(dir)?
    };
    let out = git::run(
        dir,
        &[
            "diff",
            "--numstat",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            &base,
            "--",
        ],
    )?;
    let out = git::text(out);
    let mut map = HashMap::new();
    for rec in out.split('\0') {
        let mut it = rec.splitn(3, '\t');
        let (Some(a), Some(d), Some(p)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        // Binary files show "-".
        map.insert(
            p.to_string(),
            (a.parse().unwrap_or(0), d.parse().unwrap_or(0)),
        );
    }
    Ok(map)
}

pub(crate) fn empty_tree(dir: &Path) -> Result<String, Error> {
    // Without -w, hash-object only computes the id: nothing is written.
    let out = git::run_stdin(dir, &["hash-object", "-t", "tree", "--stdin"], Some(b""))?;
    Ok(git::text(out).trim().to_string())
}

/// Joins `status` and `numstat` into one list.
pub(crate) fn files(
    dir: &Path,
    st: &Status,
    stats: &HashMap<String, (u32, u32)>,
) -> Vec<ChangedFile> {
    st.entries
        .iter()
        .map(|e| {
            let meta = fs::symlink_metadata(dir.join(&e.path)).ok();
            let size_bytes = meta.as_ref().map_or(0, fs::Metadata::len);
            let (added, deleted) = if e.status == FileStatus::Untracked {
                (
                    meta.as_ref()
                        .map_or(0, |m| count_text_lines(&dir.join(&e.path), m)),
                    0,
                )
            } else {
                let (a, d) = stats.get(&e.path).copied().unwrap_or((0, 0));
                // With a rename the old path holds the deletions.
                let (oa, od) = e
                    .orig
                    .as_ref()
                    .and_then(|o| stats.get(o))
                    .copied()
                    .unwrap_or((0, 0));
                (a.saturating_add(oa), d.saturating_add(od))
            };
            ChangedFile {
                path: e.path.clone(),
                status: e.status,
                added,
                deleted,
                size_bytes,
            }
        })
        .collect()
}

fn count_text_lines(path: &Path, meta: &fs::Metadata) -> u32 {
    if !meta.is_file() || meta.len() > MAX_TEXT_BYTES {
        return 0;
    }
    let Ok(data) = fs::read(path) else { return 0 };
    if is_binary(&data) {
        return 0;
    }
    let n = memchr::memchr_iter(b'\n', &data).count();
    u32::try_from(n + usize::from(!data.is_empty() && !data.ends_with(b"\n"))).unwrap_or(u32::MAX)
}

/// Git's own rule: a NUL byte in the first 8000 bytes means binary.
pub(crate) fn is_binary(data: &[u8]) -> bool {
    memchr::memchr(0, &data[..data.len().min(8000)]).is_some()
}

pub(crate) fn summary(dir: &Path, files: &[ChangedFile]) -> ChangeSummary {
    let mut s = ChangeSummary::default();
    for f in files {
        if f.status == FileStatus::Untracked {
            s.untracked = s.untracked.saturating_add(1);
        } else {
            s.files = s.files.saturating_add(1);
        }
        s.added = s.added.saturating_add(f.added);
        s.deleted = s.deleted.saturating_add(f.deleted);
        let mtime = fs::symlink_metadata(dir.join(&f.path))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        if let Some(t) = mtime {
            s.oldest_change = Some(s.oldest_change.map_or(t, |o: i64| o.min(t)));
            s.newest_change = Some(s.newest_change.map_or(t, |n: i64| n.max(t)));
        }
    }
    s
}

/// Lists the changed files of a worktree: staged, unstaged and untracked, against HEAD.
///
/// # Errors
///
/// When `git status` or `git diff` fails.
pub fn changed_files(worktree_path: &Path) -> Result<Vec<ChangedFile>, Error> {
    let st = status(worktree_path)?;
    let stats = numstat(worktree_path, st.has_head)?;
    Ok(files(worktree_path, &st, &stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_v2() {
        let out = "# branch.oid abc\0# branch.head feat/x\0# branch.upstream origin/feat/x\0# branch.ab +2 -3\0\
1 .M N... 100644 100644 100644 a b src/a.rs\0\
2 R. N... 100644 100644 100644 a b R100 new name.rs\0old.rs\0\
1 D. N... 100644 000000 000000 a b gone.rs\0\
? new file.txt\0";
        let s = parse_status(out);
        assert_eq!(s.head.as_deref(), Some("abc"));
        assert_eq!(s.branch.as_deref(), Some("feat/x"));
        assert_eq!(
            s.sync,
            Some(Sync {
                ahead: 2,
                behind: 3
            })
        );
        let got: Vec<(&str, FileStatus)> = s
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.status))
            .collect();
        assert_eq!(
            got,
            vec![
                ("src/a.rs", FileStatus::Modified),
                ("new name.rs", FileStatus::Renamed),
                ("gone.rs", FileStatus::Deleted),
                ("new file.txt", FileStatus::Untracked),
            ]
        );
        assert_eq!(s.entries[1].orig.as_deref(), Some("old.rs"));
    }

    #[test]
    fn no_upstream_no_sync() {
        let s = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(s.head, None);
        assert_eq!(s.sync, None);
        assert!(!s.has_head);
    }
}
