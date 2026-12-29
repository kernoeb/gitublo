//! Gitublo's UI: the project list on the left, the open project on the right.

mod add_sheet;
mod adding;
mod commit_pipeline;
pub mod data;
mod diff_menu;
mod first_run;
mod folders;
mod forge;
mod icons;
mod image_diff;
mod issue;
mod json;
mod keys;
mod launch;
mod markdown;
mod merge_requests;
mod mr_panel;
mod nav;
mod palette;
mod project;
mod search;
mod sidebar;
mod style;
mod update;
mod watched;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gitublo_core::{
    CommitPipelines, CommitStatus, MergeRequest, Pipeline, PipelineStatus, Project, Remote,
    Visibility,
};
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

use crate::data::{CacheStore, Event, Loader, MergeRequests, Prefs, Root};
use crate::style::{ACCENT, BG, DIM, FG, FG2, FIELD, c, ca, now, white_a};
use crate::widgets::{Pictures, label, picture_key};

/// The app's UI set (`nsh.json` `"rust"`): what a TSX entry may import from
/// `gitublo/native`.
#[native_module("gitublo/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Where the launch is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Progress {
    /// A list is on screen: from the cache, or from the scan.
    pub loaded: bool,
    /// The scan has ended.
    pub done: bool,
}

/// What every view reads: the data, and which project is open.
#[derive(Clone)]
pub(crate) struct Ctx {
    /// Loaded projects. A reload replaces a project in place, and the scan's
    /// result only adds or removes the projects that came or went.
    pub projects: Signal<Vec<Project>>,
    pub progress: Signal<Progress>,
    pub prefs: Signal<Prefs>,
    /// The folders searched. Empty on a first run, until the user chooses some.
    pub roots: Signal<Vec<Root>>,
    /// Moves to scan everything again. Adding or removing a folder does not.
    rescans: Signal<u64>,
    /// Counts the scans started: a scan's events stop landing once a newer one starts.
    scans: Rc<Cell<u64>>,
    /// Folder and repository additions, run by a task of the root.
    jobs: tokio::sync::mpsc::UnboundedSender<folders::Job>,
    /// The sheets over the window: adding folders, and the watched ones.
    pub sheets: add_sheet::Sheets,
    /// The project to open once it has loaded, for screenshots and tests.
    start_on: Rc<RefCell<Option<String>>>,
    /// The open project's id.
    pub open: Signal<Option<String>>,
    /// Projects opened lately, newest first.
    pub recent: Signal<Vec<String>>,
    /// Unix seconds of the last change the watcher reported.
    pub last_change: Signal<Option<i64>>,
    /// How many times the watcher reloaded each project, by id. A reload can
    /// bring an equal `Project` while the files under it still changed.
    pub reloads: Signal<HashMap<String, u64>>,
    /// Moves every 30 seconds, so "2 min ago" texts stay true.
    pub tick: Signal<u64>,
    /// Open merge requests by project id. Empty for hosts without a token.
    pub mrs: Signal<MergeRequests>,
    /// Hosts with no token: their merge requests are unknown.
    pub forge_off: Signal<Vec<String>>,
    forge: Sender<forge::Request>,
    ask: Sender<forge::Ask>,
    /// Who can see each project on its server, by id.
    pub visibility: Signal<HashMap<String, Visibility>>,
    pub pictures: Pictures,
    asked_pictures: Rc<RefCell<HashSet<String>>>,
    /// Open projects whose merge requests were read with every pipeline.
    read_open: Rc<RefCell<HashSet<String>>>,
    /// Pipelines with their jobs, by project id and merge request number.
    pub pipelines: Signal<Pipelines>,
    /// The recent pipelines of the projects opened, by project id.
    pub recent_pipelines: Signal<HashMap<String, CommitPipelines>>,
    /// The pipelines of the commits selected, by project id and sha.
    pub commit_pipelines: Signal<commit_pipeline::Read>,
    /// The current scan's cache, which keeps the merge requests too.
    store: Rc<RefCell<Option<Arc<CacheStore>>>>,
    /// What the project about to open shows first: a result of the palette
    /// opens the merge request or the commit it is about.
    pub focus: Rc<RefCell<Option<Focus>>>,
    /// The list of shortcuts shows.
    pub help: Signal<bool>,
    /// The running loader, told of the projects the user adds or removes.
    loader: Rc<RefCell<Option<Loader>>>,
    /// A short message at the bottom of the window, gone after a few seconds.
    pub notice: Signal<Option<String>>,
    notices: Rc<Cell<u64>>,
    /// Files are dragged over the window.
    pub dragging: Signal<bool>,
    /// The command palette shows.
    pub palette: Signal<bool>,
    /// The recent commits of every project, which the palette searches.
    pub commit_index: search::CommitIndex,
    indexer: Sender<search::IndexJob>,
    /// What the open project screen lets the palette change.
    pub screen: Rc<RefCell<Option<project::Controls>>>,
    /// The pane the arrow keys move in.
    pub pane: Signal<Pane>,
    /// The rows of the project list on screen, by project id.
    pub project_rows: Rc<RefCell<HashMap<String, ElementRef>>>,
    pub project_list: ElementRef,
    /// The next opening came from the list itself (a press, an arrow): the
    /// list only keeps the row in view, rather than centring it.
    pub opened_in_list: Rc<Cell<bool>>,
    /// Letters typed in the project list, and when the last came.
    pub typed: Rc<RefCell<(String, Option<Instant>)>>,
    /// Newer versions of Gitublo, and the one downloaded.
    pub updates: update::Updates,
}

