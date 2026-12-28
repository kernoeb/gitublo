//! Keeps the open merge requests of every project fresh, on a thread of its
//! own: a full refresh after the scan and every few minutes, and one project
//! when its branches move.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gitublo_core::{
    Api, Avatars, CommitPipelines, Fixture, Http, Known, Lookups, MergeRequest, Pipeline, Project,
    Remote, RemoteKind, Source, Visibility,
};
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
    /// Also read the recent pipelines of its commits: the project on screen.
    pub commits: bool,
}

impl Target {
    /// For the project on screen: also reads the pipelines of its commits (one
    /// more call) and of every open merge request (one more call each).
    #[must_use]
    pub fn on_screen(mut self, more: impl IntoIterator<Item = String>) -> Target {
        self.commits = true;
        for b in more {
            if !self.branches.contains(&b) {
                self.branches.push(b);
            }
        }
        self
    }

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
            commits: false,
        })
    }
}

pub enum Request {
    /// Every project; the cache store of the current scan.
    All(Vec<Target>, Arc<CacheStore>),
    One(Target, Arc<CacheStore>),
    /// The project just opened: read at once, with no gap.
    Now(Target, Arc<CacheStore>),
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

/// Starts the forge threads: one keeps the merge requests fresh, the other
/// reads what a screen asks for. `GITUBLO_FORGE_FIXTURE=<dir>` reads JSON
/// files from `dir` in place of the APIs, for screenshots and tests.
#[must_use]
pub fn start() -> (
    Sender<Request>,
    UnboundedReceiver<Fetched>,
    Sender<Ask>,
    UnboundedReceiver<Detail>,
) {
    let (req_tx, req_rx) = channel();
    let (tx, rx) = unbounded_channel();
    let (ask_tx, ask_rx) = channel();
    let (detail_tx, detail_rx) = unbounded_channel();
    let api: Arc<dyn Api + Send + Sync> = match std::env::var_os("GITUBLO_FORGE_FIXTURE") {
        Some(dir) => Arc::new(Fixture::new(PathBuf::from(dir))),
        None => Arc::new(Http::new(TIMEOUT)),
    };
    let mr_api = api.clone();
    let spawned = std::thread::Builder::new()
        .name("gitublo-forge".into())
        .spawn(move || run(mr_api.as_ref(), &req_rx, &tx));
    if let Err(e) = spawned {
        log::error!("cannot start the forge thread: {e}");
    }
    let spawned = std::thread::Builder::new()
        .name("gitublo-details".into())
        .spawn(move || answer(api.as_ref(), &ask_rx, &detail_tx));
    if let Err(e) = spawned {
        log::error!("cannot start the details thread: {e}");
    }
    (req_tx, rx, ask_tx, detail_rx)
}

/// What a screen asks the details thread for.
pub enum Ask {
    /// Who can see the project. Read again once a day at most.
    Visibility { id: String, remote: Remote },
    /// The pipeline of a merge request, with its jobs.
    Pipeline {
        id: String,
        remote: Remote,
        mr: Box<MergeRequest>,
    },
    /// The pipeline of a commit, with its jobs or not.
    CommitPipeline {
        id: String,
        remote: Remote,
        sha: String,
        /// GitLab's id of that pipeline, when it is known.
        pipeline: Option<u64>,
        jobs: bool,
    },
    /// The profile pictures of these people, `size` pixels square.
    Avatars {
        remote: Remote,
        emails: Vec<String>,
        /// The commit whose history names them: GitHub finds pictures by commit.
        tip: Option<String>,
        size: u32,
        /// Where else to look when the server has no picture.
        lookups: Lookups,
    },
}

/// What the details thread found.
pub enum Detail {
    Visibility(String, Visibility),
    /// Project id and merge request number, and the pipeline or the error.
    Pipeline(String, u64, Result<Option<Pipeline>, String>),
    /// Project id and commit sha, and the pipeline or the error.
    CommitPipeline(String, String, Result<Option<Pipeline>, String>),
    /// Host and lowercase email, and the picture's file when there is one.
    Avatar(String, String, Option<PathBuf>),
}

/// How long a project's visibility is kept before it is read again.
const VISIBILITY_FOR: i64 = 86_400;

/// Visibility by project id, with the Unix time it was read.
pub type Visibilities = HashMap<String, (Visibility, i64)>;

fn meta_path() -> PathBuf {
    crate::data::cache_dir().join("visibility.json")
}

/// The visibilities read on earlier runs.
#[must_use]
pub fn load_visibilities() -> Visibilities {
    std::fs::read(meta_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn avatars_dir() -> PathBuf {
    crate::data::cache_dir().join("avatars")
}

/// Whether a later request replaces this one: only one commit is selected, and
/// a running pipeline slower to read than its refresh would fill the queue.
fn outdated(ask: &Ask, later: &VecDeque<Ask>) -> bool {
    matches!(ask, Ask::CommitPipeline { .. })
        && later
            .iter()
            .any(|a| matches!(a, Ask::CommitPipeline { .. }))
}

fn answer(api: &(dyn Api + Send + Sync), rx: &Receiver<Ask>, tx: &UnboundedSender<Detail>) {
    let mut seen = load_visibilities();
    let avatars = Avatars::new(avatars_dir());
    let mut queue = VecDeque::new();
    loop {
        if queue.is_empty() {
            let Ok(ask) = rx.recv() else { break };
            queue.push_back(ask);
        }
        queue.extend(rx.try_iter());
        if tx.is_closed() {
            break;
        }
        let Some(ask) = queue.pop_front() else {
            continue;
        };
        if outdated(&ask, &queue) {
            continue;
        }
        match ask {
            Ask::Visibility { id, remote } => {
                let now = crate::style::now();
                if let Some((v, at)) = seen.get(&id)
                    && now - at < VISIBILITY_FOR
                {
                    let _ = tx.send(Detail::Visibility(id, *v));
                    continue;
                }
                if !api.available(remote.kind, &remote.host) {
                    continue;
                }
                match gitublo_core::visibility(api, &remote) {
                    Ok(v) => {
                        seen.insert(id.clone(), (v, now));
                        if let Ok(json) = serde_json::to_vec(&seen) {
                            let _ = write_file(&meta_path(), &json);
                        }
                        let _ = tx.send(Detail::Visibility(id, v));
                    }
                    Err(e) => log::debug!("{}: {e}", remote.path),
                }
            }
            Ask::Pipeline { id, remote, mr } => {
                let found = gitublo_core::pipeline(api, &remote, &mr).map_err(|e| e.to_string());
                if let Err(e) = &found {
                    log::debug!("{} {}: {e}", remote.path, mr.reference());
                }
                let _ = tx.send(Detail::Pipeline(id, mr.number, found));
            }
            Ask::CommitPipeline {
                id,
                remote,
                sha,
                pipeline,
                jobs,
            } => {
                // Without a token the line still shows a state from the cache:
                // it has to hear that its jobs will not come.
                let found = if api.available(remote.kind, &remote.host) {
                    gitublo_core::commit_pipeline(api, &remote, &sha, pipeline, jobs)
                        .map_err(|e| e.to_string())
                } else {
                    Err(format!("no token for {}", remote.host))
                };
                if let Err(e) = &found {
                    log::debug!("{} {sha}: {e}", remote.path);
                }
                let _ = tx.send(Detail::CommitPipeline(id, sha, found));
            }
            Ask::Avatars {
                remote,
                emails,
                tip,
                size,
                lookups,
            } => find_avatars(
                api,
                &avatars,
                &remote,
                &emails,
                tip.as_deref(),
                size,
                lookups,
                tx,
            ),
        }
    }
}

/// Sends the picture of each email: from the disk when it is there, else
/// from the sources `lookups` allow, which are asked once per person.
#[allow(clippy::too_many_arguments)]
fn find_avatars(
    api: &(dyn Api + Send + Sync),
    avatars: &Avatars,
    remote: &Remote,
    emails: &[String],
    tip: Option<&str>,
    size: u32,
    lookups: Lookups,
    tx: &UnboundedSender<Detail>,
) {
    let host = remote.host.as_str();
    let mut unknown = Vec::new();
    for email in emails {
        let email = email.trim().to_lowercase();
        match avatars.known(host, &email) {
            Known::Picture(path) => {
                let _ = tx.send(Detail::Avatar(host.to_owned(), email, Some(path)));
            }
            Known::Missing => {
                let _ = tx.send(Detail::Avatar(host.to_owned(), email, None));
            }
            Known::Unknown => unknown.push(email),
        }
    }
    let sources =
        gitublo_core::sources(remote.kind, host, api.available(remote.kind, host), lookups);
    let assistant = unknown.iter().any(|e| gitublo_core::is_assistant(e));
    if unknown.is_empty() || (sources.is_empty() && !assistant) {
        return;
    }
    let forge = sources.contains(&Source::Forge);
    let urls: Vec<(String, Option<String>)> = match remote.kind {
        RemoteKind::GitLab if forge => unknown
            .iter()
            .map(|e| {
                let url = gitublo_core::gitlab_avatar(api, host, e, size)
                    .map_err(|err| log::debug!("avatar: {err}"))
                    .ok()
                    .flatten();
                (e.clone(), url)
            })
            .collect(),
        RemoteKind::GitHub if forge => {
            let found = tip
                .map(|sha| gitublo_core::github_avatars(api, remote, sha, size))
                .transpose()
                .unwrap_or_default()
                .unwrap_or_default();
            unknown
                .iter()
                .map(|e| {
                    let url = found.iter().find(|(f, _)| f == e).map(|(_, u)| u.clone());
                    (e.clone(), url)
                })
                .collect()
        }
        _ => unknown.into_iter().map(|e| (e, None)).collect(),
    };
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(urls.len()) {
            s.spawn(|| {
                while let Some((email, url)) = urls.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let path = gitublo_core::find_picture(
                        api,
                        avatars,
                        host,
                        email,
                        url.as_deref(),
                        &gitublo_core::sources_for(&sources, email),
                        size,
                    );
                    if path.is_none() {
                        avatars.mark_missing(host, email);
                    }
                    let _ = tx.send(Detail::Avatar(host.to_owned(), email.clone(), path));
                }
            });
        }
    });
}

