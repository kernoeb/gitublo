//! The sheets that add folders and repositories, and the one that lists
//! what Gitublo watches. Only the top sheet of the stack shows.

use std::path::{Path, PathBuf};

use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use nsh_icon_lucide::Lucide;

use crate::Ctx;
use crate::adding::{Found, classify, path_of_uri};
use crate::data;
use crate::folders::{self, canonical, par_map};
use crate::style::{
    ACCENT, DIM, FAINT, FG, FG2, GREY, MONO, c, ca, hairline, now, plural, tilde, white_a,
};
use crate::widgets::{label, mono, tile};

/// Folders people often keep their code in, under the home folder.
const SUGGESTED: &[&str] = &[
    "code",
    "Code",
    "workspace",
    "Workspace",
    "projects",
    "Projects",
    "src",
    "dev",
    "Developer",
    "git",
    "repos",
    "WebstormProjects",
    "IdeaProjects",
    "RustroverProjects",
    "PycharmProjects",
    "GolandProjects",
    "CLionProjects",
    "PhpstormProjects",
    "AndroidStudioProjects",
    "go/src",
    "Documents",
    "Documents/GitHub",
    "Documents/Code",
];

/// "Recent" means changed in the last 30 days.
const RECENT_SECONDS: i64 = 30 * 86_400;

pub const SHEET_BG: u32 = 0x22_23_28;
const DISABLED_FG: u32 = 0x5d_5e_66;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    Add,
    Recent,
    Watched,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Watch the whole folder.
    All,
    /// Add only its repositories changed lately, one by one.
    Recent,
}

/// A suggested folder.
#[derive(Clone, Debug, PartialEq)]
struct Folder {
    path: PathBuf,
    /// None while counting.
    repos: Option<Vec<PathBuf>>,
    /// Its repositories changed lately, with when. None while looking.
    changed: Option<Vec<(PathBuf, i64)>>,
    /// Gitublo already searches it.
    added: bool,
    on: bool,
    mode: Mode,
}

/// A folder or repository the user dropped or chose.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    path: PathBuf,
    /// A folder of repositories and how many it holds; None: one repository.
    folder: Option<usize>,
}

/// The sheets' state. It lives as long as the app, so going back from the
/// recent list finds the add sheet as the user left it.
#[derive(Clone, Copy)]
pub struct Sheets {
    stack: Signal<Vec<Sheet>>,
    folders: Signal<Vec<Folder>>,
    pending: Signal<Vec<Pending>>,
    /// The repositories of the watched folders changed lately. None while looking.
    in_roots: Signal<Option<Vec<(PathBuf, i64)>>>,
    /// Recent repositories the user unticked.
    recent_off: Signal<Vec<PathBuf>>,
    /// Moves each time the add sheet opens: the search starts again.
    generation: Signal<u64>,
}

impl Sheets {
    pub fn new() -> Sheets {
        Sheets {
            stack: signal(Vec::new()),
            folders: signal(Vec::new()),
            pending: signal(Vec::new()),
            in_roots: signal(None),
            recent_off: signal(Vec::new()),
            generation: signal(0),
        }
    }

    /// The add sheet or its recent list shows: a drop goes there.
    pub fn adding(self) -> bool {
        self.stack
            .with(|s| matches!(s.last(), Some(Sheet::Add | Sheet::Recent)))
    }

    /// A sheet covers the window.
    pub fn any(self) -> bool {
        self.stack.with_untracked(|s| !s.is_empty())
    }

    pub fn open(self, sheet: Sheet) {
        if sheet == Sheet::Add {
            self.reset();
        }
        self.stack.update(|s| s.push(sheet));
    }

    fn reset(self) {
        batch(|| {
            self.pending.set(Vec::new());
            self.recent_off.set(Vec::new());
            self.generation.update(|g| *g += 1);
        });
    }

    /// Closes `sheet` when it is the one on top.
    pub fn close(self, sheet: Sheet) {
        self.stack.update(|s| {
            if s.last() == Some(&sheet) {
                s.pop();
            }
        });
    }

    fn back(self) {
        self.stack.update(|s| {
            s.pop();
        });
    }

    /// Closes the recent list and the add sheet under it.
    fn close_adding(self) {
        self.stack
            .update(|s| s.retain(|x| !matches!(x, Sheet::Add | Sheet::Recent)));
    }
}

/// Nothing is watched yet: the add sheet is the whole window, and cannot be cancelled.
fn first_time(ctx: &Ctx) -> bool {
    ctx.roots.with(Vec::is_empty) && ctx.prefs.with(|p| p.projects.is_empty())
}

