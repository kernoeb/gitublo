use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::status::{MAX_TEXT_BYTES, empty_tree, is_binary};
use crate::{Error, git};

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