fn write_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// What one refresh read.
#[derive(Default)]
pub struct Fetched {
    /// By project id.
    pub merge_requests: Vec<(String, Vec<MergeRequest>)>,
    /// The recent pipelines of the project on screen, by project id.
    pub pipelines: Vec<(String, CommitPipelines)>,
    /// The hosts with no token, whose merge requests stay unknown.
    pub off: Vec<String>,
}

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

fn run(api: &(dyn Api + Send + Sync), rx: &Receiver<Request>, tx: &Results) {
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
            Some(Request::Now(target, store)) => {
                state.waiting.remove(&target.id);
                refresh(api, &mut state, vec![target], &store, tx);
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
    api: &(dyn Api + Send + Sync),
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
    let off: Vec<String> = state
        .hosts
        .iter()
        .filter(|(_, ok)| !**ok)
        .map(|((_, host), _)| host.clone())
        .collect();
    let targets: Vec<Target> = targets
        .into_iter()
        .filter(|t| state.hosts.get(&(t.remote.kind, t.remote.host.clone())) == Some(&true))
        .collect();
    if targets.is_empty() {
        let _ = tx.send(Fetched {
            off,
            ..Fetched::default()
        });
        return;
    }
    let next = AtomicUsize::new(0);
    let fetched = Mutex::new(Vec::new());
    let pipelines = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(targets.len()) {
            s.spawn(|| {
                while let Some(t) = targets.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if t.commits {
                        let pipelines = &pipelines;
                        s.spawn(
                            move || match gitublo_core::commit_pipelines(api, &t.remote) {
                                Ok(found) => pipelines
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .push((t.id.clone(), found)),
                                Err(e) => log::debug!("{} pipelines: {e}", t.remote.path),
                            },
                        );
                    }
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
    let _ = tx.send(Fetched {
        merge_requests: fetched,
        pipelines: pipelines
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner),
        off,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_commit_asked_for_is_read() {
        let remote = Remote {
            host: "gitlab.example.com".to_owned(),
            path: "acme/shop".to_owned(),
            kind: RemoteKind::GitLab,
            web_url: String::new(),
        };
        let commit = || Ask::CommitPipeline {
            id: "shop".to_owned(),
            remote: remote.clone(),
            sha: "aaa".to_owned(),
            pipeline: None,
            jobs: false,
        };
        let other = || Ask::Visibility {
            id: "shop".to_owned(),
            remote: remote.clone(),
        };
        assert!(outdated(&commit(), &VecDeque::from([other(), commit()])));
        assert!(!outdated(&commit(), &VecDeque::from([other()])));
        assert!(!outdated(&other(), &VecDeque::from([commit(), other()])));
    }
}
