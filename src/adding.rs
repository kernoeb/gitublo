//! Adding repositories by dropping their folders on the window, and removing
//! the ones added this way.

use std::path::{Path, PathBuf};

use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::Root;

/// What a dropped folder is to Gitublo.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// A repository: its main worktree.
    Project(PathBuf),
    /// A folder that holds repositories: a new place to search.
    Root(PathBuf),
    /// Neither: its name, to tell the user.
    Nothing(String),
}

/// The local path a `file:` URL names, its `%20`s decoded.
#[must_use]
pub fn path_of_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // "file://localhost/x" names the same file as "file:///x".
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut raw = rest.bytes();
    while let Some(b) = raw.next() {
        if b == b'%' {
            let hex = [raw.next()?, raw.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    #[cfg(unix)]
    let path = PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&bytes));
    #[cfg(not(unix))]
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(path)
}

/// Reads the disk: call it off the UI thread.
#[must_use]
pub fn classify(path: &Path, depth: usize) -> Found {
    if let Some(main) = gitublo_core::repository_of(path) {
        return Found::Project(main);
    }
    if !gitublo_core::discover(&[path.to_path_buf()], depth).is_empty() {
        let root = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        return Found::Root(root);
    }
    // A folder inside a repository, as `git` itself finds it.
    if let Some(main) = path
        .ancestors()
        .skip(1)
        .find_map(gitublo_core::repository_of)
    {
        return Found::Project(main);
    }
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Found::Nothing(name)
}

/// Adds what the user dropped: each repository on its own, each folder of
/// repositories as a place to search. A repository already shown is selected.
pub fn dropped(ctx: &Ctx, uris: &[String]) {
    let paths: Vec<PathBuf> = uris.iter().filter_map(|u| path_of_uri(u)).collect();
    if paths.is_empty() {
        return;
    }
    let depth = ctx.prefs.with_untracked(|p| p.depth);
    let ctx = ctx.clone();
    spawn(async move {
        let Ok(found) =
            blocking(move || paths.iter().map(|p| classify(p, depth)).collect::<Vec<_>>()).await
        else {
            return;
        };
        let mut roots = Vec::new();
        let mut repos = Vec::new();
        let mut nothing = Vec::new();
        for f in found {
            match f {
                Found::Project(path) => repos.push(path),
                Found::Root(path) => roots.push(path),
                Found::Nothing(name) => nothing.push(name),
            }
        }
        if !nothing.is_empty() {
            ctx.tell(format!("No Git repository in {}", nothing.join(", ")));
        }
        if !roots.is_empty() || !repos.is_empty() {
            crate::folders::add(&ctx, roots, repos);
        }
    });
}

/// Whether the project at `path` is one the user added, and no search root
/// would find it again: the only ones "Remove from Gitublo" applies to.
#[must_use]
pub fn removable(ctx: &Ctx, path: &Path) -> bool {
    ctx.prefs.with_untracked(|p| p.is_added(path)) && !under_root(ctx, path)
}

/// Whether a scan of the search folders finds the repository at `path`.
#[must_use]
pub fn under_root(ctx: &Ctx, path: &Path) -> bool {
    let depth = ctx.prefs.with_untracked(|p| p.depth);
    ctx.roots.with_untracked(|roots| {
        roots.iter().any(|r| {
            let canonical = crate::folders::canonical(&r.path);
            Root::reaches(&canonical, r.depth_or(depth), path)
        })
    })
}

/// Takes an added project off the list and out of the config file.
pub fn remove(ctx: &Ctx, id: &str) {
    let Some(p) = ctx.project(id) else { return };
    ctx.edit_prefs(|prefs| prefs.remove_project(&p.path, id));
    if let Some(loader) = ctx.loader.borrow().as_ref() {
        loader.forget(id);
    }
    batch(|| {
        ctx.projects.update(|ps| ps.retain(|x| x.id != id));
        if ctx.open.with_untracked(|o| o.as_deref() == Some(id)) {
            ctx.open.set(None);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_give_their_paths() {
        assert_eq!(
            path_of_uri("file:///Users/me/My%20code/shop/"),
            Some(PathBuf::from("/Users/me/My code/shop/"))
        );
        assert_eq!(
            path_of_uri("file://localhost/srv/caf%C3%A9"),
            Some(PathBuf::from("/srv/café"))
        );
        assert_eq!(path_of_uri("https://example.com/a"), None);
        assert_eq!(path_of_uri("file:///bad%2"), None);
    }

    #[test]
    fn dropped_folders_are_told_apart() {
        let base = std::env::temp_dir().join(format!("gitublo-drop-{}", std::process::id()));
        let repo = base.join("holder").join("repo");
        let empty = base.join("empty");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        let repo = std::fs::canonicalize(&repo).unwrap();

        assert_eq!(classify(&repo, 3), Found::Project(repo.clone()));
        assert_eq!(
            classify(&repo.join(".git"), 3),
            Found::Project(repo.clone())
        );
        let holder = repo.parent().unwrap().to_path_buf();
        assert_eq!(classify(&holder, 3), Found::Root(holder.clone()));
        assert_eq!(classify(&holder, 0), Found::Nothing("holder".into()));
        let inside = repo.join("src").join("ui");
        std::fs::create_dir_all(&inside).unwrap();
        assert_eq!(classify(&inside, 3), Found::Project(repo.clone()));
        assert_eq!(classify(&empty, 3), Found::Nothing("empty".into()));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
