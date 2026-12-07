//! Gitublo's UI: the dashboard of every repository and the project screen.

mod adding;
mod dashboard;
pub mod data;
mod first_run;
mod forge;
mod icons;
mod keys;
mod merge_requests;
mod palette;
mod project;
mod search;
mod style;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gitublo_core::Project;
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

use crate::data::{CacheStore, Event, Loader, MergeRequests, Prefs};
use crate::style::{ACCENT, BG, FG, FG2, FIELD, c, ca, now, white_a};
use crate::widgets::label;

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
    pub roots: Signal<Vec<PathBuf>>,
    /// Counts the scans started: a scan's events stop landing once a newer one starts.
    scans: Rc<Cell<u64>>,
    /// The project to open once it has loaded, for screenshots and tests.
    start_on: Rc<RefCell<Option<String>>>,
    /// The open project's id.
    pub open: Signal<Option<String>>,
    /// Unix seconds of the last change the watcher reported.
    pub last_change: Signal<Option<i64>>,
    /// How many times the watcher reloaded each project, by id. A reload can
    /// bring an equal `Project` while the files under it still changed.
    pub reloads: Signal<HashMap<String, u64>>,
    /// Moves every 30 seconds, so "2 min ago" texts stay true.
    pub tick: Signal<u64>,
    // The dashboard's filters live here so they survive opening a project.
    pub filter: Signal<dashboard::Filter>,
    /// The projects the palette's query matches: the dashboard shows only
    /// these while it is open. None: no query.
    pub matches: Signal<Option<Rc<Vec<String>>>>,
    pub sort: Signal<usize>,
    /// Open merge requests by project id. Empty for hosts without a token.
    pub mrs: Signal<MergeRequests>,
    forge: Sender<forge::Request>,
    /// The current scan's cache, which keeps the merge requests too.
    store: Rc<RefCell<Option<Arc<CacheStore>>>>,
    /// What the project about to open shows first: a card of "Needs attention"
    /// opens the merge request it is about.
    pub focus: Rc<RefCell<Option<Focus>>>,
    /// The project selected with the arrow keys in the dashboard, by id.
    pub selected: Signal<Option<String>>,
    /// The list of shortcuts shows.
    pub help: Signal<bool>,
    /// The running loader, told of the projects the user adds or removes.
    loader: Rc<RefCell<Option<Loader>>>,
    /// A short message at the bottom of the window, gone after a few seconds.
    pub notice: Signal<Option<String>>,
    notices: Rc<Cell<u64>>,
    /// Files are dragged over the window.
    pub dragging: Signal<bool>,
    /// A project to select and scroll to once the dashboard shows it.
    pub reveal: Signal<Option<String>>,
    /// The command palette shows.
    pub palette: Signal<bool>,
    /// The recent commits of every project, which the palette searches.
    pub commit_index: search::CommitIndex,
    indexer: Sender<search::IndexJob>,
    /// What the open project screen lets the palette change.
    pub screen: Rc<RefCell<Option<project::Controls>>>,
}

/// What the project about to open shows first.
#[derive(Clone)]
pub(crate) enum Focus {
    MergeRequest { branch: String, number: u64 },
    Worktree(PathBuf),
    Commit(String),
}

impl Ctx {
    /// Changes the prefs and writes them to disk: only user actions call this.
    pub fn edit_prefs(&self, f: impl FnOnce(&mut Prefs)) {
        self.prefs.update(f);
        self.prefs.with_untracked(data::save_prefs);
        dashboard::leave_empty_hidden(self);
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
                    .filter_map(forge::Target::of)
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

    pub fn selected_id(&self) -> Option<String> {
        self.selected.get_untracked()
    }

    /// Searches `roots` from now on, and keeps them in the config file.
    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        let mut roots = roots;
        roots.sort();
        roots.dedup();
        self.edit_prefs(|p| p.roots.clone_from(&roots));
        self.filter.set(dashboard::Filter::All);
        // The effect in `App` starts the scan.
        self.roots.set(roots);
    }