/// The panes of the window, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pane {
    Projects,
    Branches,
    History,
    Files,
    Diff,
}

impl Pane {
    const ALL: [Pane; 5] = [
        Pane::Projects,
        Pane::Branches,
        Pane::History,
        Pane::Files,
        Pane::Diff,
    ];

    pub fn next(self) -> Option<Pane> {
        let at = Pane::ALL.iter().position(|p| *p == self)?;
        Pane::ALL.get(at + 1).copied()
    }

    pub fn previous(self) -> Option<Pane> {
        let at = Pane::ALL.iter().position(|p| *p == self)?;
        at.checked_sub(1).map(|i| Pane::ALL[i])
    }
}

/// Pipelines read for the merge request panel, by project id and number.
pub(crate) type Pipelines = HashMap<(String, u64), Result<Option<Pipeline>, String>>;

/// What the project about to open shows first.
#[derive(Clone)]
pub(crate) enum Focus {
    MergeRequest { branch: String },
    Worktree(PathBuf),
    Commit(String),
}

impl Ctx {
    /// Changes the prefs and writes them to disk: only user actions call this.
    pub fn edit_prefs(&self, f: impl FnOnce(&mut Prefs)) {
        self.prefs.update(f);
        self.prefs.with_untracked(data::save_prefs);
    }

    /// The forge target of a project. The open project also gets the
    /// pipeline of every open merge request, for its list of branches.
    fn target(&self, p: &Project) -> Option<forge::Target> {
        let target = forge::Target::of(p)?;
        if self
            .open
            .with_untracked(|o| o.as_deref() != Some(p.id.as_str()))
        {
            return Some(target);
        }
        let branches: Vec<String> = self.mrs.with_untracked(|m| {
            m.get(&p.id)
                .map(|l| {
                    l.iter()
                        .filter(|m| !m.from_fork)
                        .map(|m| m.source_branch.clone())
                        .collect()
                })
                .unwrap_or_default()
        });
        Some(target.on_screen(branches))
    }

    /// Asks for the merge requests of one project, with their pipelines.
    pub fn refresh_project(&self, p: &Project) {
        if let Some(target) = self.target(p)
            && let Some(store) = self.store.borrow().clone()
        {
            let _ = self.forge.send(forge::Request::One(target, store));
        }
    }

    /// Reads the open project's merge requests at once, each with its
    /// pipeline, once per opening: the list of its branches shows them.
    fn read_open_project(&self) {
        let Some(id) = self.open.get_untracked() else {
            return;
        };
        if !self.read_open.borrow_mut().insert(id.clone()) {
            return;
        }
        if let Some(p) = self.project(&id)
            && let Some(target) = self.target(&p)
            && let Some(store) = self.store.borrow().clone()
        {
            let _ = self.forge.send(forge::Request::Now(target, store));
        }
    }

    /// Asks who can see the project; the answer is cached for a day.
    pub fn ask_visibility(&self, p: &Project) {
        if let Some(remote) = p.remote.clone() {
            let _ = self.ask.send(forge::Ask::Visibility {
                id: p.id.clone(),
                remote,
            });
        }
    }

    /// Asks for the pipeline of a merge request, with its jobs.
    pub fn ask_pipeline(&self, id: &str, remote: Remote, mr: MergeRequest) {
        let _ = self.ask.send(forge::Ask::Pipeline {
            id: id.to_owned(),
            remote,
            mr: Box::new(mr),
        });
    }

    /// Asks for the pipeline of a commit, with its jobs or not.
    pub fn ask_commit_pipeline(
        &self,
        id: &str,
        remote: Remote,
        sha: String,
        pipeline: Option<u64>,
        jobs: bool,
    ) {
        let _ = self.ask.send(forge::Ask::CommitPipeline {
            id: id.to_owned(),
            remote,
            sha,
            pipeline,
            jobs,
        });
    }

