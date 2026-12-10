//! The folders and single repositories Gitublo watches: adding and removing
//! them while the app runs. A removal drops projects at once, and an addition
//! loads only what it adds: neither scans everything again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gitublo_core::Project;
use nsh_core::prelude::*;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::Ctx;
use crate::data::{self, Root, ScanOptions};

/// Work that outlives the view that asked for it, run by the root's task.
pub enum Job {
    /// Watch these folders and these repositories, and load what they hold.
    Add {
        roots: Vec<PathBuf>,
        repos: Vec<PathBuf>,
    },
    /// Load these repositories, found by a deeper search of a folder.
    Load(Vec<PathBuf>),
}

/// Runs the jobs one after the other, for as long as the app runs.
pub fn run_jobs(ctx: &Ctx, mut rx: UnboundedReceiver<Job>) {
    let ctx = ctx.clone();
    spawn(async move {
        while let Some(job) = rx.recv().await {
            match job {
                Job::Add { roots, repos } => add_now(&ctx, roots, repos).await,
                Job::Load(paths) => {
                    load(&ctx, paths, false).await;
                }
            }
        }
    });
}

/// Watches `roots` as folders and `repos` one by one, from now on.
pub fn add(ctx: &Ctx, roots: Vec<PathBuf>, repos: Vec<PathBuf>) {
    let _ = ctx.jobs.send(Job::Add { roots, repos });
}

async fn add_now(ctx: &Ctx, roots: Vec<PathBuf>, repos: Vec<PathBuf>) {
    let known: Vec<PathBuf> = ctx
        .roots
        .with_untracked(|rs| rs.iter().map(|r| canonical(&r.path)).collect());
    let mut fresh_roots = Vec::new();
    for root in roots {
        let root = canonical(&root);
        if known.contains(&root) || fresh_roots.contains(&root) {
            let name = root.file_name().unwrap_or(root.as_os_str());
            ctx.tell(format!(
                "Gitublo already searches {}",
                name.to_string_lossy()
            ));
        } else {
            fresh_roots.push(root);
        }
    }
    let mut show = None;
    let mut fresh_repos = Vec::new();
    let scanning = !ctx.progress.with_untracked(|p| p.done);
    for repo in repos {
        let repo = canonical(&repo);
        let id = repo.to_string_lossy().into_owned();
        if ctx.project(&id).is_some() {
            show = Some(id);
        } else if scanning && crate::adding::under_root(ctx, &repo) {
            // The running scan will list it: open it then, without adding it.
            *ctx.start_on.borrow_mut() = Some(id);
        } else if !fresh_repos.contains(&repo) {
            fresh_repos.push(repo);
        }
    }
    if !fresh_repos.is_empty() {
        ctx.edit_prefs(|prefs| fresh_repos.iter().for_each(|r| prefs.add_project(r)));
    }
    if !fresh_roots.is_empty() {
        let mut all = ctx.roots.get_untracked();
        all.extend(fresh_roots.iter().cloned().map(Root::new));
        ctx.save_roots(all);
    }
    if let Some(id) = show {
        ctx.open.set(Some(id));
    }
    if fresh_roots.is_empty() && fresh_repos.is_empty() {
        return;
    }
    // Nothing runs yet on a first run: the full scan loads it all.
    if ctx.loader.borrow().is_none() {
        ctx.rescan();
        return;
    }
    let depth = ctx.prefs.with_untracked(|p| p.depth);
    let found = blocking(move || {
        let roots: Vec<Root> = fresh_roots.into_iter().map(Root::new).collect();
        let mut paths = data::discover(&roots, depth);
        paths.extend(fresh_repos.iter().cloned());
        (paths, fresh_repos)
    })
    .await;
    if let Ok((paths, single)) = found {
        let open_single = !single.is_empty();
        load(ctx, paths, open_single).await;
    }
}