    /// Shows the cached list of the current roots, then scans them again.
    /// A scan already running is dropped, and its loader thread stops.
    fn start_scan(&self) {
        let started = Instant::now();
        let generation = self.scans.get() + 1;
        self.scans.set(generation);
        let roots = self.roots.get_untracked();
        let extra = self.prefs.with_untracked(Prefs::added_projects);
        if roots.is_empty() && extra.is_empty() {
            return;
        }
        // Small and read before the first frame, so the list and the cards show at once.
        let cached = data::load_cache(&roots);
        if let Some((list, _)) = &cached {
            log::info!(
                "{} cached projects read {} ms after start",
                list.len(),
                started.elapsed().as_millis()
            );
        }
        let loaded = cached.is_some();
        let (list, mrs) = cached.unwrap_or_default();
        let store = Arc::new(CacheStore::new(roots.clone(), mrs.clone()));
        *self.store.borrow_mut() = Some(store.clone());
        batch(|| {
            self.progress.set(Progress {
                loaded,
                done: false,
            });
            self.projects.set(list);
            self.mrs.set(mrs);
        });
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
                let name = ctx.start_on.borrow().clone();
                if let Some(name) = name {
                    let found = ctx.projects.with_untracked(|ps| {
                        ps.iter()
                            .find(|p| name.is_empty() || p.name == name)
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
}

const NOTICE_FOR: Duration = Duration::from_secs(4);

/// The root: the dashboard, or a project once one is open.
#[component]
pub fn App() -> impl IntoElement {
    if let Ok(tokens) = nsh_base::tokens_of(Some(include_str!("theme.json"))) {
        set_tokens(tokens);
    }
    let prefs = data::load_prefs();
    let roots = data::roots(&prefs);
    // GITUBLO_SCREEN=project opens GITUBLO_PROJECT (or the first project) once
    // it has loaded, for screenshots and tests.
    let start_on: Option<String> = match std::env::var("GITUBLO_SCREEN").as_deref() {
        Ok("project") => Some(std::env::var("GITUBLO_PROJECT").unwrap_or_default()),
        _ => None,
    };
    let (forge_tx, mut forge_rx) = forge::start();
    let (indexer, commit_index) = search::start_index();
    let ctx = Ctx {
        progress: signal(Progress::default()),
        projects: signal(Vec::new()),
        prefs: signal(prefs),
        roots: signal(roots),
        scans: Rc::new(Cell::new(0)),
        start_on: Rc::new(RefCell::new(start_on)),
        open: signal(None),
        last_change: signal(None),
        reloads: signal(HashMap::new()),
        tick: signal(0),
        filter: signal(dashboard::Filter::All),
        matches: signal(None),
        sort: signal(0),
        mrs: signal(MergeRequests::new()),
        forge: forge_tx,
        store: Rc::new(RefCell::new(None)),
        focus: Rc::new(RefCell::new(None)),
        selected: signal(None),
        help: signal(false),
        loader: Rc::new(RefCell::new(None)),
        notice: signal(None),
        notices: Rc::new(Cell::new(0)),
        dragging: signal(false),
        reveal: signal(None),
        palette: signal(false),
        commit_index,
        indexer,
        screen: Rc::new(RefCell::new(None)),
    };
    keys::menu(&ctx);
    keys::bind(&ctx);
    {
        let mrs = ctx.mrs;
        spawn(async move {
            while let Some(fetched) = forge_rx.recv().await {
                mrs.update(|m| m.extend(fetched));
            }
        });
    }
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
            ctx.roots.with(|_| ());
            untracked(|| ctx.start_scan());
        });
    }
    let content = move || {
        let ctx = ctx.clone();
        let help = keys::help_overlay(&ctx);
        let palette = palette::overlay(&ctx);
        let (overlay, notice) = (drop_overlay(&ctx), notice(&ctx));
        let dragging = ctx.dragging;
        let on_drop = ctx.clone();
        view()
            .flex_1()
            .bg(c(BG))
            .text_color(c(FG))
            .on_file_drag_enter(move || dragging.set(true))
            .on_file_drag_leave(move || dragging.set(false))
            .on_file_drop(move |e: &FileDropEvent| {
                dragging.set(false);
                adding::dropped(&on_drop, &e.uris);
            })
            .child(dynamic(move || {
                let nothing_added = ctx.prefs.with(|p| p.projects.is_empty());
                if ctx.roots.with(Vec::is_empty) && nothing_added {
                    return first_run::first_run(&ctx);
                }
                match ctx.open.get() {
                    Some(id) => project::project_screen(&ctx, &id),
                    None => dashboard::dashboard(&ctx),
                }
            }))
            .child(overlay)
            .child(notice)
            .child(palette)
            .child(help)
    };
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(44.0));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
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

/// While files are dragged over the window: a frame over the content, and
/// what a drop does.
fn drop_overlay(ctx: &Ctx) -> AnyElement {
    let dragging = ctx.dragging;
    dynamic(move || {
        dragging.get().then(|| {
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
                    if moved
                        && let Some(target) = forge::Target::of(&p)
                        && let Some(store) = ctx.store.borrow().clone()
                    {
                        let _ = ctx.forge.send(forge::Request::One(target, store));
                    }
                    ctx.last_change.set(Some(now()));
                    ctx.reloads
                        .update(|r| *r.entry(p.id.clone()).or_default() += 1);
                    ctx.projects
                        .update(|ps| match ps.iter_mut().find(|old| old.id == p.id) {
                            Some(old) => *old = p,
                            None => ps.push(p),
                        });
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
        dashboard::leave_empty_hidden(ctx);
    });
    if refresh {
        ctx.refresh_merge_requests();
    }
}