    /// Asks for the profile pictures of these people, once per run each.
    pub fn ask_pictures(&self, remote: &Remote, emails: &[String], tip: Option<String>) {
        let mut asked = self.asked_pictures.borrow_mut();
        let fresh: Vec<String> = emails
            .iter()
            .filter(|e| !e.is_empty())
            .filter(|e| asked.insert(picture_key(&remote.host, e)))
            .cloned()
            .collect();
        if fresh.is_empty() {
            return;
        }
        // Drawn at 18 points at most: as many pixels as the screen has there.
        let size = (18.0 * pixel_ratio()).ceil();
        let size = if size.is_finite() && size > 0.0 && size < 512.0 {
            // A whole number of pixels below 512: the cast is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let s = size as u32;
            s
        } else {
            36
        };
        let lookups = self.prefs.with_untracked(|p| gitublo_core::Lookups {
            github_by_email: p.github_by_email,
            gravatar: p.gravatar,
        });
        let _ = self.ask.send(forge::Ask::Avatars {
            remote: remote.clone(),
            emails: fresh,
            tip,
            size,
            lookups,
        });
    }

    pub fn project(&self, id: &str) -> Option<Project> {
        self.projects
            .with(|ps| ps.iter().find(|p| p.id == id).cloned())
    }

    /// Reads the merge requests of every shown project again, off the UI thread.
    pub fn refresh_merge_requests(&self) {
        let Some(store) = self.store.borrow().clone() else {
            return;
        };
        if !self.progress.get_untracked().done {
            return;
        }
        let targets = self.prefs.with_untracked(|pr| {
            self.projects.with_untracked(|ps| {
                ps.iter()
                    .filter(|p| !pr.is_hidden(&p.id))
                    .filter_map(|p| self.target(p))
                    .collect()
            })
        });
        let _ = self.forge.send(forge::Request::All(targets, store));
    }

    /// Scans the folders again, then reads the merge requests.
    pub fn refresh_all(&self) {
        self.start_scan();
    }

    /// Shows `text` for a few seconds, in place of the message before it.
    pub fn tell(&self, text: String) {
        let n = self.notices.get() + 1;
        self.notices.set(n);
        self.notice.set(Some(text));
        let (notice, notices) = (self.notice, self.notices.clone());
        set_timeout(NOTICE_FOR, move || {
            if notices.get() == n {
                notice.set(None);
            }
        });
    }

    /// Opens the project `id` and shows `focus` in it. A project already open
    /// shows it in place.
    pub fn go(&self, id: &str, focus: Option<Focus>) {
        self.pane.set(match &focus {
            None => Pane::Projects,
            Some(Focus::Worktree(_) | Focus::MergeRequest { .. }) => Pane::Branches,
            Some(Focus::Commit(_)) => Pane::History,
        });
        let open_here = self.open.with_untracked(|o| o.as_deref() == Some(id));
        let screen = *self.screen.borrow();
        if let (true, Some(screen)) = (open_here, screen) {
            if let Some(focus) = focus {
                screen.show(focus);
            }
        } else {
            self.focus.replace(focus);
            self.open.set(Some(id.to_owned()));
        }
    }

    fn index_commits(&self, p: &Project) {
        let _ = self
            .indexer
            .send(search::IndexJob::Load(p.id.clone(), p.path.clone()));
    }

    /// Keeps `roots` as the folders to search, and in the config file unless
    /// `GITUBLO_ROOTS` set them for this run. Starts no scan.
    pub fn save_roots(&self, roots: Vec<Root>) {
        if !data::roots_from_env() {
            self.edit_prefs(|p| p.roots = data::roots_for_config(&roots));
        }
        if let Some(store) = self.store.borrow().as_ref() {
            store.set_roots(roots.iter().map(|r| r.path.clone()).collect());
        }
        self.roots.set(roots);
    }

    /// Scans every folder again: the effect in `App` starts it.
    pub fn rescan(&self) {
        self.rescans.update(|n| *n += 1);
    }

    /// Reads one project again: it leaves the list when its folder is gone.
    fn reload_project(&self, id: &str) {
        if let Some(loader) = self.loader.borrow().as_ref() {
            loader.reload(id);
        }
    }

    fn drop_from_index(&self, id: &str) {
        let _ = self.indexer.send(search::IndexJob::Drop(id.to_owned()));
    }

