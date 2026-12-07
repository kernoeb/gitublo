//! Keeps the open merge requests of every project fresh, on a thread of its
//! own: a full refresh after the scan and every few minutes, and one project
//! when its branches move.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gitublo_core::{Api, Fixture, Http, MergeRequest, Project, Remote, RemoteKind};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::data::CacheStore;

pub const REFRESH_EVERY: Duration = Duration::from_secs(180);
const TIMEOUT: Duration = Duration::from_secs(10);
const WORKERS: usize = 5;
/// A project's refs often move several times in a row: a commit, then a push.
const MIN_GAP: Duration = Duration::from_secs(15);

/// A project to read the merge requests of.
#[derive(Clone)]
pub struct Target {
    pub id: String,
    pub remote: Remote,
    /// Its local branches: their merge requests get a pipeline status.
    pub branches: Vec<String>,
}

impl Target {
    /// None when the project has no GitLab or GitHub remote.
    #[must_use]
    pub fn of(p: &Project) -> Option<Target> {
        let remote = p.remote.clone()?;
        if remote.kind == RemoteKind::Other {
            return None;
        }
        Some(Target {
            id: p.id.clone(),
            remote,
            branches: p
                .worktrees
                .iter()
                .filter_map(|w| w.branch.clone())
                .collect(),
        })
    }
}

pub enum Request {
    /// Every project; the cache store of the current scan.
    All(Vec<Target>, Arc<CacheStore>),
    One(Target, Arc<CacheStore>),
}

/// What changes the merge requests a project needs: its branches, where they
/// point, and how far they are from their upstream (a push changes it).
#[must_use]
pub fn refs_moved(old: &Project, new: &Project) -> bool {
    let refs = |p: &Project| {
        let worktrees: Vec<_> = p
            .worktrees
            .iter()
            .map(|w| (w.branch.clone(), w.sync))
            .collect();
        (worktrees, p.last_commit.as_ref().map(|c| c.sha.clone()))
    };
    old.remote != new.remote || refs(old) != refs(new)
}

/// Starts the forge thread. `GITUBLO_FORGE_FIXTURE=<dir>` reads JSON files
/// from `dir` in place of the APIs, for screenshots and tests.
#[must_use]
pub fn start() -> (Sender<Request>, UnboundedReceiver<Fetched>) {
    let (req_tx, req_rx) = channel();
    let (tx, rx) = unbounded_channel();
    let api: Box<dyn Api + Send> = match std::env::var_os("GITUBLO_FORGE_FIXTURE") {
        Some(dir) => Box::new(Fixture::new(PathBuf::from(dir))),
        None => Box::new(Http::new(TIMEOUT)),
    };
    let spawned = std::thread::Builder::new()
        .name("gitublo-forge".into())
        .spawn(move || run(api.as_ref(), &req_rx, &tx));
    if let Err(e) = spawned {
        log::error!("cannot start the forge thread: {e}");
    }
    (req_tx, rx)
}

/// Merge requests read in one refresh, by project id.
pub type Fetched = Vec<(String, Vec<MergeRequest>)>;

type Results = UnboundedSender<Fetched>;

struct State {
    /// Hosts known to work, or not, by kind and name.
    hosts: HashMap<(RemoteKind, String), bool>,
    /// Hosts already said to be off, so the log says it once.
    told_off: HashSet<(RemoteKind, String)>,
    /// When each project was last read.
    last: HashMap<String, Instant>,
    /// Single projects waiting for their gap to pass.
    waiting: HashMap<String, (Instant, Target, Arc<CacheStore>)>,
}

fn run(api: &(dyn Api + Send), rx: &Receiver<Request>, tx: &Results) {
    let mut state = State {
        hosts: HashMap::new(),
        told_off: HashSet::new(),
        last: HashMap::new(),
        waiting: HashMap::new(),
    };
    loop {
        let request = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(r) => Some(r),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if tx.is_closed() {
            break;
        }
        match request {
            Some(Request::All(targets, store)) => {
                state.waiting.clear();
                // A new round checks every host again: the user may have logged in,
                // or the server may have refused a token. A known token costs nothing.
                state.hosts.clear();
                refresh(api, &mut state, targets, &store, tx);
            }
            Some(Request::One(target, store)) => {
                let due = state
                    .last
                    .get(&target.id)
                    .map_or_else(Instant::now, |t| *t + MIN_GAP);
                state
                    .waiting
                    .insert(target.id.clone(), (due, target, store));
            }
            None => {}
        }
        let now = Instant::now();
        let ready: Vec<String> = state
            .waiting
            .iter()
            .filter(|(_, (due, ..))| *due <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ready {
            if let Some((_, target, store)) = state.waiting.remove(&id) {
                refresh(api, &mut state, vec![target], &store, tx);
            }
        }
    }
}

/// Reads the merge requests of `targets` on a few threads, then sends them
/// and saves them in one go.
fn refresh(
    api: &(dyn Api + Send),
    state: &mut State,
    targets: Vec<Target>,
    store: &CacheStore,
    tx: &Results,
) {
    let started = Instant::now();
    let calls_before = api.calls();
    let hosts: HashSet<(RemoteKind, String)> = targets
        .iter()
        .map(|t| (t.remote.kind, t.remote.host.clone()))
        .collect();
    for host in hosts {
        if let Entry::Vacant(entry) = state.hosts.entry(host) {
            let (kind, name) = entry.key();
            let ok = api.available(*kind, name);
            if !ok && state.told_off.insert(entry.key().clone()) {
                log::info!("merge requests are off for {name}: no token for it");
            }
            entry.insert(ok);
        }
    }
    let targets: Vec<Target> = targets
        .into_iter()
        .filter(|t| state.hosts.get(&(t.remote.kind, t.remote.host.clone())) == Some(&true))
        .collect();
    if targets.is_empty() {
        return;
    }
    let next = AtomicUsize::new(0);
    let fetched = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(targets.len()) {
            s.spawn(|| {
                while let Some(t) = targets.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match gitublo_core::merge_requests(api, &t.remote, &t.branches) {
                        Ok(list) => fetched
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((t.id.clone(), list)),
                        Err(e) => log::debug!("{}: {e}", t.remote.path),
                    }
                }
            });
        }
    });
    let fetched = fetched.into_inner().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    for t in &targets {
        state.last.insert(t.id.clone(), now);
    }
    log::info!(
        "merge requests of {} projects read in {} ms with {} calls",
        fetched.len(),
        started.elapsed().as_millis(),
        api.calls() - calls_before
    );
    store.save_merge_requests(&fetched);
    let _ = tx.send(fetched);
}
