//! Gitublo's UI: the dashboard of every repository and the project screen.

mod dashboard;
pub mod data;
mod first_run;
mod forge;
mod icons;
mod keys;
mod merge_requests;
mod project;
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

use crate::data::{CacheStore, Event, MergeRequests, Prefs};
use crate::style::{BG, FG, c, now};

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
    pub query: Signal<String>,
    pub sort: Signal<usize>,
    /// Open merge requests by project id. Empty for hosts whose CLI is not set up.
    pub mrs: Signal<MergeRequests>,
    forge: Sender<forge::Request>,
    /// The current scan's cache, which keeps the merge requests too.
    store: Rc<RefCell<Option<Arc<CacheStore>>>>,
    /// What the project about to open shows first: a card of "Needs attention"
    /// opens the merge request it is about.
    pub focus: Rc<RefCell<Option<Focus>>>,
    /// The project selected with the arrow keys in the dashboard, by id.
    pub selected: Signal<Option<String>>,
    pub search_field: ElementRef,
    /// The list of shortcuts shows.
    pub help: Signal<bool>,
}

/// A merge request to show when its project opens.
#[derive(Clone)]
pub(crate) struct Focus {
    pub branch: String,
    pub number: u64,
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
        if roots.is_empty() {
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
        let mut rx = data::start(roots, options, store);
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
        query: signal(String::new()),
        sort: signal(0),
        mrs: signal(MergeRequests::new()),
        forge: forge_tx,
        store: Rc::new(RefCell::new(None)),
        focus: Rc::new(RefCell::new(None)),
        selected: signal(None),
        search_field: element_ref(),
        help: signal(false),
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
        view()
            .flex_1()
            .bg(c(BG))
            .text_color(c(FG))
            .child(dynamic(move || {
                if ctx.roots.with(Vec::is_empty) {
                    return first_run::first_run(&ctx);
                }
                match ctx.open.get() {
                    Some(id) => project::project_screen(&ctx, &id),
                    None => dashboard::dashboard(&ctx),
                }
            }))
            .child(help)
    };
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(44.0));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
    app_window()
        .id("main")
        .restore_bounds(true)
        .attributes(attributes)
        .content(content)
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
                    refresh = true;
                    log::info!(
                        "{} projects on screen {} ms after start",
                        ctx.projects.with_untracked(Vec::len),
                        started.elapsed().as_millis()
                    );
                }
                Event::Changed(p) => {
                    let p = *p;
                    let moved = ctx.projects.with_untracked(|ps| {
                        ps.iter()
                            .find(|old| old.id == p.id)
                            .is_none_or(|old| forge::refs_moved(old, &p))
                    });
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
                Event::Removed(id) => {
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