/// The top sheet, over the dimmed window.
pub fn overlay(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    let top = {
        let ctx = ctx.clone();
        computed(move || {
            let first = first_time(&ctx);
            ctx.sheets
                .stack
                .with(|s| s.last().copied())
                .or(first.then_some(Sheet::Add))
        })
    };
    dynamic(move || {
        let sheet = top.get()?;
        let body = match sheet {
            Sheet::Add => add_sheet(&ctx),
            Sheet::Recent => recent_sheet(&ctx),
            Sheet::Watched => crate::watched::watched_sheet(&ctx),
        };
        Some(frame(body))
    })
}

/// The dim layer and the sheet's box, centred with room above it.
pub fn frame(body: View) -> View {
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
        .items_center()
        .justify_center()
        .pt(px(80.0))
        .pb(px(48.0))
        .bg(rgb(0).opacity(0.5))
        // Presses on the dim layer go nowhere: a sheet closes with its buttons.
        .on_press(|| {})
        .child(
            view()
                .w(px(640.0))
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(white_a(0.12))
                .bg(c(SHEET_BG))
                .overflow_hidden()
                .child(body),
        )
}

/// A sheet's title and the line under it.
pub fn heading(title: &str, line: impl IntoReactive<SharedString>) -> View {
    view()
        .gap(px(4.0))
        .child(label(title.to_owned(), 15.0, FG).font_weight(FontWeight::SEMIBOLD))
        .child(text(line).text_size(px(12.0)).text_color(c(DIM)))
}

/// A section heading with its hint: "Suggested folders  Found on this Mac".
pub fn section_title(title: &str, hint: &str) -> View {
    view()
        .flex_row()
        .items_baseline()
        .gap(px(8.0))
        .child(label(title.to_owned(), 12.0, FG2).font_weight(FontWeight::SEMIBOLD))
        .child(label(hint.to_owned(), 11.0, FAINT))
}

/// A grey button with its key cap.
pub fn button(text_: &str, keys: Option<&str>, id: &'static str, on: impl Fn() + 'static) -> View {
    let b = view()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(white_a(0.10))
        .bg(white_a(0.07))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(white_a(0.12)))
        .role(AccessibilityRole::Button)
        .test_id(id)
        .on_press(on)
        .child(label(text_.to_owned(), 13.0, FG).font_weight(FontWeight::MEDIUM));
    match keys {
        Some(k) => b.child(cap(k, false)),
        None => b,
    }
}

