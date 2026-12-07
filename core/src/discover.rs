use std::fs;
use std::path::{Path, PathBuf};

/// Folders never worth entering: dependencies and build output.
pub(crate) const SKIPPED_DIRS: &[&str] = &["node_modules", "target", "vendor", "Pods"];

/// Finds Git repositories under `roots`, at most `max_depth` folders down.
///
/// Returns main worktrees only, sorted, without duplicates. Linked worktrees and
/// submodules (a `.git` file instead of a folder) are skipped, and so are hidden
/// folders, `node_modules` and `target`. A repository's own subfolders are not searched.
#[must_use]
pub fn discover(roots: &[PathBuf], max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        walk(root, max_depth, &mut found);
    }
    let mut found: Vec<PathBuf> = found
        .into_iter()
        .map(|p| fs::canonicalize(&p).unwrap_or(p))
        .collect();
    found.sort();
    found.dedup();
    found
}

fn walk(dir: &Path, depth_left: usize, found: &mut Vec<PathBuf>) {
    match fs::symlink_metadata(dir.join(".git")) {
        Ok(m) if m.is_dir() => {
            found.push(dir.to_path_buf());
            return;
        }
        // A `.git` file: linked worktree or submodule.
        Ok(_) => return,
        Err(_) => {}
    }
    if depth_left == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_ref()) {
            continue;
        }
        // file_type does not follow symlinks, so links cannot make loops.
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            walk(&entry.path(), depth_left - 1, found);
        }
    }
}

/// The main worktree of the repository at `path`, canonical.
///
/// `path` may be a main worktree, a linked worktree (its main repository is
/// returned) or the `.git` folder itself. None when it is none of these, and
/// for a submodule or a bare repository, which have no main worktree to show.
#[must_use]
pub fn repository_of(path: &Path) -> Option<PathBuf> {
    let path = fs::canonicalize(path).ok()?;
    if path.file_name().is_some_and(|n| n == ".git") && path.is_dir() {
        return repository_of(path.parent()?);
    }
    let dot_git = path.join(".git");
    let meta = fs::symlink_metadata(&dot_git).ok()?;
    if meta.is_dir() {
        return Some(path);
    }
    // A linked worktree's `.git` file names its folder under the main `.git`,
    // and that folder's `commondir` names the main `.git`.
    let text = fs::read_to_string(&dot_git).ok()?;
    let git_dir = path.join(text.trim().strip_prefix("gitdir:")?.trim());
    let common = fs::read_to_string(git_dir.join("commondir")).ok()?;
    let common = fs::canonicalize(git_dir.join(common.trim())).ok()?;
    let main = common.parent()?;
    (common.file_name()? == ".git" && main.join(".git").is_dir()).then(|| main.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn repository_of_resolves_worktrees_and_the_git_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let main = base.join("main");
        fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&main, &["worktree", "add", "-q", "../linked", "-b", "side"]);
        let plain = base.join("plain");
        fs::create_dir(&plain).unwrap();

        assert_eq!(repository_of(&main), Some(main.clone()));
        assert_eq!(repository_of(&main.join(".git")), Some(main.clone()));
        assert_eq!(repository_of(&base.join("linked")), Some(main.clone()));
        assert_eq!(repository_of(&plain), None);
        assert_eq!(repository_of(&base.join("missing")), None);
    }
}
