//! The dashboard: every project, what needs attention, and filters.

use std::rc::Rc;

use gitublo_core::Project;
use nsh_core::element::desktop::{MenuItem, popup_menu, title_bar as window_title_bar};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::Prefs;
use crate::icons;
use crate::style::{
    ACCENT, AMBER, CHROME, DIM, FG, FG2, FIELD, GREEN, MUTED, RED, TABLE, ago, ago_long, c, ca,
    changed, day_label, hairline, now, plural, tilde, white_a,
};
use crate::widgets::{commit_line, dot, label, mono, pill_switch, section, tile};

const SIDEBAR_W: f32 = 236.0;
const ROW_H: f32 = 52.0;
const IDLE_DAYS: i64 = 30;
/// Placeholder rows on a first run: enough to fill a tall window.
const SKELETON_ROWS: usize = 30;
/// The "Needs attention" strip keeps this height whatever it holds.
const ALERTS_H: f32 = 86.0;
const ALERT_SLOTS: usize = 4;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Changes,
    NotPushed,
    Behind,
    Idle,
    Hidden,
    Category(String),
}

impl Filter {
    fn title(&self) -> String {
        match self {
            Filter::All => "All projects",
            Filter::Changes => "With changes",
            Filter::NotPushed => "Not pushed",
            Filter::Behind => "Behind upstream",
            Filter::Idle => "Idle for 30 days",
            Filter::Hidden => "Hidden",
            Filter::Category(name) => name,
        }
        .to_owned()
    }

    fn keeps(&self, p: &Project, prefs: &Prefs) -> bool {
        if prefs.is_hidden(&p.id) != (*self == Filter::Hidden) {
            return false;
        }
        match self {
            Filter::All | Filter::Hidden => true,
            Filter::Changes => changed(&p.changes) > 0,
            Filter::NotPushed => p.sync.is_some_and(|s| s.ahead > 0),
            Filter::Behind => p.sync.is_some_and(|s| s.behind > 0),
            Filter::Idle => is_idle(p),
            Filter::Category(name) => prefs.category(p) == name,
        }
    }
}

fn is_idle(p: &Project) -> bool {
    changed(&p.changes) == 0
        && p.last_commit
            .as_ref()
            .is_none_or(|c| now() - c.time > IDLE_DAYS * 86_400)
}

/// The rows the table shows, in order: indices into `ctx.projects`.
fn visible_rows(
    projects: &[Project],
    prefs: &Prefs,
    filter: &Filter,
    query: &str,
    sort: usize,
) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut rows: Vec<usize> = projects
        .iter()
        .enumerate()
        .filter(|(_, p)| filter.keeps(p, prefs))
        .filter(|(_, p)| {
            q.is_empty()
                || p.name.to_lowercase().contains(&q)
                || p.worktrees.iter().any(|w| {
                    w.branch
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&q))
                })
                || p.last_commit
                    .as_ref()
                    .is_some_and(|c| c.subject.to_lowercase().contains(&q))
        })
        .map(|(i, _)| i)
        .collect();
    let last = |i: &usize| projects[*i].last_commit.as_ref().map_or(0, |c| c.time);
    match sort {
        1 => rows.sort_by_key(|i| projects[*i].name.to_lowercase()),
        2 => rows.sort_by_key(|i| (prefs.category(&projects[*i]).to_lowercase(), -last(i))),
        _ => rows.sort_by_key(|i| -last(i)),
    }
    rows
}

pub fn dashboard(ctx: &Ctx) -> View {
    let (filter, query, sort) = (ctx.filter, ctx.query, ctx.sort);
    let (projects, prefs) = (ctx.projects, ctx.prefs);
    let rows = computed(move || {
        let f = filter.get();
        let q = query.get();
        let s = sort.get();
        Rc::new(prefs.with(|pr| projects.with(|ps| visible_rows(ps, pr, &f, &q, s))))
    });
    // Placeholders until the first list arrives, from the cache or the scan.
    let progress = ctx.progress;
    let skeletons = computed(move || {
        if progress.get().loaded {
            0
        } else {
            SKELETON_ROWS
        }
    });
    view().flex_1().child(title_bar(ctx, query)).child(
        view()
            .flex_1()
            .flex_row()
            .min_h(px(0.0))
            .child(sidebar(ctx))
            .child(main(ctx, rows, skeletons)),
    )
}