/// The blue button that ends the sheet; dimmed while it has nothing to do.
pub fn primary(
    text_: impl Fn() -> String + 'static,
    enabled: impl Fn() -> bool + Copy + 'static,
    keys: &str,
    id: &'static str,
    on: impl Fn() + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(move || ca(ACCENT, if enabled() { 1.0 } else { 0.35 }))
        .cursor(Cursor::Pointer)
        .role(AccessibilityRole::Button)
        .disabled(move || !enabled())
        .test_id(id)
        .on_press(on)
        .child(
            text(text_)
                .text_size(px(13.0))
                .text_color(c(0xff_ff_ff))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(cap(keys, true))
}

/// A key cap; on the blue button it is white.
fn cap(keys: &str, on_blue: bool) -> Text {
    // The mockups spell Escape out: its symbol is little known.
    let words = if keys == "escape" {
        "Esc".to_owned()
    } else {
        key_label(keys)
    };
    text(words)
        .flex_none()
        .text_size(px(11.0))
        .text_color(if on_blue { white_a(0.85) } else { c(DIM) })
        .font_weight(FontWeight::MEDIUM)
        .px(px(4.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(if on_blue {
            white_a(0.35)
        } else {
            white_a(0.12)
        })
}

/// A small blue box with a tick, or an empty one.
fn checkbox(on: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .flex_none()
        .size(px(14.0))
        .rounded(px(4.0))
        .items_center()
        .justify_center()
        .border(px(1.5))
        .border_color(move || if on() { c(ACCENT) } else { white_a(0.3) })
        .bg(move || if on() { c(ACCENT) } else { white_a(0.0) })
        .child(dynamic(move || {
            on().then(|| {
                svg(Lucide::Check.src_with_stroke_width(3.5))
                    .size(px(11.0))
                    .text_color(c(0xff_ff_ff))
            })
        }))
}

fn icon(glyph: impl IntoReactive<nsh_core::element::ImageSrc>, size: f32, color: u32) -> Svg {
    svg(glyph).size(px(size)).text_color(c(color))
}

/// A list row: full width, a hairline under it, a soft wash on hover.
fn row(height: f32) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(height))
        .px(px(24.0))
        .border_b_1()
        .border_color(white_a(0.05))
}

/// Starts the search of the suggested folders each time the add sheet opens.
/// An effect of the root: a closing sheet must not stop it, and a new
/// opening drops the search before it.
pub fn find_suggestions(ctx: &Ctx) {
    let ctx = ctx.clone();
    effect(move || {
        let generation = ctx.sheets.generation.get();
        // At launch, only a first run needs suggestions.
        if generation == 0 && !untracked(|| first_time(&ctx)) {
            return;
        }
        let ctx = ctx.clone();
        untracked(move || search(&ctx));
    });
}

/// The suggested folders that exist, with the real case of their names.
fn existing_suggestions() -> Vec<PathBuf> {
    let home = data::home();
    if home.as_os_str().is_empty() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for name in SUGGESTED {
        let path = home.join(name);
        let Some(parent) = path.parent() else {
            continue;
        };
        let Some(leaf) = path.file_name() else {
            continue;
        };
        // On a case-insensitive disk "Code" opens "code": only the name the
        // folder really has counts.
        let real = std::fs::read_dir(parent)
            .is_ok_and(|entries| entries.flatten().any(|e| e.file_name() == leaf));
        if real && path.is_dir() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn search(ctx: &Ctx) {
    let sheets = ctx.sheets;
    let default = ctx.prefs.with_untracked(|p| p.depth);
    let roots = ctx.roots.get_untracked();
    let known: Vec<PathBuf> = roots.iter().map(|r| canonical(&r.path)).collect();
    let paths = existing_suggestions();
    batch(|| {
        sheets.in_roots.set(None);
        sheets.folders.set(
            paths
                .iter()
                .map(|p| Folder {
                    path: p.clone(),
                    repos: None,
                    changed: None,
                    added: known.contains(&canonical(p)),
                    on: false,
                    mode: Mode::All,
                })
                .collect(),
        );
    });
    spawn(async move {
        // Counts first, one folder at a time, so each shows as soon as it is known.
        for path in paths {
            let p = path.clone();
            let Ok(repos) = blocking(move || gitublo_core::discover(&[p], default)).await else {
                return;
            };
            sheets.folders.update(|fs| {
                if repos.is_empty() {
                    fs.retain(|f| f.path != path);
                } else if let Some(f) = fs.iter_mut().find(|f| f.path == path) {
                    f.repos = Some(repos);
                }
            });
        }
        let lists: Vec<(PathBuf, Vec<PathBuf>)> = sheets.folders.with_untracked(|fs| {
            fs.iter()
                .map(|f| (f.path.clone(), f.repos.clone().unwrap_or_default()))
                .collect()
        });
        let since = now() - RECENT_SECONDS;
        for (path, repos) in lists {
            let Ok(changed) = blocking(move || changed_since(&repos, since)).await else {
                return;
            };
            sheets.folders.update(|fs| {
                if let Some(f) = fs.iter_mut().find(|f| f.path == path) {
                    f.changed = Some(changed);
                }
            });
        }
        let Ok(changed) = blocking(move || {
            let repos = data::discover(&roots, default);
            changed_since(&repos, since)
        })
        .await
        else {
            return;
        };
        sheets.in_roots.set(Some(changed));
    });
}

/// The repositories among `repos` changed since `since`, with when.
fn changed_since(repos: &[PathBuf], since: i64) -> Vec<(PathBuf, i64)> {
    par_map(repos, |r| (r.clone(), gitublo_core::last_change(r)))
        .into_iter()
        .filter_map(|(r, t)| t.filter(|t| *t >= since).map(|t| (r, t)))
        .collect()
}

/// Whether Gitublo shows the repository at `path` already.
fn watched(ctx: &Ctx, path: &Path) -> bool {
    ctx.project(&path.to_string_lossy()).is_some() || ctx.prefs.with(|p| p.is_added(path))
}

/// A folder's repositories changed lately that Gitublo does not show yet.
fn fresh_changed(ctx: &Ctx, f: &Folder) -> Option<Vec<(PathBuf, i64)>> {
    f.changed.as_ref().map(|list| {
        list.iter()
            .filter(|(p, _)| !watched(ctx, p))
            .cloned()
            .collect()
    })
}

/// Every recent repository not shown yet, newest first. None while looking.
fn recent_list(ctx: &Ctx) -> Option<Vec<(PathBuf, i64)>> {
    let sheets = ctx.sheets;
    let mut all: Vec<(PathBuf, i64)> = Vec::new();
    let mut looking = false;
    sheets.folders.with(|fs| {
        for f in fs.iter().filter(|f| !f.added) {
            match fresh_changed(ctx, f) {
                Some(list) => all.extend(list),
                None => looking = true,
            }
        }
    });
    match sheets.in_roots.get() {
        Some(list) => all.extend(list.into_iter().filter(|(p, _)| !watched(ctx, p))),
        None => looking = true,
    }
    if looking && all.is_empty() {
        return None;
    }
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all.dedup_by(|a, b| a.0 == b.0);
    Some(all)
}

/// What the add button adds: folders to watch and single repositories.
fn selection(ctx: &Ctx) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let sheets = ctx.sheets;
    let mut roots = Vec::new();
    let mut repos = Vec::new();
    sheets.pending.with(|ps| {
        for p in ps {
            match p.folder {
                Some(_) => roots.push(p.path.clone()),
                None => repos.push(p.path.clone()),
            }
        }
    });
    sheets.folders.with(|fs| {
        for f in fs.iter().filter(|f| f.on && !f.added) {
            match f.mode {
                Mode::All => roots.push(f.path.clone()),
                Mode::Recent => repos.extend(
                    fresh_changed(ctx, f)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(p, _)| p),
                ),
            }
        }
    });
    (roots, repos)
}

/// "Add 1 folder and 2 repositories".
fn add_label(folders: usize, repos: usize) -> String {
    let mut parts = Vec::new();
    if folders > 0 {
        parts.push(plural(folders, "folder", "folders"));
    }
    if repos > 0 {
        parts.push(plural(repos, "repository", "repositories"));
    }
    if parts.is_empty() {
        "Add".to_owned()
    } else {
        format!("Add {}", parts.join(" and "))
    }
}

/// Adds what the user dropped on the add sheet to its list.
pub fn dropped(ctx: &Ctx, uris: &[String]) {
    let paths: Vec<PathBuf> = uris.iter().filter_map(|u| path_of_uri(u)).collect();
    take(ctx, paths);
}

/// Sorts `paths` into repositories and folders of repositories, and lists them.
fn take(ctx: &Ctx, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let depth = ctx.prefs.with_untracked(|p| p.depth);
    let ctx = ctx.clone();
    spawn(async move {
        let Ok(found) = blocking(move || {
            paths
                .iter()
                .map(|p| match classify(p, depth) {
                    Found::Root(r) => {
                        let n = gitublo_core::discover(std::slice::from_ref(&r), depth).len();
                        (Found::Root(r), n)
                    }
                    other => (other, 0),
                })
                .collect::<Vec<_>>()
        })
        .await
        else {
            return;
        };
        let known: Vec<PathBuf> = ctx
            .roots
            .with_untracked(|rs| rs.iter().map(|r| canonical(&r.path)).collect());
        let mut nothing = Vec::new();
        let mut already = Vec::new();
        let mut fresh = Vec::new();
        for (f, count) in found {
            let (path, folder) = match f {
                Found::Project(p) => (p, None),
                Found::Root(p) => (p, Some(count)),
                Found::Nothing(name) => {
                    nothing.push(name);
                    continue;
                }
            };
            let shown = match folder {
                Some(_) => known.contains(&path),
                None => untracked(|| watched(&ctx, &path)),
            };
            if shown {
                already.push(name_of(&path));
            } else {
                fresh.push(Pending { path, folder });
            }
        }
        if !nothing.is_empty() {
            ctx.tell(format!("No Git repository in {}", nothing.join(", ")));
        } else if !already.is_empty() {
            ctx.tell(format!("Gitublo already shows {}", already.join(", ")));
        }
        ctx.sheets.pending.update(|ps| {
            for p in fresh {
                if !ps.iter().any(|x| x.path == p.path) {
                    ps.push(p);
                }
            }
        });
    });
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Opens the system's folder picker; what the user picks joins the list.
fn choose(ctx: &Ctx) {
    let ctx = ctx.clone();
    let dialog = OpenDialog::folders()
        .multiple(true)
        .title("Add folders and repositories")
        .button_label("Add");
    spawn(async move {
        match pick_paths(dialog).await {
            Ok(Some(paths)) => take(&ctx, paths),
            Ok(None) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        }
    });
}

fn always() -> KeyOptions {
    KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    }
}

fn add_sheet(ctx: &Ctx) -> View {
    let sheets = ctx.sheets;
    let first = {
        let ctx = ctx.clone();
        computed(move || first_time(&ctx))
    };
    let counts = {
        let ctx = ctx.clone();
        computed(move || {
            let (roots, repos) = selection(&ctx);
            (roots.len(), repos.len())
        })
    };
    let submit = {
        let ctx = ctx.clone();
        move || {
            let (roots, repos) = untracked(|| selection(&ctx));
            if roots.is_empty() && repos.is_empty() {
                return;
            }
            sheets.back();
            folders::add(&ctx, roots, repos);
        }
    };
    let cancel = move || {
        if !untracked(|| first.get()) {
            sheets.back();
        }
    };
    on_key_with("escape", always(), move |_| {
        crate::keys::used_escape();
        cancel();
    });
    {
        let ctx = ctx.clone();
        on_key_with("mod+o", always(), move |_| choose(&ctx));
    }
    {
        let submit = submit.clone();
        on_key_with("mod+enter", always(), move |_| submit());
    }
    let enabled = move || counts.get() != (0, 0);
    view()
        .test_id("add-sheet")
        .min_h(px(0.0))
        .flex_shrink(1.0)
        .child(
            heading(
                "Add folders and repositories",
                "Gitublo shows every Git repository it finds inside a folder you add.",
            )
            .px(px(24.0))
            .pt(px(20.0))
            .pb(px(16.0)),
        )
        .child(drop_zone(ctx))
        .child(
            scroll()
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .child(pending_list(ctx))
                .child(recent_link(ctx))
                .child(suggestions(ctx)),
        )
        .child(
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .h(px(56.0))
                .px(px(24.0))
                .border_t_1()
                .border_color(hairline())
                .child(dynamic(move || {
                    (!first.get()).then(|| button("Cancel", Some("escape"), "add-cancel", cancel))
                }))
                .child(primary(
                    move || {
                        let (f, r) = counts.get();
                        add_label(f, r)
                    },
                    enabled,
                    "mod+enter",
                    "add-confirm",
                    submit,
                )),
        )
}

fn drop_zone(ctx: &Ctx) -> View {
    let dragging = ctx.dragging;
    let pick = ctx.clone();
    view()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(14.0))
        .mx(px(24.0))
        .h(px(76.0))
        .px(px(16.0))
        .rounded(px(10.0))
        .border_1()
        .border_dashed()
        .border_color(move || {
            if dragging.get() {
                c(ACCENT)
            } else {
                white_a(0.18)
            }
        })
        .bg(move || {
            if dragging.get() {
                ca(ACCENT, 0.08)
            } else {
                white_a(0.0)
            }
        })
        .test_id("drop-zone")
        .child(icon(Lucide::FolderPlus, 22.0, DIM))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    label("Drop folders or repositories here", 13.0, FG)
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(label("Or pick them in Finder.", 12.0, DIM)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(white_a(0.10))
                .bg(white_a(0.07))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.12)))
                .role(AccessibilityRole::Button)
                .test_id("choose-folders")
                .on_press(move || choose(&pick))
                .child(label("Choose…", 12.0, FG).font_weight(FontWeight::MEDIUM))
                .child(cap("mod+o", false)),
        )
}