/// Loads the projects at `paths` that are not on the list yet, off the UI
/// thread, and shows them. `open_last` opens the last one loaded.
async fn load(ctx: &Ctx, paths: Vec<PathBuf>, open_last: bool) {
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| ctx.project(&p.to_string_lossy()).is_none())
        .collect();
    if paths.is_empty() {
        return;
    }
    let options = ctx.prefs.with_untracked(ScanOptions::of);
    let Ok(loaded) =
        blocking(move || par_map(&paths, |p| (p.clone(), data::load(p, &options.hosts)))).await
    else {
        return;
    };
    let named = ctx.roots.with_untracked(|rs| data::named_roots(rs));
    let mut last = None;
    for (path, result) in loaded {
        match result {
            Ok(mut p) => {
                // A scan may have brought it meanwhile.
                if ctx.project(&p.id).is_some() {
                    continue;
                }
                if let Some(root) = data::root_name(&named, &p.path) {
                    p.root = root;
                }
                if let Some(loader) = ctx.loader.borrow().as_ref() {
                    loader.add(p.clone());
                }
                ctx.index_commits(&p);
                last = Some(p.id.clone());
                ctx.projects.update(|ps| ps.push(p));
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                let name = path.file_name().unwrap_or(path.as_os_str());
                ctx.tell(format!("Cannot read {}", name.to_string_lossy()));
            }
        }
    }
    if open_last && let Some(id) = last {
        ctx.open.set(Some(id));
    }
}

/// Stops watching the folder at `path`: its projects leave the list at once,
/// unless another folder or the list of single repositories keeps them.
pub fn remove_root(ctx: &Ctx, path: &Path) {
    let mut all = ctx.roots.get_untracked();
    all.retain(|r| r.path != path);
    ctx.save_roots(all);
    prune(ctx);
}

/// Stops watching the single repository at `path`. A folder that holds it
/// keeps it on the list.
pub fn remove_repo(ctx: &Ctx, path: &Path) {
    let id = canonical(path).to_string_lossy().into_owned();
    ctx.edit_prefs(|prefs| prefs.remove_project(path, &id));
    prune(ctx);
}

/// Searches the folder at `path` `depth` folders down from now on.
pub fn set_depth(ctx: &Ctx, path: &Path, depth: usize) {
    let mut all = ctx.roots.get_untracked();
    let Some(root) = all.iter_mut().find(|r| r.path == path) else {
        return;
    };
    root.depth = Some(depth);
    let deeper = Root {
        path: root.path.clone(),
        depth: Some(depth),
    };
    ctx.save_roots(all);
    prune(ctx);
    if ctx.loader.borrow().is_none() {
        return;
    }
    let jobs = ctx.jobs.clone();
    let default = ctx.prefs.with_untracked(|p| p.depth);
    // A deeper search may find more: only those load.
    std::thread::spawn(move || {
        let found = data::discover(&[deeper], default);
        let _ = jobs.send(Job::Load(found));
    });
}

/// Takes off the list the projects no folder reaches and the user did not
/// add one by one.
fn prune(ctx: &Ctx) {
    let default = ctx.prefs.with_untracked(|p| p.depth);
    let reach: Vec<(PathBuf, usize)> = ctx.roots.with_untracked(|rs| {
        rs.iter()
            .map(|r| (canonical(&r.path), r.depth_or(default)))
            .collect()
    });
    let gone: Vec<String> = ctx.projects.with_untracked(|ps| {
        ctx.prefs.with_untracked(|prefs| {
            ps.iter()
                .filter(|p| {
                    !prefs.is_added(&p.path)
                        && !reach.iter().any(|(r, d)| Root::reaches(r, *d, &p.path))
                })
                .map(|p| p.id.clone())
                .collect()
        })
    });
    if gone.is_empty() {
        return;
    }
    if let Some(loader) = ctx.loader.borrow().as_ref() {
        for id in &gone {
            loader.forget(id);
        }
    }
    for id in &gone {
        ctx.drop_from_index(id);
    }
    batch(|| {
        ctx.projects
            .update(|ps| ps.retain(|p| !gone.contains(&p.id)));
        if ctx
            .open
            .with_untracked(|o| o.as_ref().is_some_and(|id| gone.contains(id)))
        {
            ctx.open.set(None);
        }
    });
}

/// How many of the loaded projects the folder `root` shows.
#[must_use]
pub fn count_under(root: &Root, default_depth: usize, projects: &[Project]) -> usize {
    let r = canonical(&root.path);
    let depth = root.depth_or(default_depth);
    projects
        .iter()
        .filter(|p| Root::reaches(&r, depth, &p.path))
        .count()
}

pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Runs `f` on every item with one thread per CPU. Keeps the input order.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .min(items.len().max(1));
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        done.push((i, f(item)));
                    }
                    done
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}
