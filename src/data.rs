//! Where the views get their data: the scan, the watcher, a project's details
//! and the prefs. Everything here that reads Git blocks: the views call it from
//! `blocking` tasks or get it from the loader thread.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use gitublo_core::{BigFile, ChangedFile, Commit, DEBOUNCE, Hosts, MergeRequest, Project, Watcher};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// How many folders down the search goes when the config does not say.
pub const DEPTH: usize = 3;
pub const COMMIT_LIMIT: usize = 200;
/// Above this size a file or a diff is shown as plain lines, not in the `DiffView`.
pub const BIG: u64 = 5 * 1024 * 1024;

/// `HOME`, or `USERPROFILE` on Windows, where `HOME` is usually not set.
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The folders to scan: `GITUBLO_ROOTS` (a `:` list) when set, else the config's.
/// Empty until the user chooses some.
#[must_use]
pub fn roots(prefs: &Prefs) -> Vec<PathBuf> {
    if let Some(list) = std::env::var_os("GITUBLO_ROOTS") {
        return std::env::split_paths(&list)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
    }
    prefs.roots.iter().map(|r| expand_home(r)).collect()
}

/// "~/code" in a hand-written config means the home folder's "code".
fn expand_home(path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// What the loader needs besides the roots.
#[derive(Clone)]
pub struct ScanOptions {
    pub depth: usize,
    pub hosts: Hosts,
}

impl ScanOptions {
    #[must_use]
    pub fn of(prefs: &Prefs) -> ScanOptions {
        ScanOptions {
            depth: prefs.depth,
            hosts: Hosts {
                gitlab: prefs.gitlab_hosts.clone(),
                github: prefs.github_hosts.clone(),
            },
        }
    }
}

/// What the loader thread tells the UI.
pub enum Event {
    /// The full scan ended: every repository found, in one list.
    Scanned(Vec<Project>),
    /// A project changed on disk and was read again.
    Changed(Box<Project>),
    /// This project's folder is gone, or is no longer a repository.
    Removed(String),
    /// The user added this project while the loader ran: it is watched now.
    Added(Box<Project>),
}

/// What the loader thread hears: the watcher's changes, and the user's edits
/// of the project list.
enum Msg {
    Changed(String),
    Add(Box<Project>),
    Forget(String),
}

/// Tells a running loader that the user added or removed a project, so it
/// watches it or stops. Messages sent during the scan wait for its end.
#[derive(Clone)]
pub struct Loader(std::sync::mpsc::Sender<Msg>);

impl Loader {
    pub fn add(&self, p: Project) {
        let _ = self.0.send(Msg::Add(Box::new(p)));
    }

    pub fn forget(&self, id: &str) {
        let _ = self.0.send(Msg::Forget(id.to_owned()));
    }
}

/// Starts the loader thread: discovery under `roots`, the `extra` projects
/// the user added one by one, a parallel load sent as one list, then the
/// watcher, which reloads a project when it changes.
/// Drop the receiver to stop it.
#[must_use]
pub fn start(
    roots: Vec<PathBuf>,
    extra: Vec<PathBuf>,
    options: ScanOptions,
    store: Arc<CacheStore>,
) -> (UnboundedReceiver<Event>, Loader) {
    let (tx, rx) = unbounded_channel();
    let (msg_tx, msg_rx) = std::sync::mpsc::channel();
    let loader = Loader(msg_tx.clone());
    let spawned = std::thread::Builder::new()
        .name("gitublo-loader".into())
        .spawn(move || run_loader(&roots, &extra, &options, &store, &tx, (msg_tx, msg_rx)));
    if let Err(e) = spawned {
        log::error!("cannot start the loader thread: {e}");
    }
    (rx, loader)
}

type Mailbox = (std::sync::mpsc::Sender<Msg>, std::sync::mpsc::Receiver<Msg>);

fn run_loader(
    roots: &[PathBuf],
    extra: &[PathBuf],
    options: &ScanOptions,
    store: &CacheStore,
    tx: &UnboundedSender<Event>,
    mailbox: Mailbox,
) {
    let named: Vec<(PathBuf, String)> = roots
        .iter()
        .map(|r| {
            let name = r
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()), name)
        })
        .collect();
    let root_of = |p: &Path| {
        named
            .iter()
            .filter(|(r, _)| p.starts_with(r))
            .max_by_key(|(r, _)| r.as_os_str().len())
            .map(|(_, n)| n.clone())
    };
    let mut paths = gitublo_core::discover(roots, options.depth);
    paths.extend(
        extra
            .iter()
            .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())),
    );
    paths.sort();
    paths.dedup();

    // As many workers as CPUs: one per project would start hundreds of git processes at once.
    let workers = std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .min(paths.len().max(1));
    let next = AtomicUsize::new(0);
    let projects: HashMap<String, Project> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                        match load(path, &options.hosts) {
                            Ok(mut p) => {
                                if let Some(root) = root_of(&p.path) {
                                    p.root = root;
                                }
                                done.push(p);
                            }
                            Err(e) => log::warn!("{}: {e}", path.display()),
                        }
                    }
                    done
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .map(|p| (p.id.clone(), p))
            .collect()
    });
    // By path, so the list keeps the same order from one launch to the next.
    let mut all: Vec<Project> = projects.values().cloned().collect();
    all.sort_by(|a, b| a.path.cmp(&b.path));
    store.save_projects(&all);
    if tx.send(Event::Scanned(all.clone())).is_err() {
        return;
    }
    release_free_memory();
    watch(options, store, tx, projects, &all, mailbox);
}