fn status_text(ctx: &Ctx) -> String {
    ctx.tick.get();
    let p = ctx.progress.get();
    if !p.loaded {
        return "Loading repositories…".into();
    }
    if !p.done {
        return "Refreshing…".into();
    }
    let loaded = ctx.projects.with(Vec::len);
    let watching = format!("Watching {}", plural(loaded, "repository", "repositories"));
    match ctx.last_change.get() {
        Some(t) => format!("{watching} · last change {}", ago_long(t)),
        None => format!("{watching} · no change yet"),
    }
}

fn title_bar(ctx: &Ctx, query: Signal<String>) -> View {
    let status = ctx.clone();
    let progress = ctx.progress;
    view()
        .h(px(44.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(16.0))
        .pl(px(SIDEBAR_W + 24.0))
        .pr(move || window_title_bar().right + px(16.0))
        .bg(c(CHROME))
        .border_b_1()
        .border_color(hairline())
        .window_drag(true)
        .child(
            view()
                .flex_1()
                .max_w(px(420.0))
                .h(px(28.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .border_1()
                .border_color(white_a(0.10))
                .rounded(px(7.0))
                .bg(c(FIELD))
                .window_drag(false)
                .child(icons::search(14.0, c(MUTED)))
                .child(
                    input()
                        .flex_1()
                        .text_size(px(13.0))
                        .text_color(c(FG))
                        .default_value(query.get_untracked())
                        .placeholder("Search projects, branches, commits")
                        .placeholder_color(rgb(MUTED).to_hsla())
                        .on_change(move |t: &str| query.set(t.to_owned())),
                ),
        )
        .child(view().flex_1())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    dot(7.0, c(GREEN)).bg(move || c(if progress.get().done { GREEN } else { DIM })),
                )
                .child(
                    text(move || status_text(&status))
                        .text_size(px(12.0))
                        .text_color(c(MUTED)),
                ),
        )
}

fn side_row(selected: impl Fn() -> bool + 'static, on_press: impl Fn() + 'static) -> View {
    view()
        .h(px(30.0))
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .bg(move || {
            if selected() {
                ca(ACCENT, 0.16)
            } else {
                white_a(0.0)
            }
        })
        .hover(|s| s.bg(white_a(0.05)))
        .on_press(on_press)
}

fn sidebar(ctx: &Ctx) -> View {
    let roots = ctx.roots;
    let pick = ctx.clone();
    let lists = {
        let ctx = ctx.clone();
        dynamic(move || {
            ctx.projects
                .with(|ps| ctx.prefs.with(|prefs| side_lists(&ctx, ps, prefs)))
        })
    };
    view()
        .w(px(SIDEBAR_W))
        .flex_none()
        .py(px(14.0))
        .px(px(10.0))
        .bg(c(CHROME))
        .border_r_1()
        .border_color(hairline())
        .overflow_hidden()
        .child(view().flex_1().min_h(px(0.0)).child(lists))
        .child(
            view()
                .p(px(10.0))
                .border_t_1()
                .border_color(hairline())
                .gap(px(2.0))
                .child(label("Searches in", 11.0, DIM))
                .child(dynamic(move || {
                    roots.with(|rs| {
                        view().gap(px(2.0)).child(
                            rs.iter()
                                .map(|r| mono(tilde(r), 11.0, DIM).truncate())
                                .collect::<Vec<_>>(),
                        )
                    })
                }))
                .child(
                    view().flex_row().mt(px(6.0)).child(
                        label("Change folders…", 12.0, MUTED)
                            .cursor(Cursor::Pointer)
                            .hover(|s| s.text_color(c(FG)))
                            .test_id("change-folders")
                            .on_press(move || crate::first_run::choose_folders(&pick)),
                    ),
                ),
        )
}

fn side_lists(ctx: &Ctx, ps: &[Project], prefs: &Prefs) -> View {
    let filter = ctx.filter;
    let count = |f: Filter| ps.iter().filter(|p| f.keeps(p, prefs)).count();
    let hidden = count(Filter::Hidden);
    let mut views: Vec<(Filter, AdaptiveColor)> = vec![
        (Filter::All, c(ACCENT)),
        (Filter::Changes, c(AMBER)),
        (Filter::NotPushed, c(GREEN)),
        (Filter::Behind, c(MUTED)),
        (Filter::Idle, white_a(0.3)),
    ];
    if hidden > 0 {
        views.push((Filter::Hidden, white_a(0.15)));
    }
    let open = ctx.open;
    let favourites: Vec<View> = prefs
        .favourites
        .iter()
        .filter_map(|id| ps.iter().find(|p| &p.id == id))
        .map(|p| {
            let id = p.id.clone();
            side_row(|| false, move || open.set(Some(id.clone())))
                .child(tile(&p.name, 18.0))
                .child(label(p.name.clone(), 13.0, FG).flex_1().truncate())
                .child((changed(&p.changes) > 0).then(|| dot(6.0, c(AMBER))))
        })
        .collect();
    let no_favourites = favourites.is_empty().then(|| {
        label("Right-click a project to add it", 12.0, DIM)
            .px(px(10.0))
            .py(px(4.0))
    });
    let categories: Vec<View> = prefs
        .all_categories(ps)
        .into_iter()
        .map(|name| {
            let n = count(Filter::Category(name.clone()));
            let own = prefs.categories.contains(&name);
            category_row(ctx, name, n, own)
        })
        .collect();
    view()
        .gap(px(2.0))
        .child(section("Views").px(px(10.0)).pt(px(6.0)).pb(px(4.0)))
        .child(
            views
                .into_iter()
                .map(move |(f, color)| {
                    let (name, count) = (f.title(), count(f.clone()));
                    let selected = f.clone();
                    side_row(
                        move || filter.with(|x| *x == selected),
                        move || filter.set(f.clone()),
                    )
                    .child(dot(8.0, color))
                    .child(label(name, 13.0, FG).flex_1())
                    .child(label(count.to_string(), 12.0, DIM))
                })
                .collect::<Vec<_>>(),
        )
        .child(section("Favourites").px(px(10.0)).pt(px(16.0)).pb(px(4.0)))
        .child(favourites)
        .child(no_favourites)
        .child(section("Categories").px(px(10.0)).pt(px(16.0)).pb(px(4.0)))
        .child(categories)
        .child(new_category(ctx))
}

/// A category in the sidebar; a category of the user's own can be deleted.
fn category_row(ctx: &Ctx, name: String, n: usize, own: bool) -> View {
    let filter = ctx.filter;
    let f = Filter::Category(name.clone());
    let selected = f.clone();
    let menu_ctx = ctx.clone();
    let menu_name = name.clone();
    side_row(
        move || filter.with(|x| *x == selected),
        move || filter.set(f.clone()),
    )
    .on_context_menu(move |_: &ContextMenuEvent| {
        if !own {
            return;
        }
        let ctx = menu_ctx.clone();
        let name = menu_name.clone();
        // The item acts itself; the answer only says when the menu closed.
        drop(popup_menu(vec![
            MenuItem::new("Delete category").on_select(move || {
                let name = name.clone();
                ctx.edit_prefs(|p| {
                    p.categories.retain(|c| *c != name);
                    p.assignments.retain(|_, c| *c != name);
                });
                if ctx.filter.with_untracked(|f| *f == Filter::Category(name)) {
                    ctx.filter.set(Filter::All);
                }
            }),
        ]));
    })
    .child(icons::folder(14.0, c(DIM)))
    .child(label(name, 13.0, FG).flex_1().truncate())
    .child(label(n.to_string(), 12.0, DIM))
}

/// "New category": a row that turns into a field.
fn new_category(ctx: &Ctx) -> View {
    let editing = signal(false);
    let ctx = ctx.clone();
    view().child(dynamic(move || {
        if !editing.get() {
            return side_row(|| false, move || editing.set(true))
                .child(label("+", 14.0, DIM).w(px(14.0)))
                .child(label("New category", 13.0, DIM).flex_1());
        }
        let ctx = ctx.clone();
        view()
            .h(px(30.0))
            .mx(px(4.0))
            .px(px(8.0))
            .justify_center()
            .border_1()
            .border_color(ca(ACCENT, 0.6))
            .rounded(px(6.0))
            .bg(c(FIELD))
            .child(
                input()
                    .text_size(px(13.0))
                    .text_color(c(FG))
                    .placeholder("Category name")
                    .placeholder_color(rgb(DIM).to_hsla())
                    .auto_focus(true)
                    .on_blur(move || editing.set(false))
                    .on_submit(move |t: &str| {
                        let name = t.trim().to_owned();
                        if !name.is_empty() {
                            ctx.edit_prefs(|p| {
                                if !p.categories.contains(&name) {
                                    p.categories.push(name);
                                }
                            });
                        }
                        editing.set(false);
                    }),
            )
    }))
}

/// The menu a right click on a project opens: favourite, category, hide.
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
    let root = Rc::<str>::from(p.root.as_str());
    let category_items: Vec<MenuItem> = categories
        .into_iter()
        .map(|name| {
            let (id, root) = (id.clone(), root.clone());
            let checked = name == current;
            let text = name.clone();
            action(
                &text,
                Rc::new(move |p: &mut Prefs| {
                    if name == *root {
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
        MenuItem::separator(),
        action(
            if hidden {
                "Show in the list"
            } else {
                "Hide from the list"
            },
            Rc::new(move |p: &mut Prefs| p.toggle_hidden(&hide_id)),
        ),
    ]));
}

/// Leaves the "Hidden" view once it has nothing left to show: its row is gone.
pub fn leave_empty_hidden(ctx: &Ctx) {
    let none_hidden = ctx.prefs.with_untracked(|prefs| {
        ctx.projects
            .with_untracked(|ps| !ps.iter().any(|p| prefs.is_hidden(&p.id)))
    });
    if none_hidden && ctx.filter.with_untracked(|f| *f == Filter::Hidden) {
        ctx.filter.set(Filter::All);
    }
}

struct Alert {
    kind: String,
    color: u32,
    title: String,
    detail: String,
    project: String,
}

/// What deserves a look, worst first.
fn alerts(projects: &[Project], prefs: &Prefs) -> Vec<Alert> {
    let shown: Vec<&Project> = projects
        .iter()
        .filter(|p| !prefs.is_hidden(&p.id))
        .collect();
    let mut out = Vec::new();
    for p in &shown {
        for w in p.worktrees.iter().filter(|w| w.merged && !w.is_main) {
            out.push(Alert {
                kind: "Worktree to clean".into(),
                color: AMBER,
                title: format!("{} · {}", p.name, w.branch.as_deref().unwrap_or("detached")),
                detail: "Branch merged, worktree still there".into(),
                project: p.id.clone(),
            });
        }
    }
    let mut stale: Vec<(&Project, i64)> = shown
        .iter()
        .filter_map(|p| Some((*p, p.changes.oldest_change?)))
        .filter(|(_, t)| now() - t >= 2 * 86_400)
        .collect();
    // The most recent first: very old changes are often abandoned, not urgent.
    stale.sort_by_key(|(_, t)| -t);
    for (p, t) in stale {
        let days = (now() - t) / 86_400;
        out.push(Alert {
            kind: format!("Uncommitted for {days} days"),
            color: AMBER,
            title: p.name.clone(),
            detail: format!(
                "{} changed since {}",
                plural(changed(&p.changes) as usize, "file", "files"),
                day_label(t)
            ),
            project: p.id.clone(),
        });
    }
    for p in &shown {
        if let Some(s) = p.sync.filter(|s| s.behind >= 10) {
            out.push(Alert {
                kind: "Behind upstream".into(),
                color: MUTED,
                title: format!("{} · {}", p.name, p.branch),
                detail: format!("{} behind", plural(s.behind as usize, "commit", "commits")),
                project: p.id.clone(),
            });
        }
    }
    for p in &shown {
        if let Some(s) = p.sync.filter(|s| s.ahead >= 3) {
            out.push(Alert {
                kind: "Not pushed".into(),
                color: MUTED,
                title: format!("{} · {}", p.name, p.branch),
                detail: format!(
                    "{} not pushed yet",
                    plural(s.ahead as usize, "commit", "commits")
                ),
                project: p.id.clone(),
            });
        }
    }
    out.truncate(4);
    out
}

fn summary(ps: &[Project], prefs: &Prefs) -> String {
    let shown: Vec<&Project> = ps.iter().filter(|p| !prefs.is_hidden(&p.id)).collect();
    let with_changes = shown.iter().filter(|p| changed(&p.changes) > 0).count();
    let worktrees: usize = shown.iter().map(|p| p.worktrees.len()).sum();
    let not_pushed = shown
        .iter()
        .filter(|p| p.sync.is_some_and(|s| s.ahead > 0))
        .count();
    format!(
        "{} · {} with changes · {} · {} not pushed",
        plural(shown.len(), "repository", "repositories"),
        with_changes,
        plural(worktrees, "worktree", "worktrees"),
        not_pushed
    )
}

fn alert_card(a: Alert, open: Signal<Option<String>>) -> View {
    let id = a.project;
    view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(6.0))
        .py(px(12.0))
        .px(px(14.0))
        .border_1()
        .border_color(white_a(0.08))
        .rounded(px(10.0))
        .bg(c(FIELD))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(c(0x25_26_2c)))
        .on_press(move || open.set(Some(id.clone())))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(dot(7.0, c(a.color)))
                .child(label(a.kind, 12.0, a.color).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(
            label(a.title, 13.0, FG)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate(),
        )
        .child(label(a.detail, 12.0, MUTED).truncate())
}

/// A grey card in the shape of an alert, while nothing is loaded yet.
fn skeleton_card() -> View {
    view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(10.0))
        .py(px(14.0))
        .px(px(14.0))
        .border_1()
        .border_color(white_a(0.05))
        .rounded(px(10.0))
        .bg(white_a(0.02))
        .child(bar(96.0, 8.0))
        .child(bar(150.0, 9.0))
        .child(bar(120.0, 8.0))
}

/// What the strip shows when nothing needs attention.
fn all_clear() -> View {
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(16.0))
        .border_1()
        .border_color(white_a(0.05))
        .rounded(px(10.0))
        .child(dot(7.0, c(GREEN)))
        .child(label("Nothing needs attention", 13.0, MUTED))
}