/// What the user dropped or chose, ticked; a press on a row takes it off.
fn pending_list(ctx: &Ctx) -> AnyElement {
    let pending = ctx.sheets.pending;
    dynamic(move || {
        let list = pending.get();
        if list.is_empty() {
            return None;
        }
        Some(
            view()
                .mt(px(12.0))
                .border_t_1()
                .border_color(hairline())
                .child(
                    list.into_iter()
                        .map(|p| {
                            let path = p.path.clone();
                            let (glyph, fact) = match p.folder {
                                Some(n) => (
                                    icon(Lucide::Folder, 15.0, DIM).into_element(),
                                    plural(n, "repository", "repositories"),
                                ),
                                None => (
                                    tile(&name_of(&p.path), 16.0).into_element(),
                                    "Repository".to_owned(),
                                ),
                            };
                            row(40.0)
                                .cursor(Cursor::Pointer)
                                .hover(|s| s.bg(white_a(0.035)))
                                .role(AccessibilityRole::Checkbox)
                                .label(format!("Add {}", tilde(&p.path)))
                                .on_press(move || {
                                    pending.update(|ps| ps.retain(|x| x.path != path));
                                })
                                .child(checkbox(|| true))
                                .child(glyph)
                                .child(mono(tilde(&p.path), 12.0, FG))
                                .child(label(fact, 12.0, GREY))
                        })
                        .collect::<Vec<_>>(),
                ),
        )
    })
    .into_element()
}