/// Reloads a project each time the watcher says it changed, and sends it.
fn watch(
    options: &ScanOptions,
    store: &CacheStore,
    tx: &UnboundedSender<Event>,
    mut projects: HashMap<String, Project>,
    all: &[Project],
    (msg_tx, msg_rx): Mailbox,
) {
    let mut watcher = match Watcher::new(DEBOUNCE, move |id| {
        let _ = msg_tx.send(Msg::Changed(id));
    }) {
        Ok(w) => w,
        Err(e) => {
            log::error!("cannot watch: {e}");
            return;
        }
    };
    if let Err(e) = watcher.set_projects(all) {
        log::warn!("watch: {e}");
    }
    // Ends when the UI drops its receiver: it does so when the folders change.
    loop {
        let msg = match msg_rx.recv_timeout(std::time::Duration::from_secs(1)) {
            Ok(msg) => msg,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !tx.is_closed() => continue,
            Err(_) => break,
        };
        let id = match msg {
            Msg::Changed(id) => id,
            Msg::Add(p) => {
                projects.insert(p.id.clone(), (*p).clone());
                if tx.send(Event::Added(p)).is_err() {
                    break;
                }
                save_and_watch(store, &mut watcher, &projects);
                continue;
            }
            Msg::Forget(id) => {
                projects.remove(&id);
                save_and_watch(store, &mut watcher, &projects);
                continue;
            }
        };
        let Some(old) = projects.get(&id) else {
            continue;
        };
        let (event, worktrees_moved) = match load(&old.path, &options.hosts) {
            Ok(mut p) => {
                p.root.clone_from(&old.root);
                let moved = worktree_paths(&p) != worktree_paths(old);
                projects.insert(id, p.clone());
                (Event::Changed(Box::new(p)), moved)
            }
            Err(_) if !old.path.join(".git").is_dir() => {
                projects.remove(&id);
                (Event::Removed(id), true)
            }
            Err(e) => {
                log::warn!("{}: {e}", old.path.display());
                continue;
            }
        };
        if tx.send(event).is_err() {
            break;
        }
        let mut all: Vec<Project> = projects.values().cloned().collect();
        all.sort_by(|a, b| a.path.cmp(&b.path));
        store.save_projects(&all);
        if worktrees_moved && let Err(e) = watcher.set_projects(&all) {
            log::warn!("watch: {e}");
        }
    }
}