fn main(ctx: &Ctx, rows: Memo<Rc<Vec<usize>>>, skeletons: Memo<usize>) -> View {
    let (projects, prefs, open, progress) = (ctx.projects, ctx.prefs, ctx.open, ctx.progress);
    let summary_text = move || {
        if !progress.get().loaded {
            return String::new();
        }
        prefs.with(|pr| projects.with(|ps| summary(ps, pr)))
    };
    let filter = ctx.filter;
    // The strip keeps its height and its 4 slots, so the table never moves.
    let alert_cards = dynamic(move || {
        let strip = view().h(px(ALERTS_H)).flex_none().flex_row().gap(px(12.0));
        if !progress.get().loaded {
            return strip.child(
                (0..ALERT_SLOTS)
                    .map(|_| skeleton_card())
                    .collect::<Vec<_>>(),
            );
        }
        let list = prefs.with(|pr| projects.with(|ps| alerts(ps, pr)));
        if list.is_empty() {
            return strip.child(all_clear());
        }
        let empty = ALERT_SLOTS.saturating_sub(list.len());
        strip
            .child(
                list.into_iter()
                    .map(|a| alert_card(a, open))
                    .collect::<Vec<_>>(),
            )
            .child((0..empty).map(|_| view().flex_1()).collect::<Vec<_>>())
    });
    view()
        .flex_1()
        .min_w(px(0.0))
        .py(px(20.0))
        .px(px(24.0))
        .gap(px(18.0))
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(14.0))
                .child(
                    text(move || filter.with(Filter::title))
                        .text_size(px(22.0))
                        .text_color(c(FG))
                        .font_weight(FontWeight(650))
                        .flex_none()
                        .max_w(px(360.0))
                        .truncate(),
                )
                .child(
                    text(summary_text)
                        .text_size(px(13.0))
                        .text_color(c(MUTED))
                        .flex_1()
                        .truncate(),
                )
                .child(pill_switch(
                    &["Activity", "Name", "Category"],
                    ctx.sort,
                    24.0,
                    13.0,
                )),
        )
        .child(alert_cards)
        .child(table(ctx, rows, skeletons))
}

