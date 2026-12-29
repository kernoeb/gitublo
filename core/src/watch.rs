use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::{Error, Project};

/// Default quiet time before a change is reported.
pub const DEBOUNCE: Duration = Duration::from_millis(300);

/// A repository that keeps changing is still reported at least this often.
const MAX_WAIT: Duration = Duration::from_secs(2);

/// Changes in these folders do not matter to Git status: dependencies, build output, IDE state.
const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".gradle",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    "__pycache__",
    ".venv",
    ".idea",
];

/// Build output folders that some projects commit: ignored only when git ignores them.
const BUILD_DIRS: &[&str] = &["build", "dist"];

/// Above this many roots, macOS watches parent folders instead: `FSEvents` allows
/// only about 21 roots per process with the default open-file limit.
#[cfg(target_os = "macos")]
const MAX_ROOTS: usize = 16;

type Targets = Arc<Mutex<Vec<(PathBuf, String)>>>;

/// What to do with an event under a folder.
#[derive(Debug, PartialEq)]
enum Skip {
    No,
    Yes,
    /// Skip it when git ignores this folder, relative to the watched root.
    IfGitIgnores(PathBuf),
}

/// Whether git ignores a build folder, asked once per folder: one `git check-ignore`
/// costs a few milliseconds, and events come in bursts.
#[derive(Default)]
struct GitIgnored(Mutex<HashMap<PathBuf, bool>>);

impl GitIgnored {
    fn skip(&self, root: &Path, path: &Path) -> bool {
        match skip(path.strip_prefix(root).unwrap_or(path)) {
            Skip::No => false,
            Skip::Yes => true,
            Skip::IfGitIgnores(dir) => {
                let full = root.join(&dir);
                let mut known = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *known.entry(full).or_insert_with(|| git_ignores(root, &dir))
            }
        }
    }

    fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

/// `git check-ignore` exits with 0 when the path is ignored. It only reads.
/// The final slash marks a folder, which a `build/` pattern needs to match.
fn git_ignores(root: &Path, rel: &Path) -> bool {
    let rel = format!("{}/", rel.to_string_lossy());
    crate::git::run(root, &["check-ignore", "-q", "--", &rel]).is_ok()
}

enum Msg {
    Changed(String),
    All,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    NewDir(PathBuf),
    Stop,
}

/// Watches repositories and their worktrees, and reports which repository changed.
///
/// Uses `FSEvents` on macOS and inotify on Linux, so it works with the window in the
/// background. Events are debounced: you get one id per burst of changes. Events in
/// `.git/objects` and in dependency or build folders are ignored.
pub struct Watcher {
    backend: Arc<Mutex<RecommendedWatcher>>,
    targets: Targets,
    git_ignored: Arc<GitIgnored>,
    watched: HashSet<PathBuf>,
    tx: Sender<Msg>,
}

impl Watcher {
    /// Starts a watcher that calls `on_change(project_id)` on its own thread.
    ///
    /// # Errors
    ///
    /// When the system watcher or its thread cannot start.
    pub fn new(
        debounce: Duration,
        on_change: impl Fn(String) + Send + 'static,
    ) -> Result<Watcher, Error> {
        let targets: Targets = Arc::default();
        let git_ignored: Arc<GitIgnored> = Arc::default();
        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        let event_targets = targets.clone();
        let event_ignored = git_ignored.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if event.need_rescan() {
                let _ = event_tx.send(Msg::All);
                return;
            }
            let targets = event_targets
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for path in &event.paths {
                let Some((root, id)) = owner(&targets, path) else {
                    // A parent folder moved or deleted takes its repositories along.
                    for (_, id) in targets
                        .iter()
                        .filter(|(root, _)| root.starts_with(path) && !root.exists())
                    {
                        let _ = event_tx.send(Msg::Changed(id.clone()));
                    }
                    continue;
                };
                if event_ignored.skip(root, path) {
                    continue;
                }
                if matches!(
                    event.kind,
                    EventKind::Create(notify::event::CreateKind::Folder)
                ) {
                    let _ = event_tx.send(Msg::NewDir(path.clone()));
                }
                let _ = event_tx.send(Msg::Changed(id.clone()));
            }
        })
        .map_err(|e| Error::Watch(e.to_string()))?;
        let watcher = Arc::new(Mutex::new(watcher));
        let thread_watcher = watcher.clone();
        let thread_targets = targets.clone();
        let thread_ignored = git_ignored.clone();
        std::thread::Builder::new()
            .name("gitublo-watch".into())
            .spawn(move || {
                debounce_loop(
                    &rx,
                    debounce,
                    &thread_targets,
                    &thread_watcher,
                    &thread_ignored,
                    on_change,
                );
            })
            .map_err(|e| Error::Watch(e.to_string()))?;
        Ok(Watcher {
            backend: watcher,
            targets,
            git_ignored,
            watched: HashSet::new(),
            tx,
        })
    }

    /// Starts a watcher that sends changed project ids on a channel.
    ///
    /// # Errors
    ///
    /// As [`Watcher::new`].
    pub fn channel(debounce: Duration) -> Result<(Watcher, Receiver<String>), Error> {
        let (tx, rx) = mpsc::channel();
        let w = Watcher::new(debounce, move |id| {
            let _ = tx.send(id);
        })?;
        Ok((w, rx))
    }

    /// Watches these projects and their worktrees, and stops watching any other.
    /// Events carry `Project::id`.
    ///
    /// # Errors
    ///
    /// As [`Watcher::set_targets`].
    pub fn set_projects(&mut self, projects: &[Project]) -> Result<(), Error> {
        let targets: Vec<(String, Vec<PathBuf>)> = projects
            .iter()
            .map(|p| {
                let mut paths = vec![p.path.clone()];
                paths.extend(
                    p.worktrees
                        .iter()
                        .filter(|w| !w.is_main)
                        .map(|w| w.path.clone()),
                );
                (p.id.clone(), paths)
            })
            .collect();
        self.set_targets(&targets)
    }

    /// Watches each `(id, folders)` pair, and stops watching any other folder.
    /// A change under one of the folders reports its id.
    ///
    /// # Errors
    ///
    /// When the system watcher refuses a folder.
    pub fn set_targets(&mut self, targets: &[(String, Vec<PathBuf>)]) -> Result<(), Error> {
        let mut list: Vec<(PathBuf, String)> = targets
            .iter()
            .flat_map(|(id, paths)| {
                paths
                    .iter()
                    .filter_map(move |p| Some((std::fs::canonicalize(p).ok()?, id.clone())))
            })
            .collect();
        // Longest first, so a worktree nested inside its repository wins.
        list.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
        let paths: Vec<PathBuf> = list.iter().map(|(p, _)| p.clone()).collect();
        // A `.gitignore` may have changed since the last answers.
        self.git_ignored.clear();
        *self
            .targets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = list;

        let wanted = watch_roots(&paths, &self.git_ignored);
        let mut w = self
            .backend
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for old in self.watched.difference(&wanted) {
            let _ = w.unwatch(old);
        }
        let mut first_error = None;
        let mut failed = Vec::new();
        for new in wanted.difference(&self.watched) {
            if let Err(e) = w.watch(new, mode()) {
                first_error.get_or_insert(Error::Watch(format!("{}: {e}", new.display())));
                failed.push(new.clone());
            }
        }
        self.watched = wanted;
        // Not recorded as watched, so the next call tries them again.
        for f in &failed {
            self.watched.remove(f);
        }
        first_error.map_or(Ok(()), Err)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

fn owner<'a>(targets: &'a [(PathBuf, String)], path: &Path) -> Option<&'a (PathBuf, String)> {
    targets.iter().find(|(root, _)| path.starts_with(root))
}

fn skip(rel: &Path) -> Skip {
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    if parts.last() == Some(&".DS_Store") {
        return Skip::Yes;
    }
    if let Some(i) = parts.iter().position(|p| *p == ".git") {
        let inside = &parts[i + 1..];
        let skipped = matches!(inside.first(), Some(&"objects" | &"lfs"))
            || inside
                .first()
                .is_some_and(|p| p.starts_with("fsmonitor--daemon"));
        return if skipped { Skip::Yes } else { Skip::No };
    }
    if parts.iter().any(|p| IGNORED_DIRS.contains(p)) {
        return Skip::Yes;
    }
    match parts.iter().position(|p| BUILD_DIRS.contains(p)) {
        Some(i) => Skip::IfGitIgnores(parts[..=i].iter().collect()),
        None => Skip::No,
    }
}

#[cfg(not(target_os = "linux"))]
fn mode() -> RecursiveMode {
    RecursiveMode::Recursive
}

/// inotify watches one folder at a time, so Linux adds a watch per folder itself and
/// skips ignored folders. A recursive watch would enter every `node_modules`.
#[cfg(target_os = "linux")]
fn mode() -> RecursiveMode {
    RecursiveMode::NonRecursive
}