fn save_and_watch(store: &CacheStore, watcher: &mut Watcher, projects: &HashMap<String, Project>) {
    let mut all: Vec<Project> = projects.values().cloned().collect();
    all.sort_by(|a, b| a.path.cmp(&b.path));
    store.save_projects(&all);
    if let Err(e) = watcher.set_projects(&all) {
        log::warn!("watch: {e}");
    }
}

/// Puts the scan's result into the list on screen. A known project keeps its
/// place, a new one goes at the end, a gone one leaves. Returns false when
/// nothing changed, so the caller can skip the update.
pub fn merge(list: &mut Vec<Project>, scanned: Vec<Project>) -> bool {
    let mut fresh: HashMap<String, Project> =
        scanned.iter().map(|p| (p.id.clone(), p.clone())).collect();
    let before = list.len();
    let mut changed = false;
    list.retain_mut(|old| match fresh.remove(&old.id) {
        Some(p) => {
            if *old != p {
                *old = p;
                changed = true;
            }
            true
        }
        None => false,
    });
    changed |= list.len() != before;
    for p in scanned {
        if let Some(p) = fresh.remove(&p.id) {
            list.push(p);
            changed = true;
        }
    }
    changed
}

/// Bump it when `Project` or `MergeRequest` changes shape: an old cache is then ignored.
const CACHE_VERSION: u32 = 2;

/// Open merge requests by project id.
pub type MergeRequests = HashMap<String, Vec<MergeRequest>>;

/// The last list of projects and their merge requests, shown at launch while
/// the scan runs again.
#[derive(Deserialize)]
struct Cache {
    /// The scan roots it was made for: other roots ignore it.
    roots: Vec<PathBuf>,
    projects: Vec<Project>,
    #[serde(default)]
    merge_requests: MergeRequests,
}

#[must_use]
pub fn cache_path() -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home().join("Library").join("Caches")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".cache"))
    };
    base.join("gitublo").join("projects.json")
}

/// What the cache holds for these roots. None when there is no cache, or it
/// is from another version, other roots, or cannot be read.
#[must_use]
pub fn load_cache(roots: &[PathBuf]) -> Option<(Vec<Project>, MergeRequests)> {
    let path = cache_path();
    let bytes = std::fs::read(&path).ok()?;
    parse_cache(&bytes, roots).unwrap_or_else(|e| {
        log::warn!("{}: {e}", path.display());
        None
    })
}

fn parse_cache(
    bytes: &[u8],
    roots: &[PathBuf],
) -> serde_json::Result<Option<(Vec<Project>, MergeRequests)>> {
    // The version first: a cache of another version may not parse as `Cache`.
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    if serde_json::from_slice::<Version>(bytes)?.version != CACHE_VERSION {
        return Ok(None);
    }
    let c: Cache = serde_json::from_slice(bytes)?;
    Ok((c.roots == roots).then_some((c.projects, c.merge_requests)))
}

/// Writes the cache. The loader thread gives the projects and the forge thread
/// the merge requests, each at its own pace; the store keeps the other half.
pub struct CacheStore {
    roots: Vec<PathBuf>,
    /// Projects already as JSON: smaller than a copy of the list.
    state: Mutex<(String, MergeRequests)>,
}

impl CacheStore {
    #[must_use]
    pub fn new(roots: Vec<PathBuf>, merge_requests: MergeRequests) -> CacheStore {
        CacheStore {
            roots,
            state: Mutex::new(("[]".to_owned(), merge_requests)),
        }
    }