/// Column widths, as the mockup's grid: flexible name and commit columns.
fn columns<
    A: IntoElement,
    B: IntoElement,
    C: IntoElement,
    D: IntoElement,
    E: IntoElement,
    F: IntoElement,
>(
    row: View,
    cells: (A, B, C, D, E, F),
) -> View {
    let cell = |w: f32| view().w(px(w)).flex_none().flex_row().items_center();
    row.flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .child(
            view()
                .flex_grow(1.7)
                .basis(px(0.0))
                .min_w(px(0.0))
                .child(cells.0),
        )
        .child(cell(120.0).child(cells.1))
        .child(cell(92.0).child(cells.2))
        .child(cell(92.0).child(cells.3))
        .child(
            view()
                .flex_grow(3.0)
                .basis(px(0.0))
                .min_w(px(0.0))
                .child(cells.4),
        )
        .child(cell(120.0).child(cells.5))
}

fn table(ctx: &Ctx, rows: Memo<Rc<Vec<usize>>>, skeletons: Memo<usize>) -> View {
    let head = |s: &'static str| label(s, 11.0, DIM).font_weight(FontWeight::SEMIBOLD);
    let ctx = ctx.clone();
    let open = ctx.open;
    let (projects, prefs) = (ctx.projects, ctx.prefs);
    let id_at = move |at: usize| {
        let i = rows.with_untracked(|r| r.get(at).copied())?;
        projects.with_untracked(|ps| ps.get(i).map(|p| p.id.clone()))
    };
    let empty = dynamic(move || {
        let nothing = rows.with(|r| r.is_empty()) && skeletons.get() == 0;
        nothing.then(|| {
            view().flex_1().items_center().justify_center().child(label(
                "No projects match",
                13.0,
                DIM,
            ))
        })
    });
    let make_list = move |ctx: Ctx| {
        virtual_list(
            move || rows.with(|r| r.len()) + skeletons.get(),
            move |at| {
                let menu_ctx = ctx.clone();
                view()
                    .h(px(ROW_H))
                    .border_b_1()
                    .border_color(white_a(0.05))
                    .cursor(Cursor::Pointer)
                    .hover(|s| s.bg(white_a(0.04)))
                    .test_id(&format!("row-{}", at.index()))
                    .on_press(move || {
                        if let Some(id) = id_at(at.index()) {
                            open.set(Some(id));
                        }
                    })
                    .on_context_menu(move |_: &ContextMenuEvent| {
                        if let Some(id) = id_at(at.index()) {
                            project_menu(&menu_ctx, &id);
                        }
                    })
                    .child(dynamic(move || {
                        let index = rows.with(|r| r.get(at.index()).copied());
                        Some(match index {
                            Some(i) => projects.with(|ps| {
                                let p = &ps[i];
                                let favourite = prefs.with(|pr| pr.is_favourite(&p.id));
                                project_row(p, favourite, prefs)
                            }),
                            None => skeleton_row(at.index()),
                        })
                    }))
            },
        )
        .estimated_item_size(px(ROW_H))
        .initial_scroll_index(0)
        .flex_1()
    };
    // Made again on a new filter or sort, so the list starts at its top row.
    let (filter, sort) = (ctx.filter, ctx.sort);
    let list = dynamic(move || {
        let _ = (filter.get(), sort.get());
        let ctx = ctx.clone();
        untracked(move || make_list(ctx))
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .border_1()
        .border_color(white_a(0.08))
        .rounded(px(10.0))
        .overflow_hidden()
        .bg(c(TABLE))
        .child(columns(
            view().py(px(9.0)).border_b_1().border_color(hairline()),
            (
                head("Project · branch"),
                head("Changes"),
                head("Worktrees"),
                head("Sync"),
                head("Last commit"),
                head("14 days"),
            ),
        ))
        .child(empty)
        .child(view().flex_1().min_h(px(0.0)).child(list))
}

fn bar(w: f32, h: f32) -> View {
    view()
        .w(px(w))
        .h(px(h))
        .rounded(px(h / 2.0))
        .bg(white_a(0.06))
}

/// A grey placeholder in the shape of a project row.
fn skeleton_row(index: usize) -> View {
    // Varied widths, so the placeholders do not read as a striped pattern.
    let w = [0.9, 0.6, 0.75, 0.5, 0.85, 0.65][index % 6];
    let name = view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(view().size(px(30.0)).rounded(px(7.0)).bg(white_a(0.05)))
        .child(
            view()
                .gap(px(6.0))
                .child(bar(140.0 * w, 9.0))
                .child(bar(90.0 * w, 8.0)),
        );
    columns(
        view().flex_1(),
        (
            name,
            bar(60.0, 8.0),
            bar(24.0, 8.0),
            bar(44.0, 8.0),
            bar(260.0 * w, 9.0),
            bar(96.0, 8.0),
        ),
    )
}

fn project_row(p: &Project, favourite: bool, prefs: Signal<Prefs>) -> View {
    let id = p.id.clone();
    let star = view()
        .size(px(18.0))
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .hover(|s| s.bg(white_a(0.08)))
        .on_press(move || {
            prefs.update(|pr| pr.toggle_favourite(&id));
            prefs.with_untracked(crate::data::save_prefs);
        })
        .child(icons::star(
            11.0,
            if favourite { c(AMBER) } else { white_a(0.16) },
        ));
    let name = view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .min_w(px(0.0))
        .child(tile(&p.name, 30.0))
        .child(
            view()
                .min_w(px(0.0))
                .flex_1()
                .gap(px(1.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            label(p.name.clone(), 13.0, FG)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(star),
                )
                .child(mono(p.branch.clone(), 12.0, MUTED).truncate()),
        );
    let ch = &p.changes;
    let changes = if changed(ch) > 0 {
        view()
            .flex_row()
            .gap(px(5.0))
            .child(
                label(plural(changed(ch) as usize, "file", "files"), 12.0, AMBER)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(label(format!("+{}", ch.added), 12.0, GREEN))
            .child(label(format!("−{}", ch.deleted), 12.0, RED))
    } else {
        view().child(label("Clean", 12.0, DIM))
    };
    let worktrees = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(icons::worktree(13.0, c(DIM)))
        .child(label(p.worktrees.len().to_string(), 13.0, FG));
    let sync = match p.sync {
        Some(s) => mono(format!("↑{} ↓{}", s.ahead, s.behind), 12.0, FG2),
        None => label("No upstream", 12.0, DIM),
    };
    let last = match &p.last_commit {
        Some(cm) => view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .min_w(px(0.0))
            .child(commit_line(
                cm.kind.as_deref(),
                cm.scope.as_deref(),
                &cm.subject,
            ))
            .child(label(ago(cm.time), 12.0, DIM).flex_none()),
        None => view().child(label("No commits", 12.0, DIM)),
    };
    let bars = view()
        .flex_row()
        .items_end()
        .gap(px(2.0))
        .h(px(22.0))
        .child(p.activity.iter().map(|&n| {
            let n = u8::try_from(n.min(9)).unwrap_or(9);
            let (h, color) = if n == 0 {
                (2.0, white_a(0.10))
            } else {
                let n = f32::from(n);
                (4.0 + n * 2.0, ca(ACCENT, 0.35 + n * 0.07))
            };
            view().w(px(6.0)).h(px(h)).rounded(px(1.0)).bg(color)
        }));
    columns(
        view().flex_1(),
        (name, changes, worktrees, sync, last, bars),
    )
}
