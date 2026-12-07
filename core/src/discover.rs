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