    fn save_projects(&self, projects: &[Project]) {
        let Ok(json) = serde_json::to_string(projects) else {
            return;
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = json;
        self.write(&state);
    }

    /// Replaces the merge requests of the projects in `fetched`.
    pub fn save_merge_requests(&self, fetched: &[(String, Vec<MergeRequest>)]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for (id, list) in fetched {
            state.1.insert(id.clone(), list.clone());
        }
        // Projects are still unknown until the scan's end: a write now would lose them.
        if state.0 != "[]" {
            self.write(&state);
        }
    }

    fn text(
        &self,
        (projects, merge_requests): &(String, MergeRequests),
    ) -> serde_json::Result<String> {
        Ok(format!(
            r#"{{"version":{CACHE_VERSION},"roots":{},"projects":{projects},"merge_requests":{}}}"#,
            serde_json::to_string(&self.roots)?,
            serde_json::to_string(merge_requests)?,
        ))
    }

    /// Called with the lock held, so two writes never mix.
    fn write(&self, state: &(String, MergeRequests)) {
        let path = cache_path();
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, self.text(state)?)?;
            std::fs::rename(&tmp, &path)
        };
        if let Err(e) = write() {
            log::warn!("{}: {e}", path.display());
        }
    }
}

/// The scan's git reads leave tens of MB of freed pages that the allocator
/// keeps dirty; give them back to the system.
fn release_free_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means every zone, and a goal of 0 means as much as possible.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's malloc_trim only returns free heap pages to the system.
        unsafe { malloc_trim(0) };
    }
}

/// Loads one project. A panic is caught, so it costs this project only.
///
/// # Errors
///
/// When `path` is not a repository, or git cannot read it.
pub fn load(path: &Path, hosts: &Hosts) -> Result<Project, String> {
    std::panic::catch_unwind(|| gitublo_core::load_project_with(path, hosts))
        .map_err(|_| "loading the project panicked".to_owned())?
        .map_err(|e| e.to_string())
}

fn worktree_paths(p: &Project) -> Vec<&Path> {
    p.worktrees.iter().map(|w| w.path.as_path()).collect()
}

/// A diff to show: small enough for the `DiffView`, or plain lines of a big text.
#[derive(Clone)]
pub enum Diff {
    Patch(Arc<str>),
    Big(Arc<Big>),
    /// A big binary file: only its size in bytes is worth showing.
    Binary(u64),
    Failed(String),
}

/// A big file or diff, read a few lines at a time, its lines already counted.
pub struct Big {
    pub file: BigFile,
    pub what: String,
    pub size: u64,
    pub lines: usize,
}

impl Diff {
    fn of(text: String, what: &str) -> Diff {
        if (text.len() as u64) <= BIG {
            return Diff::Patch(text.into());
        }
        match big_text(&text, what) {
            Ok(big) => Diff::Big(Arc::new(big)),
            Err(e) => Diff::Failed(e),
        }
    }
}

/// Writes `text` to a temporary file and opens it, so the string can go.
/// The file is removed at once: on Unix the open handle keeps it readable.
fn big_text(text: &str, what: &str) -> Result<Big, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "gitublo-{}-{}.patch",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // A new file only, readable by this user alone: the temporary folder may be shared.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        .map_err(|e| e.to_string())?;
    let file = BigFile::open(&path);
    let _ = std::fs::remove_file(&path);
    let file = file.map_err(|e| e.to_string())?;
    let lines = file.line_count();
    Ok(Big {
        size: file.len(),
        file,
        what: what.to_owned(),
        lines,
    })
}

/// A file too big for the `DiffView`: its current content, as lines.
#[must_use]
pub fn big_file(path: &Path, what: &str) -> Diff {
    match BigFile::open(path) {
        Ok(file) if file.is_binary() => Diff::Binary(file.len()),
        Ok(file) => {
            let lines = file.line_count();
            Diff::Big(Arc::new(Big {
                size: file.len(),
                file,
                what: what.to_owned(),
                lines,
            }))
        }
        Err(e) => Diff::Failed(e.to_string()),
    }
}

/// The changed files of a worktree and their diff.
#[derive(Clone)]
pub struct Changes {
    pub files: Vec<ChangedFile>,
    pub diff: Diff,
}