fn recent_link(ctx: &Ctx) -> View {
    let sheets = ctx.sheets;
    let count = {
        let ctx = ctx.clone();
        computed(move || recent_list(&ctx).map(|l| l.len()))
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .mt(px(16.0))
        .py(px(10.0))
        .px(px(24.0))
        .border_t_1()
        .border_b_1()
        .border_color(hairline())
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(white_a(0.035)))
        .role(AccessibilityRole::Button)
        .test_id("add-recent")
        .on_press(move || sheets.stack.update(|s| s.push(Sheet::Recent)))
        .child(icon(Lucide::Clock, 18.0, ACCENT))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    label("Add only what you worked on this month", 13.0, FG)
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(move || match count.get() {
                        None => "Looking for projects changed in the last 30 days…".to_owned(),
                        Some(0) => "No project changed in the last 30 days".to_owned(),
                        Some(n) => format!(
                            "{} changed in the last 30 days, in the folders below",
                            plural(n, "project", "projects")
                        ),
                    })
                    .text_size(px(12.0))
                    .text_color(c(DIM)),
                ),
        )
        .child(icon(Lucide::ChevronRight, 12.0, DIM))
}

fn suggestions(ctx: &Ctx) -> View {
    let ctx = ctx.clone();
    let folders = ctx.sheets.folders;
    view()
        .child(
            section_title("Suggested folders", "Found on this Mac")
                .px(px(24.0))
                .pt(px(16.0))
                .pb(px(6.0)),
        )
        .child(
            view()
                .border_t_1()
                .border_color(hairline())
                .child(dynamic(move || {
                    let list = folders.get();
                    if list.is_empty() {
                        return row(40.0)
                            .child(label("No usual code folder in your home folder", 12.0, DIM))
                            .into_element();
                    }
                    view()
                        .child(
                            list.into_iter()
                                .map(|f| suggestion_row(&ctx, &f))
                                .collect::<Vec<_>>(),
                        )
                        .into_element()
                })),
        )
        .child(
            label(
                "All watches the whole folder, so new repositories appear on their own. Recent adds only the repositories changed in the last 30 days.",
                12.0,
                DIM,
            )
            .line_height(px(18.0))
            .px(px(24.0))
            .pt(px(12.0))
            .pb(px(18.0)),
        )
}

