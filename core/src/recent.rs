use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::{gitx, status};

/// When the repository at `path` last changed: the newest of its local branch
/// tips and of the files changed in its main worktree, in Unix seconds.
///
/// Reads only: refs in-process, then one `git status` without locks. None when
/// it is not a repository, or has no commit and no changed file.
#[must_use]
pub fn last_change(path: &Path) -> Option<i64> {
    let commit = gitx::open(path).ok().and_then(|r| gitx::newest_tip(&r));
    let files = status::status(path).ok().and_then(|st| {
        st.entries
            .iter()
            .filter_map(|e| {
                fs::symlink_metadata(path.join(&e.path))
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| i64::try_from(d.as_secs()).ok())
            })
            .max()
    });
    commit.max(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str], date: &str) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn last_change_takes_the_newest_branch_or_changed_file() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = fs::canonicalize(tmp.path()).unwrap();
        assert_eq!(last_change(&repo), None);

        git(&repo, &["init", "-q", "-b", "main"], "");
        git(
            &repo,
            &["commit", "-q", "--allow-empty", "-m", "old"],
            "2001-01-01T00:00:00Z",
        );
        assert_eq!(last_change(&repo), Some(978_307_200));

        // A side branch with a newer commit counts, though HEAD is older.
        git(&repo, &["checkout", "-q", "-b", "side"], "");
        git(
            &repo,
            &["commit", "-q", "--allow-empty", "-m", "newer"],
            "2002-01-01T00:00:00Z",
        );
        git(&repo, &["checkout", "-q", "main"], "");
        assert_eq!(last_change(&repo), Some(1_009_843_200));

        fs::write(repo.join("notes.txt"), "draft").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let changed = last_change(&repo).unwrap();
        assert!(changed.abs_diff(i64::try_from(now).unwrap()) < 60);
    }
}