/// The worktree's changed files and its diff against HEAD.
///
/// # Errors
///
/// When git cannot list the changed files.
pub fn load_changes(worktree: &Path) -> Result<Changes, String> {
    let files = gitublo_core::changed_files(worktree).map_err(|e| e.to_string())?;
    let diff = match gitublo_core::working_diff(worktree) {
        Ok(text) => Diff::of(text, "Working tree diff"),
        Err(e) => Diff::Failed(e.to_string()),
    };
    Ok(Changes { files, diff })
}

/// The latest commits of `branch`, or of HEAD.
///
/// # Errors
///
/// When git cannot read the history.
pub fn load_commits(worktree: &Path, branch: Option<&str>) -> Result<Vec<Commit>, String> {
    // The full name: a tag with the branch's name would win over a bare one.
    let rev = branch.map(|b| format!("refs/heads/{b}"));
    gitublo_core::commits(worktree, rev.as_deref(), COMMIT_LIMIT).map_err(|e| e.to_string())
}

#[must_use]
pub fn load_commit_diff(worktree: &Path, sha: &str) -> Diff {
    match gitublo_core::commit_diff(worktree, sha) {
        Ok(text) => Diff::of(text, "Commit diff"),
        Err(e) => Diff::Failed(e.to_string()),
    }
}

/// The config file, `~/.config/gitublo/config.json`: where to search, and the
/// user's own grouping of projects. Projects are named by `Project::id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Folders to search for repositories. Empty until the user chooses some.
    pub roots: Vec<PathBuf>,
    /// Repositories the user added one by one, wherever they are.
    pub projects: Vec<PathBuf>,
    /// How many folders down the search goes.
    pub depth: usize,
    /// Self-hosted GitLab servers, by host name.
    pub gitlab_hosts: Vec<String>,
    /// GitHub Enterprise servers, by host name.
    pub github_hosts: Vec<String>,
    pub favourites: Vec<String>,
    /// Categories the user made. Search roots are categories too.
    pub categories: Vec<String>,
    /// Project id to category, when it is not the search root.
    pub assignments: BTreeMap<String, String>,
    pub hidden: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            roots: Vec::new(),
            projects: Vec::new(),
            depth: DEPTH,
            gitlab_hosts: Vec::new(),
            github_hosts: Vec::new(),
            favourites: Vec::new(),
            categories: Vec::new(),
            assignments: BTreeMap::new(),
            hidden: Vec::new(),
        }
    }
}

impl Prefs {
    pub fn category<'a>(&'a self, p: &'a Project) -> &'a str {
        self.assignments
            .get(&p.id)
            .map_or_else(|| default_category(p), String::as_str)
    }

    /// The projects the user added one by one, `~` expanded.
    #[must_use]
    pub fn added_projects(&self) -> Vec<PathBuf> {
        self.projects.iter().map(|p| expand_home(p)).collect()
    }

    /// Whether the user added the project at `path` one by one.
    #[must_use]
    pub fn is_added(&self, path: &Path) -> bool {
        self.projects.iter().any(|p| expand_home(p) == path)
    }

    /// Keeps `path` in the list of added projects, under `~` when it is in
    /// the home folder, so the config reads the same on another machine.
    pub fn add_project(&mut self, path: &Path) {
        if !self.is_added(path) {
            self.projects.push(with_tilde(path));
        }
    }

    /// Forgets the added project at `path`, and the user's marks on it.
    pub fn remove_project(&mut self, path: &Path, id: &str) {
        self.projects.retain(|p| expand_home(p) != path);
        self.favourites.retain(|f| f != id);
        self.hidden.retain(|h| h != id);
        self.assignments.remove(id);
    }

    #[must_use]
    pub fn is_favourite(&self, id: &str) -> bool {
        self.favourites.iter().any(|f| f == id)
    }

