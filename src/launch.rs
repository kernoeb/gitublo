//! Folders handed to the app from outside: `open -a Gitublo .` on macOS,
//! `Gitublo .` on Linux. Each opens the repository that holds it, added
//! if Gitublo did not show it. A folder that only holds repositories is not
//! added as a search folder: a typo in `~` should not watch the whole home.

use std::path::{Path, PathBuf};

use nsh_core::element::{next_open_files, next_second_instance};
use nsh_core::prelude::*;

use crate::Ctx;

/// Opens the folders this launch names, then those of every later one.
pub fn listen(ctx: &Ctx) {
    let cwd = std::env::current_dir().unwrap_or_default();
    open_repos(ctx, folders(std::env::args().skip(1), &cwd));
    {
        let ctx = ctx.clone();
        spawn(async move {
            loop {
                let paths = next_open_files().await;
                open_repos(&ctx, paths);
            }
        });
    }
    let ctx = ctx.clone();
    spawn(async move {
        loop {
            let launch = next_second_instance().await;
            let cwd = PathBuf::from(launch.cwd);
            open_repos(&ctx, folders(launch.args, &cwd));
        }
    });
}

/// Opens the repository of each folder, off the UI thread.
fn open_repos(ctx: &Ctx, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let ctx = ctx.clone();
    spawn(async move {
        let Ok(found) =
            blocking(move || paths.iter().map(|p| repo_of(p)).collect::<Vec<_>>()).await
        else {
            return;
        };
        let mut repos = Vec::new();
        let mut nothing = Vec::new();
        for f in found {
            match f {
                Ok(repo) => repos.push(repo),
                Err(name) => nothing.push(name),
            }
        }
        if !nothing.is_empty() {
            ctx.tell(format!("No Git repository in {}", nothing.join(", ")));
        }
        if !repos.is_empty() {
            crate::folders::add(&ctx, Vec::new(), repos);
        }
    });
}

/// The main worktree of the repository at `path` or above it, as `git`
/// finds it; else the folder's name, to tell the user.
fn repo_of(path: &Path) -> Result<PathBuf, String> {
    path.ancestors()
        .find_map(gitublo_core::repository_of)
        .ok_or_else(|| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
}

/// The folders among `args`, relative ones taken from `cwd`. Flags and
/// anything that is not a folder are left out: anyone can start the app.
fn folders(args: impl IntoIterator<Item = String>, cwd: &Path) -> Vec<PathBuf> {
    args.into_iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(|arg| cwd.join(arg))
        .filter(|p| p.is_dir())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_are_kept() {
        let base = std::env::temp_dir().join(format!("gitublo-launch-{}", std::process::id()));
        std::fs::create_dir_all(base.join("repo")).unwrap();
        std::fs::write(base.join("file.txt"), "").unwrap();
        let args = ["repo", "file.txt", "-psn_0_1", "missing", "/"].map(String::from);
        assert_eq!(
            folders(args, &base),
            vec![base.join("repo"), PathBuf::from("/")]
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