fn suggestion_row(ctx: &Ctx, f: &Folder) -> View {
    let folders = ctx.sheets.folders;
    let path = f.path.clone();
    let fact = match &f.repos {
        None => "Counting…".to_owned(),
        Some(r) => plural(r.len(), "repository", "repositories"),
    };
    let shown = tilde(&f.path);
    let id = format!("suggestion-{}", name_of(&f.path));
    if f.added {
        return row(40.0)
            .test_id(&id)
            .child(icon(Lucide::Check.src_with_stroke_width(2.4), 14.0, FAINT))
            .child(icon(Lucide::Folder, 15.0, DIM))
            .child(mono(shown, 12.0, DIM))
            .child(label(fact, 12.0, GREY))
            .child(view().flex_1())
            .child(label("Already added", 12.0, GREY));
    }
    let toggle = {
        let path = path.clone();
        move || {
            folders.update(|fs| {
                if let Some(x) = fs.iter_mut().find(|x| x.path == path) {
                    x.on = !x.on;
                }
            });
        }
    };
    let on = f.on;
    let mut r = row(40.0)
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(white_a(0.035)))
        .role(AccessibilityRole::Checkbox)
        .label(format!("Add {shown}"))
        .test_id(&id)
        .on_press(toggle)
        .child(checkbox(move || on))
        .child(icon(Lucide::Folder, 15.0, DIM))
        .child(mono(shown, 12.0, FG))
        .child(label(fact, 12.0, GREY))
        .child(view().flex_1());
    if f.on {
        let fresh = fresh_changed(ctx, f);
        r = r.child(mode_switch(folders, f, fresh.map(|l| l.len())));
    }
    r
}