    #[must_use]
    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.iter().any(|h| h == id)
    }

    pub fn toggle_favourite(&mut self, id: &str) {
        toggle(&mut self.favourites, id);
    }

    pub fn toggle_hidden(&mut self, id: &str) {
        toggle(&mut self.hidden, id);
    }

    /// Every category, the largest first: those in use, then the user's empty
    /// ones. Names that differ only in case are listed once.
    #[must_use]
    pub fn all_categories(&self, projects: &[Project]) -> Vec<String> {
        let mut all: Vec<String> = projects
            .iter()
            .map(|p| self.category(p).to_owned())
            .chain(self.categories.iter().cloned())
            .filter(|c| !c.is_empty())
            .collect();
        // The sort keeps equal keys in order, so the first spelling met stays.
        all.sort_by_key(|c| c.to_lowercase());
        all.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        let size = |c: &str| {
            projects
                .iter()
                .filter(|p| self.category(p).eq_ignore_ascii_case(c))
                .count()
        };
        all.sort_by_key(|c| std::cmp::Reverse(size(c)));
        all
    }
}

/// The category of projects with no server to name.
pub const LOCAL_ONLY: &str = "Local only";

/// A project's category when the user chose none: the host of its `origin`.
#[must_use]
pub fn default_category(p: &Project) -> &str {
    p.remote.as_ref().map_or(LOCAL_ONLY, |r| r.host.as_str())
}

/// "/Users/me/code/x" gives "~/code/x"; a path outside the home folder stays.
fn with_tilde(path: &Path) -> PathBuf {
    let home = home();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => PathBuf::from("~").join(rest),
        _ => path.to_path_buf(),
    }
}

fn toggle(list: &mut Vec<String>, id: &str) {
    match list.iter().position(|x| x == id) {
        Some(i) => {
            list.remove(i);
        }
        None => list.push(id.to_owned()),
    }
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"));
    base.join("gitublo").join("config.json")
}

#[must_use]
pub fn load_prefs() -> Prefs {
    let path = config_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("{}: {e}", path.display());
            Prefs::default()
        }),
        Err(_) => Prefs::default(),
    }
}

