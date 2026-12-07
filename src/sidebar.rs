//! The project list, always on the left: favourites, then the projects with
//! changes, or every project grouped by server.

use std::rc::Rc;

use gitublo_core::Project;
use nsh_core::element::desktop::{MenuItem, popup_menu};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::{Prefs, default_category};
use crate::icons;
use crate::style::{
    ACCENT, CHROME, DIM, FAINT, FG, FG3, FIELD, GREEN, GREY, c, ca, changed, hairline, plural,
    white_a,
};
use crate::widgets::{key_cap, label, tile};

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

/// The groups the list shows, in order.
fn groups(ps: &[Project], prefs: &Prefs) -> Vec<Group> {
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
    view()
        .w(px(WIDTH))
        .flex_none()
        .bg(c(CHROME))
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
        .child(tabs(ctx))
        .child(list(ctx))
        .child(footer(ctx))
}

/// "Changed" and "All": two quiet words, the chosen one brighter.
fn tabs(ctx: &Ctx) -> View {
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
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .pt(px(4.0))
        .pb(px(2.0))
        .px(px(crate::CONTROLS_X))
        .child(tab("Changed", false, "alt+mod+1"))
        .child(tab("All", true, "alt+mod+2"))
}

pub fn set_show_all(ctx: &Ctx, all: bool) {
    if ctx.prefs.with_untracked(|p| p.show_all != all) {
        ctx.edit_prefs(|p| p.show_all = all);
    }
}

fn list(ctx: &Ctx) -> Scroll {
    let ctx = ctx.clone();
    let body = dynamic(move || {
        let (ps, prefs) = (ctx.projects.get(), ctx.prefs.get());
        // The selected row is semibold: the list is drawn again.
        ctx.open.with(|_| ());
        if !ctx.progress.get().loaded {
            return view();
        }
        let groups = groups(&ps, &prefs);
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
                out = out.child(row(&ctx, &ps[i]));
            }
        }
        out
    });
    scroll()
        .flex_1()
        .min_h(px(0.0))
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

fn row(ctx: &Ctx, p: &Project) -> View {
    let open = ctx.open;
    let id = p.id.clone();
    let selected = {
        let id = id.clone();
        move || open.with(|o| o.as_deref() == Some(id.as_str()))
    };
    let files = files_changed(p);
    let menu = (ctx.clone(), id.clone());
    let on = selected.clone();
    view()
        .h(px(30.0))
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .bg(move || if on() { ca(ACCENT, 0.16) } else { white_a(0.0) })
        .hover(|s| s.bg(white_a(0.05)))
        .on_press(move || open.set(Some(id.clone())))
        .on_context_menu(move |_: &ContextMenuEvent| project_menu(&menu.0, &menu.1))
        .test_id(&format!("project-{}", p.name))
        .child(tile(&p.name, 18.0))
        .child(
            text(p.name.clone())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .text_color(c(FG3))
                .font_weight(if untracked(&selected) {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                }),
        )
        .child((files > 0).then(|| {
            label(plural(files as usize, "file", "files"), 11.0, GREY)
                .flex_none()
                .tooltip(crate::widgets::tip("Uncommitted changes"))
        }))
}

fn footer(ctx: &Ctx) -> View {
    let (progress, projects) = (ctx.progress, ctx.projects);
    let settings = ctx.clone();
    let status = move || {
        let p = progress.get();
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
    view()
        .h(px(38.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .border_t_1()
        .border_color(hairline())
        .child(
            view()
                .size(px(7.0))
                .rounded(px(4.0))
                .bg(move || c(if progress.get().done { GREEN } else { DIM })),
        )
        .child(
            text(status)
                .flex_1()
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
        )
}

/// The settings: the folders to search, and the config file for the rest.
fn settings_menu(ctx: &Ctx) {
    let sheets = ctx.sheets;
    let help = ctx.help;
    // The items act themselves; the answer only says when the menu closed.
    drop(popup_menu(vec![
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
        MenuItem::new("Keyboard shortcuts")
            .shortcut("mod+/")
            .on_select(move || help.set(true)),
    ]));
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
