//! The project list, always on the left: favourites, then the projects with
//! changes, or every project grouped by server.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gitublo_core::Project;
use nsh_core::element::desktop::{MenuItem, popup_menu};
use nsh_core::prelude::*;

use crate::data::{Prefs, default_category};
use crate::icons;
use crate::nav::Move;
use crate::style::{
    ACCENT, CHROME, DIM, FAINT, FG, FG3, FIELD, GREEN, GREY, LINK, c, changed, glass, hairline,
    plural, selection, white_a,
};
use crate::update::State;
use crate::widgets::SelectableRow;
use crate::widgets::{key_cap, label, tile};
use crate::{Ctx, Pane};

pub const WIDTH: f32 = 250.0;
/// The group of hidden projects in the full list. It starts folded, so the
/// prefs keep it when it is open.
const HIDDEN: &str = "Hidden";

/// Changed files in every worktree of the project.
pub fn files_changed(p: &Project) -> u32 {
    p.worktrees
        .iter()
        .map(|w| changed(&w.changes))
        .fold(0, u32::saturating_add)
}

fn newest_change(p: &Project) -> i64 {
    p.worktrees
        .iter()
        .filter_map(|w| w.changes.newest_change.or(w.changes.oldest_change))
        .max()
        .unwrap_or(0)
}

/// A group of the list: its name and its projects, by index.
struct Group {
    name: String,
    /// Folds with a press on its heading.
    foldable: bool,
    rows: Vec<usize>,
}

/// The group that holds the open project when the list would not show it:
/// it stays in view without changing the list mode.
const OPENED: &str = "Opened";

/// The groups the list shows, in order. An open project the list would
/// not show (no changes, hidden, in a folded group) comes first, alone.
fn groups(ps: &[Project], prefs: &Prefs, open: Option<&str>) -> Vec<Group> {
    let mut out = list_groups(ps, prefs);
    let shown = |i: usize| {
        out.iter()
            .any(|g| !(g.foldable && folded(prefs, &g.name)) && g.rows.contains(&i))
    };
    if let Some(i) = open.and_then(|id| ps.iter().position(|p| p.id == id))
        && !shown(i)
    {
        out.insert(
            0,
            Group {
                name: OPENED.into(),
                foldable: false,
                rows: vec![i],
            },
        );
    }
    out
}

/// The projects in the order the list shows them, by index: what the arrow
/// keys walk.
fn order(ps: &[Project], prefs: &Prefs, open: Option<&str>) -> Vec<usize> {
    groups(ps, prefs, open)
        .into_iter()
        .filter(|g| !(g.foldable && folded(prefs, &g.name)))
        .flat_map(|g| g.rows)
        .collect()
}

fn list_groups(ps: &[Project], prefs: &Prefs) -> Vec<Group> {
    let shown = |p: &Project| !prefs.is_hidden(&p.id);
    let favourites: Vec<usize> = prefs
        .favourites
        .iter()
        .filter_map(|id| ps.iter().position(|p| &p.id == id))
        .filter(|&i| shown(&ps[i]))
        .collect();
    let mut out = Vec::new();
    if !favourites.is_empty() {
        out.push(Group {
            name: "Favourites".into(),
            foldable: false,
            rows: favourites.clone(),
        });
    }
    let others = |i: &usize| shown(&ps[*i]) && !favourites.contains(i);
    if !prefs.show_all {
        let mut rows: Vec<usize> = (0..ps.len())
            .filter(others)
            .filter(|&i| files_changed(&ps[i]) > 0)
            .collect();
        rows.sort_by_key(|&i| std::cmp::Reverse(newest_change(&ps[i])));
        out.push(Group {
            name: "Changed".into(),
            foldable: false,
            rows,
        });
        return out;
    }
    for name in prefs.all_categories(ps) {
        let mut rows: Vec<usize> = (0..ps.len())
            .filter(others)
            .filter(|&i| prefs.category(&ps[i]).eq_ignore_ascii_case(&name))
            .collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(|&i| ps[i].name.to_lowercase());
        out.push(Group {
            name,
            foldable: true,
            rows,
        });
    }
    let hidden: Vec<usize> = (0..ps.len()).filter(|&i| !shown(&ps[i])).collect();
    if !hidden.is_empty() {
        out.push(Group {
            name: HIDDEN.into(),
            foldable: true,
            rows: hidden,
        });
    }
    out
}