/// Writes through a temporary file, so a crash never leaves half a file.
pub fn save_prefs(prefs: &Prefs) {
    let path = config_path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(prefs)?)?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        log::error!("{}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, branch: &str) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            path: PathBuf::from(id),
            root: String::new(),
            branch: branch.into(),
            changes: gitublo_core::ChangeSummary::default(),
            worktrees: Vec::new(),
            sync: None,
            last_commit: None,
            activity: Vec::new(),
            stashes: 0,
            latest_tag: None,
            commits_since_tag: 0,
            remote: None,
        }
    }

    #[test]
    fn merge_keeps_places_and_only_adds_or_removes() {
        let mut list = vec![
            project("a", "main"),
            project("b", "main"),
            project("c", "main"),
        ];
        let same = list.clone();
        assert!(!merge(&mut list, same.into_iter().rev().collect()));

        let scanned = vec![
            project("d", "main"),
            project("c", "dev"),
            project("a", "main"),
        ];
        assert!(merge(&mut list, scanned));
        let ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "c", "d"]);
        assert_eq!(list[1].branch, "dev");
    }

    fn on(id: &str, url: &str) -> Project {
        Project {
            remote: gitublo_core::parse_remote(url),
            ..project(id, "main")
        }
    }

    #[test]
    fn categories_differing_in_case_are_listed_once() {
        let prefs = Prefs {
            categories: vec!["PROJECTS".into(), "Tools".into()],
            assignments: BTreeMap::from([
                ("a".to_owned(), "Projects".to_owned()),
                ("b".to_owned(), "projects".to_owned()),
            ]),
            ..Prefs::default()
        };
        let (a, b) = (project("a", "main"), project("b", "main"));
        assert_eq!(prefs.all_categories(&[a, b]), ["Projects", "Tools"]);
    }

    #[test]
    fn the_default_category_is_the_origin_host() {
        let gitlab = on("a", "git@gitlab.example.com:acme/shop.git");
        let github = on("b", "https://GitHub.com/acme/site");
        let other = on("c", "ssh://git@code.acme.test:2222/tools/cli.git");
        let local = on("d", "/srv/git/notes.git");
        let none = project("e", "main");
        assert_eq!(default_category(&gitlab), "gitlab.example.com");
        assert_eq!(default_category(&github), "github.com");
        assert_eq!(default_category(&other), "code.acme.test");
        assert_eq!(default_category(&local), LOCAL_ONLY);
        assert_eq!(default_category(&none), LOCAL_ONLY);

        // A category set by hand wins; the largest category comes first, and
        // the user's empty ones still show.
        let github2 = on("f", "git@github.com:acme/api.git");
        let prefs = Prefs {
            categories: vec!["Archive".into()],
            assignments: BTreeMap::from([("c".to_owned(), "Tools".to_owned())]),
            ..Prefs::default()
        };
        assert_eq!(prefs.category(&other), "Tools");
        let all = [gitlab, github, other, local, none, github2];
        assert_eq!(
            prefs.all_categories(&all),
            [
                "github.com",
                LOCAL_ONLY,
                "gitlab.example.com",
                "Tools",
                "Archive"
            ]
        );
    }

    #[test]
    fn added_projects_are_kept_under_the_home_folder() {
        let mut prefs = Prefs::default();
        let inside = home().join("code").join("x");
        prefs.add_project(&inside);
        prefs.add_project(&inside);
        prefs.add_project(Path::new("/srv/git/y"));
        assert_eq!(
            prefs.projects,
            [PathBuf::from("~/code/x"), PathBuf::from("/srv/git/y")]
        );
        assert!(prefs.is_added(&inside));
        prefs.favourites.push("/srv/git/y".into());
        prefs.remove_project(Path::new("/srv/git/y"), "/srv/git/y");
        assert_eq!(prefs.added_projects(), [inside]);
        assert_eq!(prefs.favourites, [] as [String; 0]);
    }

    #[test]
    fn config_without_roots_still_reads() {
        let old = br#"{"favourites":["/r/a"],"hidden":[]}"#;
        let prefs: Prefs = serde_json::from_slice(old).unwrap();
        assert_eq!(prefs.roots, [] as [PathBuf; 0]);
        assert_eq!(prefs.depth, DEPTH);
        assert_eq!(prefs.favourites, ["/r/a"]);
        assert_eq!(prefs.projects, [] as [PathBuf; 0]);
        let new = br#"{"roots":["~/code","/srv/git"],"depth":2,"gitlab_hosts":["code.acme.test"]}"#;
        let prefs: Prefs = serde_json::from_slice(new).unwrap();
        assert_eq!(prefs.depth, 2);
        assert_eq!(prefs.gitlab_hosts, ["code.acme.test"]);
        assert_eq!(expand_home(&prefs.roots[0]), home().join("code"));
        assert_eq!(expand_home(&prefs.roots[1]), PathBuf::from("/srv/git"));
        let added = br#"{"roots":[],"projects":["~/notes","/srv/git/tool"]}"#;
        let prefs: Prefs = serde_json::from_slice(added).unwrap();
        assert_eq!(
            prefs.added_projects(),
            [home().join("notes"), PathBuf::from("/srv/git/tool")]
        );
    }

    #[test]
    fn cache_round_trip_and_mismatch() {
        let roots = vec![PathBuf::from("/r")];
        let projects = vec![project("a", "main")];
        let mrs: MergeRequests = HashMap::from([("a".to_owned(), Vec::new())]);
        let store = CacheStore::new(roots.clone(), mrs.clone());
        let state = (serde_json::to_string(&projects).unwrap(), mrs.clone());
        let text = store.text(&state).unwrap();
        assert_eq!(
            parse_cache(text.as_bytes(), &roots).unwrap(),
            Some((projects, mrs))
        );
        assert_eq!(
            parse_cache(text.as_bytes(), &[PathBuf::from("/other")]).unwrap(),
            None
        );
        let old = br#"{"version":1,"projects":"another shape"}"#;
        assert_eq!(parse_cache(old, &roots).unwrap(), None);
        assert!(parse_cache(b"{not json", &roots).is_err());
    }
}