    /// Shows the cached list of the current roots, then scans them again.
    /// A scan already running is dropped, and its loader thread stops.
    fn start_scan(&self) {
        let started = Instant::now();
        let generation = self.scans.get() + 1;
        self.scans.set(generation);
        let roots = self.roots.get_untracked();
        let paths: Vec<PathBuf> = roots.iter().map(|r| r.path.clone()).collect();
        let extra = self.prefs.with_untracked(Prefs::added_projects);
        if roots.is_empty() && extra.is_empty() {
            return;
        }
        // Small and read before the first frame, so the list and the cards show at once.
        let cached = data::load_cache(&paths);
        if let Some((list, _)) = &cached {
            log::info!(
                "{} cached projects read {} ms after start",
                list.len(),
                started.elapsed().as_millis()
            );
        }
        let loaded = cached.is_some();
        let (list, mrs) = cached.unwrap_or_default();
        let store = Arc::new(CacheStore::new(paths, mrs.clone()));
        *self.store.borrow_mut() = Some(store.clone());
        batch(|| {
            self.progress.set(Progress {
                loaded,
                done: false,
            });
            self.projects.set(list);
            self.mrs.set(mrs);
        });
        self.open_last();
        let options = self.prefs.with_untracked(data::ScanOptions::of);
        let (mut rx, mailbox) = data::start(roots, extra, options, store);
        *self.loader.borrow_mut() = Some(mailbox);
        let ctx = self.clone();
        spawn(async move {
            while let Some(first) = rx.recv().await {
                if ctx.scans.get() != generation {
                    break;
                }
                // Take every waiting event, so a burst of changes is one update.
                let mut events = vec![first];
                while let Ok(e) = rx.try_recv() {
                    events.push(e);
                }
                apply(&ctx, events, started);
                ctx.open_last();
                let name = ctx.start_on.borrow().clone();
                if let Some(name) = name {
                    let found = ctx.projects.with_untracked(|ps| {
                        ps.iter()
                            .find(|p| name.is_empty() || p.name == name || p.id == name)
                            .map(|p| p.id.clone())
                    });
                    if found.is_some() {
                        ctx.open.set(found);
                        *ctx.start_on.borrow_mut() = None;
                    }
                }
            }
        });
    }

    /// Opens the project the user looked at last, once it is in the list.
    fn open_last(&self) {
        if self.open.with_untracked(Option::is_some) || self.start_on.borrow().is_some() {
            return;
        }
        if let Some(id) = data::load_last_project().filter(|id| self.project(id).is_some()) {
            self.open.set(Some(id));
        }
    }
}

const NOTICE_FOR: Duration = Duration::from_secs(4);
/// Where the window buttons start; the project list lines up with them.
pub(crate) const CONTROLS_X: f32 = 18.0;
const CONTROLS_Y: f32 = 15.0;