fn collapse(mut paths: Vec<PathBuf>) -> HashSet<PathBuf> {
    paths.sort();
    paths.dedup();
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !out.iter().any(|o| p.starts_with(o)) {
            out.push(p);
        }
    }
    out.into_iter().collect()
}

#[cfg(target_os = "macos")]
fn watch_roots(paths: &[PathBuf], _: &GitIgnored) -> HashSet<PathBuf> {
    let roots = collapse(paths.to_vec());
    if roots.len() <= MAX_ROOTS {
        return roots;
    }
    collapse(
        roots
            .iter()
            .map(|p| p.parent().unwrap_or(p).to_path_buf())
            .collect(),
    )
}

#[cfg(all(not(target_os = "macos"), not(target_os = "linux")))]
fn watch_roots(paths: &[PathBuf], _: &GitIgnored) -> HashSet<PathBuf> {
    collapse(paths.to_vec())
}

#[cfg(target_os = "linux")]
fn watch_roots(paths: &[PathBuf], git_ignored: &GitIgnored) -> HashSet<PathBuf> {
    let mut dirs = HashSet::new();
    for root in collapse(paths.to_vec()) {
        walk_dirs(&root, &root, git_ignored, &mut dirs);
    }
    dirs
}

#[cfg(target_os = "linux")]
fn walk_dirs(root: &Path, dir: &Path, git_ignored: &GitIgnored, out: &mut HashSet<PathBuf>) {
    if git_ignored.skip(root, dir) || !out.insert(dir.to_path_buf()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk_dirs(root, &e.path(), git_ignored, out);
        }
    }
}

fn debounce_loop(
    rx: &Receiver<Msg>,
    debounce: Duration,
    targets: &Targets,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] watcher: &Mutex<
        RecommendedWatcher,
    >,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] git_ignored: &GitIgnored,
    on_change: impl Fn(String),
) {
    // id -> (first event, last event) of the current burst.
    let mut pending: HashMap<String, (Instant, Instant)> = HashMap::new();
    loop {
        let now = Instant::now();
        let wait = pending
            .values()
            .map(|(first, last)| {
                (*last + debounce)
                    .min(*first + MAX_WAIT)
                    .saturating_duration_since(now)
            })
            .min()
            .unwrap_or(Duration::from_secs(3600));
        let mut mark = |id: String| {
            let now = Instant::now();
            pending
                .entry(id)
                .and_modify(|(_, last)| *last = now)
                .or_insert((now, now));
        };
        match rx.recv_timeout(wait) {
            Ok(Msg::Changed(id)) => mark(id),
            Ok(Msg::All) => {
                let ids: HashSet<String> = targets
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .map(|(_, id)| id.clone())
                    .collect();
                ids.into_iter().for_each(mark);
            }
            #[cfg(target_os = "linux")]
            Ok(Msg::NewDir(dir)) => {
                let root = owner(
                    &targets
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                    &dir,
                )
                .map(|(r, _)| r.clone());
                if let Some(root) = root {
                    let mut dirs = HashSet::new();
                    walk_dirs(&root, &dir, git_ignored, &mut dirs);
                    let mut w = watcher
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for d in dirs {
                        let _ = w.watch(&d, RecursiveMode::NonRecursive);
                    }
                }
            }
            #[cfg(not(target_os = "linux"))]
            Ok(Msg::NewDir(_)) => {}
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        let due: Vec<String> = pending
            .iter()
            .filter(|(_, (first, last))| now >= *last + debounce || now >= *first + MAX_WAIT)
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            pending.remove(&id);
            on_change(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_rules() {
        let yes = |p: &str| skip(Path::new(p)) == Skip::Yes;
        assert!(yes(".git/objects/ab/cdef"));
        assert!(!yes(".git/index"));
        assert!(!yes(".git/refs/heads/main"));
        assert!(yes("web/node_modules/x/index.js"));
        assert!(yes("target/debug/app"));
        assert_eq!(skip(Path::new("src/main.rs")), Skip::No);
        assert!(yes("src/.DS_Store"));
        assert_eq!(
            skip(Path::new("web/dist/assets/app.js")),
            Skip::IfGitIgnores(PathBuf::from("web/dist"))
        );
    }

    #[test]
    fn build_folders_follow_gitignore() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(ok.success());
        std::fs::write(root.join(".gitignore"), "build/\n").unwrap();
        let g = GitIgnored::default();
        assert!(g.skip(&root, &root.join("build/out.js")));
        assert!(!g.skip(&root, &root.join("dist/site.css")));
        assert!(!g.skip(&root, &root.join("src/main.rs")));
    }
}