/// "All 87 | Recent 9": what to add from a ticked folder.
fn mode_switch(folders: Signal<Vec<Folder>>, f: &Folder, recent: Option<usize>) -> View {
    let all = f.repos.as_ref().map_or(0, Vec::len);
    let set = |mode: Mode, path: PathBuf| {
        move || {
            folders.update(|fs| {
                if let Some(x) = fs.iter_mut().find(|x| x.path == path) {
                    x.mode = mode;
                }
            });
        }
    };
    let recent_on = f.mode == Mode::Recent && recent.is_some_and(|n| n > 0);
    let part = |words: String, on: bool, usable: bool, id: String| {
        view()
            .h(px(22.0))
            .px(px(9.0))
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(if on { white_a(0.12) } else { white_a(0.0) })
            .cursor(if usable {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .role(AccessibilityRole::Radio)
            .disabled(!usable)
            .test_id(&id)
            .child(
                label(
                    words,
                    12.0,
                    if on {
                        FG
                    } else if usable {
                        DIM
                    } else {
                        DISABLED_FG
                    },
                )
                .font_weight(FontWeight::MEDIUM),
            )
    };
    let name = name_of(&f.path);
    let recent_words = match recent {
        None => "Recent …".to_owned(),
        Some(0) => "None recent".to_owned(),
        Some(n) => format!("Recent {n}"),
    };
    view()
        .flex_row()
        .flex_none()
        .p(px(2.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(white_a(0.10))
        .role(AccessibilityRole::Radiogroup)
        .label(format!("What to add from {}", tilde(&f.path)))
        .child(
            part(
                format!("All {all}"),
                !recent_on,
                true,
                format!("all-{name}"),
            )
            .on_press(set(Mode::All, f.path.clone())),
        )
        .child(
            part(
                recent_words,
                recent_on,
                recent.is_some_and(|n| n > 0),
                format!("recent-{name}"),
            )
            .on_press(set(Mode::Recent, f.path.clone())),
        )
}

/// "changed today", "changed yesterday", "changed 5 days ago".
fn changed_words(time: i64) -> String {
    let days = gitublo_core::local_day(now()) - gitublo_core::local_day(time);
    match days {
        ..=0 => "changed today".to_owned(),
        1 => "changed yesterday".to_owned(),
        n => format!("changed {n} days ago"),
    }
}

fn recent_sheet(ctx: &Ctx) -> View {
    let sheets = ctx.sheets;
    let list = {
        let ctx = ctx.clone();
        computed(move || recent_list(&ctx))
    };
    let off = sheets.recent_off;
    let chosen = move || -> Vec<PathBuf> {
        list.with(|l| {
            off.with(|off| {
                l.iter()
                    .flatten()
                    .filter(|(p, _)| !off.contains(p))
                    .map(|(p, _)| p.clone())
                    .collect()
            })
        })
    };
    let submit = {
        let ctx = ctx.clone();
        move || {
            let repos = untracked(chosen);
            if repos.is_empty() {
                return;
            }
            sheets.close_adding();
            folders::add(&ctx, Vec::new(), repos);
        }
    };
    let cancel = move || sheets.close_adding();
    on_key_with("escape", always(), move |_| {
        crate::keys::used_escape();
        cancel();
    });
    {
        let submit = submit.clone();
        on_key_with("mod+enter", always(), move |_| submit());
    }
    let count = move || chosen().len();
    let total = move || list.with(|l| l.as_ref().map_or(0, Vec::len));
    view()
        .test_id("recent-sheet")
        .min_h(px(0.0))
        .flex_shrink(1.0)
        .child(recent_header(sheets))
        .child(
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(14.0))
                .h(px(34.0))
                .px(px(24.0))
                .border_t_1()
                .border_b_1()
                .border_color(hairline())
                .child(
                    text(move || format!("{} of {} selected", count(), total()))
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(c(DIM)),
                )
                .child(quiet_link("Select all", "recent-all", move || {
                    off.set(Vec::new());
                }))
                .child(quiet_link("Select none", "recent-none", move || {
                    let all: Vec<PathBuf> = list
                        .with_untracked(|l| l.iter().flatten().map(|(p, _)| p.clone()).collect());
                    off.set(all);
                })),
        )
        .child(recent_rows(list, off))
        .child(
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .h(px(56.0))
                .px(px(24.0))
                .border_t_1()
                .border_color(hairline())
                .child(button("Cancel", Some("escape"), "recent-cancel", cancel))
                .child(primary(
                    move || match count() {
                        0 => "Add".to_owned(),
                        n => format!("Add {}", plural(n, "repository", "repositories")),
                    },
                    move || count() > 0,
                    "mod+enter",
                    "recent-confirm",
                    submit,
                )),
        )
}

/// The recent repositories, each with its tick, and the note under them.
fn recent_rows(list: Memo<Option<Vec<(PathBuf, i64)>>>, off: Signal<Vec<PathBuf>>) -> View {
    view()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(
        scroll().flex_shrink(1.0).min_h(px(0.0)).child(dynamic(move || {
                let Some(items) = list.get() else {
                    return row(36.0)
                        .child(label("Looking for recent changes…", 12.0, DIM))
                        .into_element();
                };
                if items.is_empty() {
                    return row(36.0)
                        .child(label("No project changed in the last 30 days", 12.0, DIM))
                        .into_element();
                }
                view()
                    .child(
                        items
                            .into_iter()
                            .map(|(path, time)| recent_row(off, path, time))
                            .collect::<Vec<_>>(),
                    )
                    .into_element()
            })),
        )
        .child(
            label(
                "Gitublo adds these repositories one by one. New projects in these folders will not appear on their own.",
                12.0,
                DIM,
            )
            .line_height(px(18.0))
            .px(px(24.0))
            .pt(px(12.0))
            .pb(px(16.0)),
        )
}

/// Grey words that act, such as "Select all".
fn quiet_link(words: &str, id: &'static str, on: impl Fn() + 'static) -> Text {
    label(words.to_owned(), 12.0, DIM)
        .font_weight(FontWeight::MEDIUM)
        .cursor(Cursor::Pointer)
        .hover(|s| s.text_color(c(FG)))
        .role(AccessibilityRole::Button)
        .test_id(id)
        .on_press(on)
}

fn recent_header(sheets: Sheets) -> View {
    view()
        .px(px(24.0))
        .pt(px(14.0))
        .pb(px(16.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .ml(px(-4.0))
                .px(px(4.0))
                .py(px(2.0))
                .self_start()
                .rounded(px(5.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.06)))
                .role(AccessibilityRole::Button)
                .test_id("recent-back")
                .on_press(move || sheets.back())
                .child(icon(Lucide::ChevronLeft, 11.0, DIM))
                .child(label("Suggested folders", 12.0, DIM)),
        )
        .child(
            heading(
                "Projects you worked on this month",
                "Found in your suggested folders, by last commit or file change.",
            )
            .mt(px(8.0)),
        )
}

fn recent_row(off: Signal<Vec<PathBuf>>, path: PathBuf, time: i64) -> View {
    let name = name_of(&path);
    let folder = path.parent().map(tilde).unwrap_or_default();
    let key = path.clone();
    let on = computed(move || off.with(|o| !o.contains(&key)));
    row(36.0)
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(white_a(0.035)))
        .role(AccessibilityRole::Checkbox)
        .label(format!("Add {name}"))
        .test_id(&format!("recent-{name}"))
        .on_press(move || {
            off.update(|o| {
                if let Some(i) = o.iter().position(|p| *p == path) {
                    o.remove(i);
                } else {
                    o.push(path.clone());
                }
            });
        })
        .child(checkbox(move || on.get()))
        .child(tile(&name, 20.0))
        .child(label(name, 13.0, FG).font_weight(FontWeight::MEDIUM))
        .child(
            text(folder)
                .flex_1()
                .min_w(px(0.0))
                .font_family(MONO)
                .text_size(px(11.0))
                .text_color(c(GREY))
                .number_of_lines(1),
        )
        .child(label(changed_words(time), 12.0, DIM).flex_none())
}

/// A root as the watched sheet names its depth.
#[must_use]
pub fn depth_words(depth: usize, default: usize) -> String {
    let words = match depth {
        1 => "Only direct subfolders".to_owned(),
        n => format!("Up to {n} levels deep"),
    };
    if depth == default {
        format!("{words} (default)")
    } else {
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_add_button_counts_what_it_adds() {
        assert_eq!(add_label(0, 0), "Add");
        assert_eq!(add_label(1, 0), "Add 1 folder");
        assert_eq!(add_label(0, 2), "Add 2 repositories");
        assert_eq!(add_label(1, 2), "Add 1 folder and 2 repositories");
        assert_eq!(add_label(2, 1), "Add 2 folders and 1 repository");
    }

    #[test]
    fn depths_read_as_words() {
        assert_eq!(depth_words(1, 3), "Only direct subfolders");
        assert_eq!(depth_words(2, 3), "Up to 2 levels deep");
        assert_eq!(depth_words(3, 3), "Up to 3 levels deep (default)");
    }
}