/// The root: the project list, and the open project at its right.
#[component]
pub fn App() -> impl IntoElement {
    if let Ok(tokens) = nsh_base::tokens_of(Some(include_str!("theme.json"))) {
        set_tokens(tokens);
    }
    json::register();
    let prefs = data::load_prefs();
    let roots = data::roots(&prefs);
    // GITUBLO_SCREEN=project opens GITUBLO_PROJECT (or the first project) once
    // it has loaded, for screenshots and tests.
    let start_on: Option<String> = match std::env::var("GITUBLO_SCREEN").as_deref() {
        Ok("project") => Some(std::env::var("GITUBLO_PROJECT").unwrap_or_default()),
        _ => None,
    };
    let (forge_tx, mut forge_rx, ask, mut detail_rx) = forge::start();
    let visibility = forge::load_visibilities()
        .into_iter()
        .map(|(id, (v, _))| (id, v))
        .collect();
    let (indexer, commit_index) = search::start_index();
    let (jobs, jobs_rx) = tokio::sync::mpsc::unbounded_channel();
    let (updates, update_notices) = update::Updates::start();
    let ctx = Ctx {
        progress: signal(Progress::default()),
        projects: signal(Vec::new()),
        prefs: signal(prefs),
        roots: signal(roots),
        rescans: signal(0),
        scans: Rc::new(Cell::new(0)),
        jobs,
        sheets: add_sheet::Sheets::new(),
        start_on: Rc::new(RefCell::new(start_on)),
        open: signal(None),
        recent: signal(data::load_recent()),
        last_change: signal(None),
        reloads: signal(HashMap::new()),
        tick: signal(0),
        mrs: signal(MergeRequests::new()),
        forge_off: signal(Vec::new()),
        forge: forge_tx,
        ask,
        visibility: signal(visibility),
        pictures: signal(HashMap::new()),
        asked_pictures: Rc::new(RefCell::new(HashSet::new())),
        read_open: Rc::new(RefCell::new(HashSet::new())),
        pipelines: signal(HashMap::new()),
        recent_pipelines: signal(HashMap::new()),
        commit_pipelines: signal(HashMap::new()),
        store: Rc::new(RefCell::new(None)),
        focus: Rc::new(RefCell::new(None)),
        help: signal(false),
        loader: Rc::new(RefCell::new(None)),
        notice: signal(None),
        notices: Rc::new(Cell::new(0)),
        dragging: signal(false),
        palette: signal(false),
        commit_index,
        indexer,
        screen: Rc::new(RefCell::new(None)),
        pane: signal(Pane::Projects),
        project_rows: Rc::default(),
        project_list: element_ref(),
        opened_in_list: Rc::new(Cell::new(false)),
        typed: Rc::default(),
        updates,
    };
    keys::menu(&ctx);
    keys::bind(&ctx);
    nav::bind(&ctx);
    folders::run_jobs(&ctx, jobs_rx);
    add_sheet::find_suggestions(&ctx);
    launch::listen(&ctx);
    {
        let (mrs, off, recent) = (ctx.mrs, ctx.forge_off, ctx.recent_pipelines);
        let ctx = ctx.clone();
        spawn(async move {
            // The last list of each project, as the server gave it.
            let mut lists: HashMap<String, CommitPipelines> = HashMap::new();
            while let Some(forge::Fetched {
                merge_requests: fetched,
                pipelines,
                off: hosts,
            }) = forge_rx.recv().await
            {
                // The first list of the open project names its branches: read
                // them again, each with its pipeline.
                let open = ctx.open.get_untracked();
                let has_open = fetched.iter().any(|(id, _)| Some(id) == open.as_ref());
                let listed: HashSet<String> = pipelines.iter().map(|(id, _)| id.clone()).collect();
                let mut pipelines: HashMap<String, CommitPipelines> = pipelines
                    .into_iter()
                    .map(|(id, mut found)| {
                        let before = lists.insert(id.clone(), found.clone());
                        if let Some(before) = before {
                            recent.with_untracked(|r| {
                                keep_other_checks(&mut found, &before, r.get(&id));
                            });
                        }
                        (id, found)
                    })
                    .collect();
                for (id, list) in &fetched {
                    if Some(id) == open.as_ref() {
                        add_heads(pipelines.entry(id.clone()).or_default(), list);
                    }
                }
                // A refresh that finds the same merge requests changes nothing.
                let fetched: Vec<_> = mrs.with_untracked(|m| {
                    fetched
                        .into_iter()
                        .filter(|(id, list)| m.get(id) != Some(list))
                        .collect()
                });
                batch(|| {
                    if !fetched.is_empty() {
                        mrs.update(|m| m.extend(fetched));
                    }
                    for (id, found) in pipelines {
                        let whole = listed.contains(&id);
                        take_recent(recent, id, found, whole);
                    }
                    if off.with_untracked(|o| *o != hosts) {
                        off.set(hosts);
                    }
                });
                if has_open {
                    ctx.read_open_project();
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        spawn(async move {
            while let Some(first) = detail_rx.recv().await {
                let mut details = vec![first];
                while let Ok(d) = detail_rx.try_recv() {
                    details.push(d);
                }
                batch(|| details.into_iter().for_each(|d| take_detail(&ctx, d)));
            }
        });
    }
    remember_open(&ctx);
    update::run(&ctx, update_notices);
    {
        let ctx = ctx.clone();
        set_interval(forge::REFRESH_EVERY, move || ctx.refresh_merge_requests());
    }
    {
        let ctx = ctx.clone();
        set_interval(Duration::from_secs(30), move || {
            ctx.tick.update(|t| *t += 1);
        });
    }
    // An effect of the root, not a call from the view that changed the folders:
    // a task lives as long as the scope that spawned it.
    {
        let ctx = ctx.clone();
        effect(move || {
            ctx.rescans.with(|_| ());
            untracked(|| ctx.start_scan());
        });
    }
    let content = move || {
        let ctx = ctx.clone();
        let (prefs, roots) = (ctx.prefs, ctx.roots);
        let first_time =
            computed(move || roots.with(Vec::is_empty) && prefs.with(|p| p.projects.is_empty()));
        let help = keys::help_overlay(&ctx);
        let palette = palette::overlay(&ctx);
        let (overlay, notice) = (drop_overlay(&ctx), notice(&ctx));
        let sheets = add_sheet::overlay(&ctx);
        let dragging = ctx.dragging;
        let on_drop = ctx.clone();
        view()
            .flex_1()
            // Glass: the window's ground is a blur of what is behind it, under a
            // wash of the sidebar's colour. The panes paint their own.
            .bg(move || {
                if style::glass(prefs) {
                    ca(style::CHROME, 0.8)
                } else {
                    c(BG)
                }
            })
            .macos_backdrop(move || style::glass(prefs).then(style::glass_backdrop))
            .text_color(c(FG))
            .on_file_drag_enter(move || dragging.set(true))
            .on_file_drag_leave(move || dragging.set(false))
            .on_file_drop(move |e: &FileDropEvent| {
                dragging.set(false);
                if on_drop.sheets.adding() {
                    add_sheet::dropped(&on_drop, &e.uris);
                } else {
                    adding::dropped(&on_drop, &e.uris);
                }
            })
            .child(dynamic(move || {
                // A memo: other prefs change often and must not draw the screens again.
                if first_time.get() {
                    return first_run::first_run();
                }
                view()
                    .flex_1()
                    .flex_row()
                    .child(sidebar::sidebar(&ctx))
                    .child(dynamic({
                        let ctx = ctx.clone();
                        move || match ctx.open.get() {
                            Some(id) => project::project_screen(&ctx, &id),
                            None => nothing_open(&ctx),
                        }
                    }))
            }))
            .child(overlay)
            .child(sheets)
            .child(palette)
            .child(help)
            .child(notice)
    };
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(44.0));
    // Finder's inset: the buttons start 18 points in, centred in the 44-point bar.
    bar.controls_offset = Some(point(Points(CONTROLS_X), Points(CONTROLS_Y)));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
    // Always see-through on macOS, so the Glass setting applies without
    // opening the window again. Without Glass the ground is opaque.
    attributes.transparent = Some(cfg!(target_os = "macos"));
    // On macOS the app stays in the Dock when its window closes, so a Dock
    // click must open the window again. The scan and watcher keep running.
    let shown = signal(true);
    nsh_core::element::desktop::on_reopen(move || shown.set(true));
    app_window()
        .id("main")
        .restore_bounds(true)
        .attributes(attributes)
        .open(shown)
        .on_open_change(move |change| shown.set(change.open))
        .content(content)
}

/// Forgets the states that were still running: a new list has those that still
/// matter, and one past its end would seem to run for ever.
fn drop_running(known: &mut CommitPipelines) {
    known.commits.retain(|_, c| !still_runs(c.status));
    known
        .branches
        .retain(|_, b| b.own.is_none_or(|c| !still_runs(c.status)));
}

fn still_runs(status: PipelineStatus) -> bool {
    matches!(status, PipelineStatus::Running | PipelineStatus::Pending)
}

/// GitHub's list has only Actions runs: a commit read on its own may have a
/// worse state, from another tool. That state stays until the list says
/// something new about the commit, unless it was still running.
fn keep_other_checks(
    found: &mut CommitPipelines,
    before: &CommitPipelines,
    known: Option<&CommitPipelines>,
) {
    found.commits.retain(|sha, now| {
        let ended = known
            .and_then(|k| k.commits.get(sha))
            .is_some_and(|k| !still_runs(k.status));
        now.id.is_some() || !ended || before.commits.get(sha) != Some(now)
    });
}

/// Puts the pipeline just read of each merge request on its last commit,
/// unless the list has a newer one. Without it, a state read when the commit
/// was selected would stay.
fn add_heads(found: &mut CommitPipelines, mrs: &[MergeRequest]) {
    for m in mrs {
        let (Some(sha), Some(status)) = (&m.sha, m.pipeline) else {
            continue;
        };
        let id = m.pipeline_id;
        if found.commits.get(sha).is_none_or(|listed| listed.id <= id) {
            found
                .commits
                .insert(sha.clone(), CommitStatus { status, id });
        }
    }
}

/// Adds pipelines to those known: a commit past the end of the new list keeps
/// the state it had. `whole` when `found` is a new list, not one commit.
fn take_recent(
    recent: Signal<HashMap<String, CommitPipelines>>,
    id: String,
    found: CommitPipelines,
    whole: bool,
) {
    let mut all = recent
        .with_untracked(|r| r.get(&id).cloned())
        .unwrap_or_default();
    if whole {
        drop_running(&mut all);
    }
    all.commits.extend(found.commits);
    all.branches.extend(found.branches);
    if recent.with_untracked(|r| r.get(&id) != Some(&all)) {
        recent.update(|r| {
            r.insert(id, all);
        });
    }
}

/// Puts what the details thread found where the views read it.
fn take_detail(ctx: &Ctx, d: forge::Detail) {
    match d {
        forge::Detail::Visibility(id, v) => {
            if ctx.visibility.with_untracked(|m| m.get(&id) != Some(&v)) {
                ctx.visibility.update(|m| {
                    m.insert(id, v);
                });
            }
        }
        forge::Detail::Pipeline(id, number, found) => {
            let key = (id, number);
            if ctx
                .pipelines
                .with_untracked(|m| m.get(&key) != Some(&found))
            {
                ctx.pipelines.update(|m| {
                    m.insert(key, found);
                });
            }
        }
        forge::Detail::CommitPipeline(id, sha, found) => {
            // The history shows the same state as the commit's details.
            if let Ok(Some(p)) = &found
                && let Some(status) = p.status
            {
                let status = CommitStatus { status, id: p.id };
                let mut one = CommitPipelines::default();
                one.commits.insert(sha.clone(), status);
                take_recent(ctx.recent_pipelines, id.clone(), one, false);
            }
            let key = (id, sha);
            if ctx
                .commit_pipelines
                .with_untracked(|m| m.get(&key) != Some(&found))
            {
                ctx.commit_pipelines.update(|m| {
                    m.insert(key, found);
                });
            }
        }
        forge::Detail::Avatar(host, email, path) => {
            let key = picture_key(&host, &email);
            if ctx.pictures.with_untracked(|m| m.get(&key) != Some(&path)) {
                ctx.pictures.update(|m| {
                    m.insert(key, path);
                });
            }
        }
    }
}

/// Keeps the open project on disk, so the next launch opens it, and
/// asks for what its title bar and branches need from the server.
fn remember_open(ctx: &Ctx) {
    let ctx = ctx.clone();
    effect(move || {
        let Some(id) = ctx.open.get() else { return };
        untracked(|| {
            data::save_last_project(&id);
            // Only once it stays open: moving through the list with the
            // arrows opens every project on the way.
            {
                let (ctx, id) = (ctx.clone(), id.clone());
                set_timeout(Duration::from_millis(1500), move || {
                    if ctx
                        .open
                        .with_untracked(|o| o.as_deref() == Some(id.as_str()))
                    {
                        let list = ctx.recent.with_untracked(|r| data::with_recent(r, &id));
                        data::save_recent(&list);
                        ctx.recent.set(list);
                    }
                });
            }
            ctx.read_open.borrow_mut().clear();
            if let Some(p) = ctx.project(&id) {
                ctx.ask_visibility(&p);
                if ctx.mrs.with_untracked(|m| m.contains_key(&id)) {
                    ctx.read_open_project();
                } else {
                    ctx.refresh_project(&p);
                }
            }
        });
    });
}

/// The right side when no project is open: a calm line.
fn nothing_open(ctx: &Ctx) -> View {
    let (projects, progress) = (ctx.projects, ctx.progress);
    view()
        .flex_1()
        .child(
            view()
                .h(px(44.0))
                .flex_none()
                .border_b_1()
                .border_color(style::hairline())
                .window_drag(true),
        )
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .pb(px(44.0))
                .bg(c(BG))
                .child(
                    text(move || {
                        if !progress.get().loaded {
                            String::new()
                        } else if projects.with(Vec::is_empty) {
                            "No projects yet. Drop a repository on this window to add it."
                                .to_owned()
                        } else {
                            "Pick a project on the left.".to_owned()
                        }
                    })
                    .text_size(px(13.0))
                    .text_color(c(DIM)),
                ),
        )
}

/// While files are dragged over the window: a frame over the content, and
/// what a drop does.
fn drop_overlay(ctx: &Ctx) -> AnyElement {
    let dragging = ctx.dragging;
    // The add sheet has its own place to drop.
    let sheets = ctx.sheets;
    dynamic(move || {
        (dragging.get() && !sheets.adding()).then(|| {
            view()
                .absolute()
                .top(px(52.0))
                .left(px(8.0))
                .right(px(8.0))
                .bottom(px(8.0))
                .items_center()
                .justify_center()
                .rounded(px(12.0))
                .border_1()
                .border_color(ca(ACCENT, 0.55))
                .bg(rgb(BG).opacity(0.72))
                .pointer_events(PointerEvents::None)
                .child(label(
                    "Drop a repository, or a folder that holds repositories",
                    14.0,
                    FG2,
                ))
        })
    })
}

/// The message of `ctx.tell`, low in the window.
fn notice(ctx: &Ctx) -> AnyElement {
    let notice = ctx.notice;
    dynamic(move || {
        notice.get().map(|text| {
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(20.0))
                .items_center()
                .pointer_events(PointerEvents::None)
                .child(
                    view()
                        .py(px(7.0))
                        .px(px(14.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(white_a(0.10))
                        .bg(c(FIELD))
                        .test_id("notice")
                        .child(label(text, 13.0, FG2)),
                )
        })
    })
}

fn apply(ctx: &Ctx, events: Vec<Event>, started: Instant) {
    let mut refresh = false;
    batch(|| {
        for e in events {
            match e {
                Event::Scanned(list) => {
                    let mut ps = ctx.projects.get_untracked();
                    if data::merge(&mut ps, list) {
                        ctx.projects.set(ps);
                    }
                    ctx.progress.set(Progress {
                        loaded: true,
                        done: true,
                    });
                    ctx.projects
                        .with_untracked(|ps| ps.iter().for_each(|p| ctx.index_commits(p)));
                    refresh = true;
                    log::info!(
                        "{} projects on screen {} ms after start",
                        ctx.projects.with_untracked(Vec::len),
                        started.elapsed().as_millis()
                    );
                }
                Event::Changed(p) => {
                    let p = *p;
                    log::debug!("{} reloaded", p.name);
                    let (moved, new_head) = ctx.projects.with_untracked(|ps| {
                        let old = ps.iter().find(|old| old.id == p.id);
                        (
                            old.is_none_or(|old| forge::refs_moved(old, &p)),
                            old.is_none_or(|old| old.last_commit != p.last_commit),
                        )
                    });
                    if new_head {
                        ctx.index_commits(&p);
                    }
                    if moved {
                        ctx.refresh_project(&p);
                    }
                    ctx.last_change.set(Some(now()));
                    // The files under an equal project may still have changed:
                    // the open screen reads them again, and keeps what is equal.
                    ctx.reloads
                        .update(|r| *r.entry(p.id.clone()).or_default() += 1);
                    let same = ctx.projects.with_untracked(|ps| ps.contains(&p));
                    if !same {
                        ctx.projects
                            .update(|ps| match ps.iter_mut().find(|old| old.id == p.id) {
                                Some(old) => *old = p,
                                None => ps.push(p),
                            });
                    }
                }
                Event::Added(p) => {
                    let p = *p;
                    if ctx.project(&p.id).is_none() {
                        ctx.index_commits(&p);
                        ctx.projects.update(|ps| ps.push(p));
                    }
                }
                Event::Removed(id) => {
                    let _ = ctx.indexer.send(search::IndexJob::Drop(id.clone()));
                    ctx.last_change.set(Some(now()));
                    ctx.projects.update(|ps| ps.retain(|p| p.id != id));
                }
            }
        }
    });
    if refresh {
        ctx.refresh_merge_requests();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(sha: &str, status: PipelineStatus, id: Option<u64>) -> CommitPipelines {
        let mut out = CommitPipelines::default();
        out.commits
            .insert(sha.to_owned(), CommitStatus { status, id });
        out
    }

    #[test]
    fn the_same_list_keeps_the_checks_of_other_tools() {
        use PipelineStatus::{Failed, Passed, Running};
        let kept = |before, now, known, id| {
            let mut found = one("a", now, id);
            keep_other_checks(
                &mut found,
                &one("a", before, id),
                Some(&one("a", known, id)),
            );
            found.commits.is_empty()
        };
        assert!(kept(Passed, Passed, Failed, None));
        // The runs changed, the commit was still running, or it is GitLab.
        assert!(!kept(Failed, Passed, Failed, None));
        assert!(!kept(Passed, Passed, Running, None));
        assert!(!kept(Passed, Passed, Failed, Some(3)));
    }

    #[test]
    fn a_new_list_forgets_what_was_running() {
        use PipelineStatus::{Passed, Pending, Running};
        let mut known = one("a", Running, Some(1));
        known.commits.extend(one("b", Pending, None).commits);
        known.commits.extend(one("c", Passed, Some(3)).commits);
        drop_running(&mut known);
        assert_eq!(known, one("c", Passed, Some(3)));
    }

    #[test]
    fn a_merge_request_gives_its_commit_the_newest_state() {
        use PipelineStatus::{Failed, Passed};
        let state = |listed, head| {
            let mut found = one("a", Passed, listed);
            add_heads(&mut found, &[merge_request("a", Failed, head)]);
            found.commits["a"].status
        };
        assert_eq!(state(Some(5), Some(6)), Failed);
        assert_eq!(state(Some(7), Some(6)), Passed);
        assert_eq!(state(None, None), Failed);
    }

    fn merge_request(sha: &str, status: PipelineStatus, id: Option<u64>) -> MergeRequest {
        MergeRequest {
            forge: gitublo_core::RemoteKind::GitLab,
            number: 1,
            title: String::new(),
            description: String::new(),
            url: String::new(),
            source_branch: "feat/x".to_owned(),
            target_branch: "main".to_owned(),
            from_fork: false,
            draft: false,
            author: String::new(),
            merge_status: gitublo_core::MergeStatus::Unknown,
            pipeline: Some(status),
            pipeline_id: id,
            pipeline_url: None,
            sha: Some(sha.to_owned()),
            updated_at: 0,
        }
    }
}