fn folded(prefs: &Prefs, group: &str) -> bool {
    // The hidden projects start folded: the prefs name it once it is open.
    prefs.is_folded(group) != (group == HIDDEN)
}

pub fn sidebar(ctx: &Ctx) -> View {
    let palette = ctx.palette;
    let prefs = ctx.prefs;
    // Follows the list's offset on the UI thread: the divider under the tabs
    // fades in as soon as the list slides under them.
    let offset = animated_value(0.0);
    reveal_open(ctx);
    view()
        .w(px(WIDTH))
        .flex_none()
        // With Glass the sidebar is the window's ground: it paints nothing.
        .bg(move || {
            if glass(prefs) {
                white_a(0.0)
            } else {
                c(CHROME)
            }
        })
        .border_r_1()
        .border_color(hairline())
        .child(view().h(px(44.0)).flex_none().window_drag(true))
        .child(
            view().px(px(crate::CONTROLS_X)).pb(px(8.0)).child(
                view()
                    .h(px(30.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .border_1()
                    .border_color(white_a(0.10))
                    .rounded(px(7.0))
                    .bg(c(FIELD))
                    .cursor(Cursor::Pointer)
                    .hover(|s| s.border_color(white_a(0.18)))
                    .on_press(move || palette.set(true))
                    .test_id("search-box")
                    .child(icons::search(13.0, c(DIM)))
                    .child(label("Find a project", 13.0, DIM).flex_1())
                    .child(key_cap("mod+k")),
            ),
        )
        .child(tabs(ctx, &offset))
        .child(list(ctx, &offset))
        .child(footer(ctx))
}

/// "Changed" and "All": two quiet words, the chosen one brighter.
fn tabs(ctx: &Ctx, offset: &AnimatedValue) -> View {
    let owned = ctx.clone();
    let tab = move |name: &'static str, all: bool, keys: &'static str| {
        let ctx = owned.clone();
        let prefs = ctx.prefs;
        let on = move || prefs.with(|p| p.show_all == all);
        text(name)
            .h(px(24.0))
            .text_size(px(12.0))
            .line_height(px(24.0))
            .text_color(move || c(if on() { FG } else { GREY }))
            .font_weight(if prefs.with_untracked(|p| p.show_all == all) {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .cursor(Cursor::Pointer)
            .tooltip(crate::widgets::tip(format!(
                "Show {} projects ({})",
                if all { "all" } else { "changed" },
                key_label(keys)
            )))
            .test_id(if all { "tab-all" } else { "tab-changed" })
            .on_press(move || set_show_all(&ctx, all))
    };
    let prefs = ctx.prefs;
    let tab = move |name, all, keys| {
        let tab = tab.clone();
        // Weights do not change in place: the tab is drawn again.
        dynamic(move || {
            prefs.with(|p| p.show_all);
            tab(name, all, keys)
        })
    };
    view()
        .relative()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .pt(px(4.0))
        .pb(px(2.0))
        .px(px(crate::CONTROLS_X))
        .child(tab("Changed", false, "alt+mod+1"))
        .child(tab("All", true, "alt+mod+2"))
        .child(
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .h(px(1.0))
                .bg(hairline())
                .pointer_events(PointerEvents::None)
                .test_id("tabs-divider")
                .bind_opacity(&offset.interpolate(&[0.0, 6.0], &[0.0, 1.0])),
        )
}

pub fn set_show_all(ctx: &Ctx, all: bool) {
    if ctx.prefs.with_untracked(|p| p.show_all != all) {
        ctx.edit_prefs(|p| p.show_all = all);
    }
}

fn list(ctx: &Ctx, offset: &AnimatedValue) -> Scroll {
    let handle = ctx.project_list;
    let ctx = ctx.clone();
    let body = dynamic(move || {
        let (ps, prefs) = (ctx.projects.get(), ctx.prefs.get());
        // The selected row is semibold: the list is drawn again.
        let open = ctx.open.get();
        ctx.project_rows.borrow_mut().clear();
        if !ctx.progress.get().loaded {
            return view();
        }
        let groups = groups(&ps, &prefs, open.as_deref());
        let hints = twin_hints(&ps);
        let mut out = view().gap(px(1.0)).pb(px(10.0));
        for g in groups {
            let is_folded = g.foldable && folded(&prefs, &g.name);
            out = out.child(heading(&ctx, &g, is_folded));
            if is_folded {
                continue;
            }
            if g.rows.is_empty() {
                out = out.child(
                    label("No uncommitted changes", 12.0, FAINT)
                        .px(px(8.0))
                        .py(px(4.0)),
                );
            }
            for i in g.rows {
                out = out.child(row(&ctx, &ps[i], hints.get(&ps[i].id).cloned()));
            }
        }
        out
    });
    scroll()
        .flex_1()
        .min_h(px(0.0))
        .scroll_value(offset)
        .element_ref(&handle)
        .test_id("project-list")
        .child(view().px(px(crate::CONTROLS_X - 8.0)).child(body))
}

fn heading(ctx: &Ctx, g: &Group, is_folded: bool) -> View {
    let row = view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .pt(px(14.0))
        .pb(px(4.0))
        .px(px(8.0))
        .child(label(g.name.clone(), 11.0, FAINT).font_weight(FontWeight::SEMIBOLD));
    if !g.foldable {
        return row;
    }
    let (ctx, name) = (ctx.clone(), g.name.clone());
    row.cursor(Cursor::Pointer)
        .on_press(move || ctx.edit_prefs(|p| p.toggle_folded(&name)))
        .child(label(g.rows.len().to_string(), 11.0, FAINT).pl(px(2.0)))
        .child(view().flex_1())
        .child(if is_folded {
            icons::chevron_right(11.0, c(FAINT))
        } else {
            icons::chevron(11.0, c(FAINT))
        })
}

fn row(ctx: &Ctx, p: &Project, hint: Option<String>) -> View {
    let open = ctx.open;
    let id = p.id.clone();
    let selected = {
        let id = id.clone();
        move || open.with(|o| o.as_deref() == Some(id.as_str()))
    };
    let files = files_changed(p);
    let menu = (ctx.clone(), id.clone());
    let on = selected.clone();
    let (pane, in_list) = (ctx.pane, ctx.opened_in_list.clone());
    let handle = element_ref();
    ctx.project_rows.borrow_mut().insert(id.clone(), handle);
    view()
        .element_ref(&handle)
        .h(px(30.0))
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .selected_bg(
            move || on().then(|| selection(pane.get() == Pane::Projects)),
            white_a(0.05),
        )
        .on_press(move || {
            in_list.set(true);
            pane.set(Pane::Projects);
            open.set(Some(id.clone()));
        })
        .on_context_menu(move |_: &ContextMenuEvent| project_menu(&menu.0, &menu.1))
        .test_id(&format!("project-{}", p.name))
        .tooltip(crate::widgets::tip(crate::style::tilde(&p.path)))
        .child(tile(&p.name, 18.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(
                    text(p.name.clone())
                        .min_w(px(0.0))
                        .flex_shrink(0.001)
                        .truncate()
                        .text_size(px(13.0))
                        .text_color(c(FG3))
                        .font_weight(if untracked(&selected) {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        }),
                )
                .child(hint.map(|h| {
                    label(format!("· {h}"), 12.0, GREY)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                })),
        )
        .child((files > 0).then(|| {
            label(plural(files as usize, "file", "files"), 11.0, GREY)
                .flex_none()
                .tooltip(crate::widgets::tip("Uncommitted changes"))
        }))
}

fn footer(ctx: &Ctx) -> View {
    let (progress, projects) = (ctx.progress, ctx.projects);
    let update = ctx.updates.state;
    let settings = ctx.clone();
    let status = move || {
        let p = progress.get();
        match update.get() {
            State::Downloading { version, percent } => {
                return match percent {
                    Some(n) => format!("Downloading version {version} · {n}%"),
                    None => format!("Downloading version {version}…"),
                };
            }
            State::Available { version, .. } | State::Ready { version, .. } => {
                return format!("Version {version} available");
            }
            State::Restarting => return "Restarting…".to_owned(),
            State::None => {}
        }
        if !p.loaded {
            "Loading projects…".to_owned()
        } else if !p.done {
            "Refreshing…".to_owned()
        } else {
            format!(
                "Up to date · {}",
                plural(projects.with(Vec::len), "project", "projects")
            )
        }
    };
    let dot = move || {
        if update.with(|u| *u != State::None) {
            c(ACCENT)
        } else if progress.get().done {
            c(GREEN)
        } else {
            c(DIM)
        }
    };
    let line = view()
        .h(px(38.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .child(view().size(px(7.0)).rounded(px(4.0)).bg(dot))
        .child(
            text(status)
                .flex_1()
                .truncate()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .text_color(c(DIM))
                .test_id("status"),
        )
        .child(
            view()
                .size(px(24.0))
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.06)))
                .label("Settings")
                .tooltip(crate::widgets::tip("Settings"))
                .test_id("settings")
                .on_press(move || settings_menu(&settings))
                .child(icons::gear(14.0, c(DIM))),
        );
    view()
        .flex_none()
        .border_t_1()
        .border_color(hairline())
        .child(line)
        .child(update_actions(ctx))
}

/// Under the footer's line, when a newer version is out: the button that
/// installs it once downloaded, and its release notes.
fn update_actions(ctx: &Ctx) -> AnyElement {
    let update = ctx.updates.state;
    let updates = ctx.updates.clone();
    dynamic(move || {
        let (page, ready) = match update.get() {
            State::Available { page, .. } => (page, false),
            State::Ready { page, .. } => (page, true),
            _ => return None,
        };
        let restart = updates.clone();
        Some(
            view()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                // Under the text, past the dot.
                .pl(px(31.0))
                .pr(px(16.0))
                .pb(px(10.0))
                .mt(px(-6.0))
                .child(ready.then(|| {
                    view()
                        .h(px(24.0))
                        .px(px(9.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(white_a(0.10))
                        .bg(white_a(0.07))
                        .cursor(Cursor::Pointer)
                        .hover(|s| s.bg(white_a(0.12)))
                        .role(AccessibilityRole::Button)
                        .test_id("restart-to-update")
                        .on_press(move || restart.restart())
                        .child(label("Restart to update", 12.0, FG).font_weight(FontWeight::MEDIUM))
                }))
                .child(
                    label("What's new", 12.0, LINK)
                        .cursor(Cursor::Pointer)
                        .role(AccessibilityRole::Link)
                        .test_id("whats-new")
                        .on_press(move || crate::merge_requests::open_in_browser(page.clone())),
                ),
        )
    })
}

fn settings_menu(ctx: &Ctx) {
    let sheets = ctx.sheets;
    let help = ctx.help;
    let mut items = vec![
        MenuItem::new("Folders and repositories…")
            .on_select(move || sheets.open(crate::add_sheet::Sheet::Watched)),
        MenuItem::new("Open the config file").on_select(|| {
            let path = crate::data::config_path();
            if !path.exists() {
                crate::data::save_prefs(&crate::data::load_prefs());
            }
            spawn(async move {
                if let Err(e) = open_path(path).await {
                    log::warn!("could not open the config file: {e}");
                }
            });
        }),
        MenuItem::separator(),
    ];
    if cfg!(target_os = "macos") {
        let glass = ctx.prefs.with_untracked(|p| p.glass);
        let ctx = ctx.clone();
        items.push(
            MenuItem::new("Glass")
                .checked(glass)
                .on_select(move || ctx.edit_prefs(|p| p.glass = !p.glass)),
        );
    }
    items.push(
        MenuItem::new("Keyboard shortcuts")
            .shortcut("mod+/")
            .on_select(move || help.set(true)),
    );
    // The items act themselves; the answer only says when the menu closed.
    drop(popup_menu(items));
}

/// "Show in Finder" on macOS; "Show in Files" elsewhere.
pub fn file_manager() -> &'static str {
    if cfg!(target_os = "macos") {
        "Finder"
    } else {
        "Files"
    }
}

/// The menu a right click on a project opens.
pub fn project_menu(ctx: &Ctx, id: &str) {
    let Some(p) = ctx.project(id) else { return };
    let (favourite, hidden, current, categories) = ctx.prefs.with_untracked(|prefs| {
        (
            prefs.is_favourite(id),
            prefs.is_hidden(id),
            prefs.category(&p).to_owned(),
            ctx.projects.with_untracked(|ps| prefs.all_categories(ps)),
        )
    });
    let action = |label: &str, f: Rc<dyn Fn(&mut Prefs)>| {
        let ctx = ctx.clone();
        MenuItem::new(label).on_select(move || ctx.edit_prefs(|p| f(p)))
    };
    let id = Rc::<str>::from(id);
    let default = Rc::<str>::from(default_category(&p));
    let category_items: Vec<MenuItem> = categories
        .into_iter()
        .map(|name| {
            let (id, default) = (id.clone(), default.clone());
            let checked = name == current;
            let text = name.clone();
            action(
                &text,
                Rc::new(move |p: &mut Prefs| {
                    if name == *default {
                        p.assignments.remove(&*id);
                    } else {
                        p.assignments.insert(id.to_string(), name.clone());
                    }
                }),
            )
            .checked(checked)
        })
        .collect();
    let fav_id = id.clone();
    let hide_id = id.clone();
    // An added project leaves for good; one found in a searched folder can only hide.
    let last = if crate::adding::removable(ctx, &p.path) {
        let ctx = ctx.clone();
        MenuItem::new("Remove from Gitublo").on_select(move || crate::adding::remove(&ctx, &id))
    } else {
        action(
            if hidden {
                "Show in the list"
            } else {
                "Hide from the list"
            },
            Rc::new(move |p: &mut Prefs| p.toggle_hidden(&hide_id)),
        )
    };
    let path = p.path.clone();
    // The items act themselves; the answer only says when the menu closed.
    drop(popup_menu(vec![
        action(
            if favourite {
                "Remove from favourites"
            } else {
                "Add to favourites"
            },
            Rc::new(move |p: &mut Prefs| p.toggle_favourite(&fav_id)),
        ),
        MenuItem::submenu("Category", category_items),
        MenuItem::new(format!("Show in {}", file_manager())).on_select(move || {
            show_folder(path.clone());
        }),
        MenuItem::separator(),
        last,
    ]));
}

/// Opens a folder in the file manager.
pub fn show_folder(path: std::path::PathBuf) {
    spawn(async move {
        if let Err(e) = open_path(path).await {
            log::warn!("could not open the folder: {e}");
        }
    });
}

/// What tells apart projects that show the same name, by id: the shortest
/// that works, the folder's name when it differs, else the end of the parent
/// folder's path, else the server. A name alone in the list has none.
fn twin_hints(ps: &[Project]) -> HashMap<String, String> {
    let mut by_name: HashMap<String, Vec<&Project>> = HashMap::new();
    for p in ps {
        by_name.entry(p.name.to_lowercase()).or_default().push(p);
    }
    let mut out = HashMap::new();
    for twins in by_name.into_values().filter(|t| t.len() > 1) {
        let folders: Vec<String> = twins
            .iter()
            .map(|p| gitublo_core::folder_name(&p.path))
            .collect();
        if all_differ(&folders) {
            for (p, folder) in twins.iter().zip(folders) {
                if !folder.eq_ignore_ascii_case(&p.name) {
                    out.insert(p.id.clone(), folder);
                }
            }
            continue;
        }
        let parents: Vec<Vec<String>> = twins
            .iter()
            .map(|p| {
                p.path
                    .parent()
                    .map(|d| {
                        d.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let deepest = parents.iter().map(Vec::len).max().unwrap_or(0);
        let ends = (1..=deepest).map(|n| {
            parents
                .iter()
                .map(|parts| parts[parts.len().saturating_sub(n)..].join("/"))
                .collect::<Vec<String>>()
        });
        let hints = ends.into_iter().find(|e| all_differ(e)).unwrap_or_else(|| {
            twins
                .iter()
                .map(|p| {
                    p.remote
                        .as_ref()
                        .map_or_else(|| "local".to_owned(), |r| r.host.clone())
                })
                .collect()
        });
        for (p, hint) in twins.iter().zip(hints) {
            out.insert(p.id.clone(), hint.trim_start_matches('/').to_owned());
        }
    }
    out
}

fn all_differ(names: &[String]) -> bool {
    let set: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    set.len() == names.len()
}

/// Keeps the open project in view. Opened from elsewhere (the palette, a
/// link, the last session), it comes to the middle of the list; opened in
/// the list, the list moves only as much as it must.
fn reveal_open(ctx: &Ctx) {
    let ctx = ctx.clone();
    effect(move || {
        let open = ctx.open.get();
        ctx.prefs.with(|p| p.show_all);
        let loaded = ctx.progress.with(|p| p.loaded);
        let (Some(id), true) = (open, loaded) else {
            return;
        };
        let nearest = ctx.opened_in_list.replace(false);
        let first = untracked(|| {
            ctx.prefs.with(|prefs| {
                ctx.projects.with(|ps| {
                    order(ps, prefs, Some(&id))
                        .first()
                        .is_some_and(|&i| ps[i].id == id)
                })
            })
        });
        let (rows, list) = (ctx.project_rows.clone(), ctx.project_list);
        // After the list has drawn the row.
        set_timeout(std::time::Duration::from_millis(30), move || {
            // The first row shows its group's heading too.
            if first {
                list.scroll_to(point(Points(0.0), Points(0.0)), nearest);
                return;
            }
            let Some(row) = rows.borrow().get(&id).copied() else {
                return;
            };
            let mut options = RevealOptions::default();
            options.vertical = if nearest {
                ScrollAlignment::Nearest
            } else {
                ScrollAlignment::Center
            };
            options.animated = nearest;
            row.reveal(options);
        });
    });
}

/// Opens the project above or below the open one, as the list shows them.
pub fn move_selection(ctx: &Ctx, mv: Move) {
    let open = ctx.open.get_untracked();
    let ids: Vec<String> = ctx.prefs.with_untracked(|prefs| {
        ctx.projects.with_untracked(|ps| {
            order(ps, prefs, open.as_deref())
                .into_iter()
                .map(|i| ps[i].id.clone())
                .collect()
        })
    });
    let at = open
        .as_ref()
        .and_then(|o| ids.iter().position(|id| id == o));
    if let Some(next) = mv.apply(at, ids.len())
        && Some(next) != at
    {
        ctx.opened_in_list.set(true);
        ctx.open.set(Some(ids[next].clone()));
    }
}

/// Letters typed within this time make one prefix, as in Finder.
const TYPE_AHEAD: std::time::Duration = std::time::Duration::from_millis(1000);

/// Opens the first project whose name starts with the letters typed so far.
pub fn type_ahead(ctx: &Ctx, ch: char) {
    let typed = {
        let mut t = ctx.typed.borrow_mut();
        let now = std::time::Instant::now();
        if t.1.is_none_or(|at| now.duration_since(at) > TYPE_AHEAD) {
            t.0.clear();
        }
        t.0.push(ch.to_ascii_lowercase());
        t.1 = Some(now);
        t.0.clone()
    };
    let open = ctx.open.get_untracked();
    let (ids, names): (Vec<String>, Vec<String>) = ctx.prefs.with_untracked(|prefs| {
        ctx.projects.with_untracked(|ps| {
            order(ps, prefs, open.as_deref())
                .into_iter()
                .map(|i| (ps[i].id.clone(), ps[i].name.clone()))
                .unzip()
        })
    });
    let at = open
        .as_ref()
        .and_then(|o| ids.iter().position(|id| id == o));
    if let Some(next) = type_ahead_target(&names, at, &typed)
        && Some(next) != at
    {
        ctx.opened_in_list.set(true);
        ctx.open.set(Some(ids[next].clone()));
    }
}

/// The row the letters `typed` go to: the first name that starts with them.
/// The same letter typed again, with no name starting with it twice, goes
/// to the next name starting with it.
fn type_ahead_target(names: &[String], at: Option<usize>, typed: &str) -> Option<usize> {
    let starts = |i: usize, prefix: &str| names[i].to_lowercase().starts_with(prefix);
    if let Some(i) = (0..names.len()).find(|&i| starts(i, typed)) {
        return Some(i);
    }
    let first = typed.chars().next()?;
    if !typed.chars().all(|c| c == first) {
        return None;
    }
    let letter = first.to_string();
    let from = at.map_or(0, |i| i + 1);
    (from..names.len())
        .chain(0..from)
        .find(|&i| starts(i, &letter))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, dirty: bool) -> Project {
        let changes = gitublo_core::ChangeSummary {
            files: u32::from(dirty),
            ..Default::default()
        };
        Project {
            id: format!("/code/{name}"),
            name: name.to_owned(),
            path: format!("/code/{name}").into(),
            root: String::new(),
            branch: "main".into(),
            changes: changes.clone(),
            worktrees: vec![gitublo_core::Worktree {
                path: format!("/code/{name}").into(),
                branch: Some("main".into()),
                head: None,
                is_main: true,
                changes,
                sync: None,
                merged: false,
            }],
            sync: None,
            last_commit: None,
            activity: Vec::new(),
            stashes: 0,
            latest_tag: None,
            commits_since_tag: 0,
            remote: None,
            default_branch: None,
        }
    }

    fn clone_of(folder: &str, host: &str, repo: Option<&str>) -> Project {
        let mut p = project("x", false);
        p.path = folder.into();
        p.id = folder.to_owned();
        p.remote = repo.map(|r| gitublo_core::Remote {
            host: host.into(),
            path: r.into(),
            kind: gitublo_core::RemoteKind::GitHub,
            web_url: format!("https://{host}/{r}"),
        });
        p.name = gitublo_core::display_name(&p.path, p.remote.as_ref());
        p
    }

    fn hint(ps: &[Project], id: &str) -> Option<String> {
        twin_hints(ps).get(id).cloned()
    }

    #[test]
    fn twins_get_the_shortest_hint_that_tells_them_apart() {
        // The same repository cloned in two folders: the folder that differs.
        let ps = [
            clone_of("/u/code/shop", "github.com", Some("acme/shop")),
            clone_of("/u/work/clones/old-shop", "github.com", Some("acme/shop")),
            clone_of("/u/code/other", "github.com", Some("acme/other")),
        ];
        assert_eq!(ps[1].name, "shop");
        assert_eq!(hint(&ps, "/u/code/shop"), None);
        assert_eq!(
            hint(&ps, "/u/work/clones/old-shop"),
            Some("old-shop".into())
        );
        assert_eq!(hint(&ps, "/u/code/other"), None);

        // The same name on two servers, in folders named alike: the parent folder.
        let ps = [
            clone_of("/u/github/api", "github.com", Some("acme/api")),
            clone_of("/u/gitlab/api", "gitlab.example.com", Some("team/api")),
        ];
        assert_eq!(hint(&ps, "/u/github/api"), Some("github".into()));
        assert_eq!(hint(&ps, "/u/gitlab/api"), Some("gitlab".into()));

        // Parents that end alike: as much of the path as it takes.
        let ps = [
            clone_of("/u/a/work/api", "github.com", Some("acme/api")),
            clone_of("/u/b/work/api", "github.com", Some("acme/api")),
        ];
        assert_eq!(hint(&ps, "/u/a/work/api"), Some("a/work".into()));

        // No remote: the folder's name, and twins by folder name.
        let ps = [
            clone_of("/u/one/notes", "", None),
            clone_of("/u/two/notes", "", None),
        ];
        assert_eq!(ps[0].name, "notes");
        assert_eq!(hint(&ps, "/u/two/notes"), Some("two".into()));
    }

    #[test]
    fn an_open_project_out_of_the_list_is_pinned_first() {
        let ps = vec![project("api", true), project("web", false)];
        let prefs = Prefs::default();
        let names = |open: Option<&str>| -> Vec<(String, Vec<usize>)> {
            groups(&ps, &prefs, open)
                .into_iter()
                .map(|g| (g.name, g.rows))
                .collect()
        };
        assert_eq!(names(Some("/code/api")), [("Changed".to_owned(), vec![0])]);
        assert_eq!(
            names(Some("/code/web")),
            [
                ("Opened".to_owned(), vec![1]),
                ("Changed".to_owned(), vec![0])
            ]
        );
        assert_eq!(order(&ps, &prefs, Some("/code/web")), [1, 0]);
    }

    #[test]
    fn typing_goes_to_the_first_name_with_those_letters() {
        let names: Vec<String> = ["billing", "data", "design", "dotfiles", "shop"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(type_ahead_target(&names, None, "d"), Some(1));
        assert_eq!(type_ahead_target(&names, Some(1), "de"), Some(2));
        // The same letter again walks the names that start with it.
        assert_eq!(type_ahead_target(&names, Some(1), "dd"), Some(2));
        assert_eq!(type_ahead_target(&names, Some(3), "dd"), Some(1));
        assert_eq!(type_ahead_target(&names, None, "x"), None);
        assert_eq!(type_ahead_target(&names, None, "dx"), None);
    }
}
