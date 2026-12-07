//! The dashboard: every project, what needs attention, and filters.

use std::rc::Rc;

use gitublo_core::{MergeStatus, PipelineStatus, Project, RemoteKind};
use nsh_core::element::desktop::{MenuItem, popup_menu, title_bar as window_title_bar};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::data::{MergeRequests, Prefs, default_category};
use crate::icons;
use crate::merge_requests::{local, mr_line, of_branch};
use crate::style::{
    ACCENT, AMBER, CHROME, DIM, FG, FG2, FIELD, GREEN, MUTED, PURPLE, RED, TABLE, ago, ago_long, c,
    ca, changed, day_label, hairline, now, plural, tilde, white_a,
};
use crate::widgets::{commit_line, dot, key_cap, label, mono, pill_switch, section, tile};
use crate::{Ctx, Focus};

const SIDEBAR_W: f32 = 236.0;
const ROW_H: f32 = 52.0;
const IDLE_DAYS: i64 = 30;
/// Placeholder rows on a first run: enough to fill a tall window.
const SKELETON_ROWS: usize = 30;
/// The "Needs attention" strip keeps this height whatever it holds.
const ALERTS_H: f32 = 86.0;
const ALERT_SLOTS: usize = 4;
const MR_W: f32 = 200.0;
/// The height of a category's header in the list sorted by category.
const HEADER_H: f32 = 30.0;
/// The sort switch's "Category" choice.
const BY_CATEGORY: usize = 2;
/// A category header's fill: a step above the table's, and opaque.
const CATEGORY_BG: u32 = 0x24_25_2b;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Changes,
    NotPushed,
    MergeRequests,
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
            Filter::MergeRequests => "Open merge requests",
            Filter::Behind => "Behind upstream",
            Filter::Idle => "Idle for 30 days",
            Filter::Hidden => "Hidden",
            Filter::Category(name) => name,
        }
        .to_owned()
    }

    fn keeps(&self, p: &Project, prefs: &Prefs, mrs: &MergeRequests) -> bool {
        if prefs.is_hidden(&p.id) != (*self == Filter::Hidden) {
            return false;
        }
        match self {
            Filter::All | Filter::Hidden => true,
            Filter::Changes => changed(&p.changes) > 0,
            Filter::NotPushed => p.sync.is_some_and(|s| s.ahead > 0),
            Filter::MergeRequests => mrs.get(&p.id).is_some_and(|l| local(p, l).next().is_some()),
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
    mrs: &MergeRequests,
    filter: &Filter,
    matches: Option<&[String]>,
    sort: usize,
) -> Vec<usize> {
    let mut rows: Vec<usize> = projects
        .iter()
        .enumerate()
        .filter(|(_, p)| filter.keeps(p, prefs, mrs))
        // While the palette has a query, the projects it matched.
        .filter(|(_, p)| matches.is_none_or(|m| m.contains(&p.id)))
        .map(|(i, _)| i)
        .collect();
    let last = |i: &usize| projects[*i].last_commit.as_ref().map_or(0, |c| c.time);
    match sort {
        1 => rows.sort_by_key(|i| projects[*i].name.to_lowercase()),
        BY_CATEGORY => {
            // The sidebar's order: the largest category first.
            let order: std::collections::HashMap<String, usize> = prefs
                .all_categories(projects)
                .into_iter()
                .enumerate()
                .map(|(at, name)| (name.to_lowercase(), at))
                .collect();
            let rank = |i: &usize| {
                let name = prefs.category(&projects[*i]).to_lowercase();
                order.get(&name).copied().unwrap_or(usize::MAX)
            };
            rows.sort_by_key(|i| (rank(i), -last(i)));
        }
        _ => rows.sort_by_key(|i| -last(i)),
    }
    rows
}

/// A line of the table: a category's header, or the project at a position in the rows.
#[derive(Clone, PartialEq)]
enum Line {
    Header(String, usize),
    Row(usize),
}

/// The table's lines: the rows, with a header before each category when the
/// list is sorted by category and shows more than one.
fn lines_of(
    rows: &[usize],
    projects: &[Project],
    prefs: &Prefs,
    filter: &Filter,
    sort: usize,
) -> Vec<Line> {
    let grouped = sort == BY_CATEGORY && !matches!(filter, Filter::Category(_));
    if !grouped {
        return (0..rows.len()).map(Line::Row).collect();
    }
    let names = prefs.all_categories(projects);
    let category = |at: usize| {
        let own = prefs.category(&projects[rows[at]]);
        names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(own))
            .cloned()
            .unwrap_or_else(|| own.to_owned())
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let name = category(at);
        let count = (at..rows.len())
            .take_while(|&i| category(i) == name)
            .count();
        out.push(Line::Header(name, count));
        out.extend((at..at + count).map(Line::Row));
        at += count;
    }
    out
}

fn line_height(line: Option<&Line>) -> f64 {
    match line {
        Some(Line::Header(..)) => f64::from(HEADER_H),
        _ => f64::from(ROW_H),
    }
}

pub fn dashboard(ctx: &Ctx) -> View {
    let (filter, matches, sort) = (ctx.filter, ctx.matches, ctx.sort);
    let (projects, prefs, mrs) = (ctx.projects, ctx.prefs, ctx.mrs);
    let rows = computed(move || {
        let f = filter.get();
        let m = matches.get();
        let s = sort.get();
        // Only the "Open merge requests" view depends on them.
        let rows = |mr: &MergeRequests| {
            prefs.with(|pr| {
                projects.with(|ps| visible_rows(ps, pr, mr, &f, m.as_deref().map(Vec::as_slice), s))
            })
        };
        Rc::new(if f == Filter::MergeRequests {
            mrs.with(rows)
        } else {
            rows(&MergeRequests::new())
        })
    });
    let lines = computed(move || {
        let (f, s) = (filter.get(), sort.get());
        rows.with(|r| prefs.with(|pr| projects.with(|ps| Rc::new(lines_of(r, ps, pr, &f, s)))))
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
    let list = element_ref();
    bind_keys(ctx, rows, lines, list);
    reveal_asked(ctx, rows, lines, list);
    view().flex_1().child(title_bar(ctx)).child(
        view()
            .flex_1()
            .flex_row()
            .min_h(px(0.0))
            .child(sidebar(ctx))
            .child(main(ctx, rows, lines, skeletons, list)),
    )
}

/// The arrows move the selected row, Enter opens it. They work from the
/// search field too: type, then pick a project without the mouse.
fn bind_keys(ctx: &Ctx, rows: Memo<Rc<Vec<usize>>>, lines: Memo<Rc<Vec<Line>>>, list: ElementRef) {
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    let (projects, selected) = (ctx.projects, ctx.selected);
    let id_at = move |at: usize| {
        let i = rows.with_untracked(|r| r.get(at).copied())?;
        projects.with_untracked(|ps| ps.get(i).map(|p| p.id.clone()))
    };
    let position = move || {
        let id = selected.get_untracked()?;
        rows.with_untracked(|r| {
            projects.with_untracked(|ps| r.iter().position(|i| ps[*i].id == id))
        })
    };
    let step = move |down: bool| {
        let count = rows.with_untracked(|r| r.len());
        if count == 0 {
            return;
        }
        let next = match position() {
            Some(at) if down => (at + 1).min(count - 1),
            Some(at) => at.saturating_sub(1),
            None => 0,
        };
        selected.set(id_at(next));
        reveal(list, lines, next);
    };
    let repeat = KeyOptions {
        repeat: true,
        ..always
    };
    on_key_with("down", repeat, move |_| step(true));
    on_key_with("up", repeat, move |_| step(false));
    let open = ctx.open;
    let open_selected = move |_: &str| {
        let id = position().map_or_else(|| id_at(0), id_at);
        if let Some(id) = id {
            open.set(Some(id));
        }
    };
    on_key_with("enter", always, open_selected);
    on_key("mod+down", open_selected);
    // A new filter, sort or search starts from no selection.
    let (filter, matches, sort) = (ctx.filter, ctx.matches, ctx.sort);
    let first = std::cell::Cell::new(true);
    effect(move || {
        let _ = (filter.get(), matches.get(), sort.get());
        if !first.replace(false) {
            untracked(|| selected.set(None));
        }
    });
}

/// Selects the project `ctx.reveal` names once its row is in the list, and
/// scrolls to it.
fn reveal_asked(
    ctx: &Ctx,
    rows: Memo<Rc<Vec<usize>>>,
    lines: Memo<Rc<Vec<Line>>>,
    list: ElementRef,
) {
    let (asked, projects, selected) = (ctx.reveal, ctx.projects, ctx.selected);
    effect(move || {
        let Some(id) = asked.get() else { return };
        let at =
            rows.with(|r| projects.with_untracked(|ps| r.iter().position(|i| ps[*i].id == id)));
        if let Some(at) = at {
            untracked(|| {
                selected.set(Some(id));
                asked.set(None);
            });
            reveal(list, lines, at);
        }
    });
}

/// Brings the dashboard to the project `id`: a view that shows it, then
/// its row selected and in view.
pub fn show_project(ctx: &Ctx, id: &str) {
    let shown = ctx.prefs.with_untracked(|pr| {
        ctx.projects.with_untracked(|ps| {
            let Some(i) = ps.iter().position(|p| p.id == id) else {
                return false;
            };
            let (f, s) = (ctx.filter.get_untracked(), ctx.sort.get_untracked());
            visible_rows(ps, pr, &MergeRequests::new(), &f, None, s).contains(&i)
        })
    });
    batch(|| {
        ctx.open.set(None);
        if !shown {
            let hidden = ctx.prefs.with_untracked(|p| p.is_hidden(id));
            ctx.filter
                .set(if hidden { Filter::Hidden } else { Filter::All });
        }
    });
    // After the list is drawn again, and after a new view has cleared the selection.
    let (asked, id) = (ctx.reveal, id.to_owned());
    set_timeout(std::time::Duration::from_millis(80), move || {
        asked.set(Some(id.clone()));
    });
}

/// Scrolls the list so the project at position `at` of the rows shows, only
/// when it is out of view. A header stuck at the top covers the row under it.
fn reveal(list: ElementRef, lines: Memo<Rc<Vec<Line>>>, at: usize) {
    let lines = lines.get_untracked();
    let Some(line) = lines.iter().position(|l| *l == Line::Row(at)) else {
        return;
    };
    let grouped = matches!(lines.first(), Some(Line::Header(..)));
    let y = move |to: usize| -> f64 { lines.iter().take(to).map(|l| line_height(Some(l))).sum() };
    spawn(async move {
        let (Some(pos), Some(size)) = (list.measure_scroll_position().await, list.measure().await)
        else {
            return;
        };
        let index = usize::try_from(pos.index).unwrap_or(usize::MAX);
        let stuck = if grouped { HEADER_H } else { 0.0 };
        let sticky = f64::from(stuck);
        let top = y(index) + f64::from(pos.offset.0) + sticky;
        let height = f64::from(size.frame.size.height.0) - sticky;
        let start = y(line);
        let end = start + f64::from(ROW_H);
        let target = u32::try_from(line).unwrap_or(u32::MAX);
        if start < top {
            // A positive offset leaves room above the row for the stuck header.
            list.scroll_to_index(target, percentage(0.0), Points(stuck), false);
        } else if end > top + height {
            list.scroll_to_index(target, percentage(1.0), Points(0.0), false);
        }
    });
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

fn title_bar(ctx: &Ctx) -> View {
    let status = ctx.clone();
    let progress = ctx.progress;
    let palette = ctx.palette;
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
                .cursor(Cursor::Pointer)
                .hover(|s| s.border_color(white_a(0.18)))
                .on_press(move || palette.set(true))
                .test_id("search-box")
                .child(icons::search(14.0, c(MUTED)))
                .child(label("Search…", 13.0, MUTED).flex_1())
                .child(key_cap("mod+k")),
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
            ctx.projects.with(|ps| {
                ctx.prefs
                    .with(|prefs| ctx.mrs.with(|mrs| side_lists(&ctx, ps, prefs, mrs)))
            })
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

fn side_lists(ctx: &Ctx, ps: &[Project], prefs: &Prefs, mrs: &MergeRequests) -> View {
    let filter = ctx.filter;
    let count = |f: Filter| ps.iter().filter(|p| f.keeps(p, prefs, mrs)).count();
    let hidden = count(Filter::Hidden);
    let mut views: Vec<(Filter, AdaptiveColor)> = vec![
        (Filter::All, c(ACCENT)),
        (Filter::Changes, c(AMBER)),
        (Filter::NotPushed, c(GREEN)),
        (Filter::MergeRequests, c(PURPLE)),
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
            let icon = category_icon(&name, ps);
            category_row(ctx, name, n, own, icon)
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

/// The mark of the server a category is named after; a folder for the others.
fn category_icon(name: &str, ps: &[Project]) -> Svg {
    let kind = ps
        .iter()
        .filter_map(|p| p.remote.as_ref())
        .find(|r| r.host == name)
        .map(|r| r.kind);
    match kind {
        Some(RemoteKind::GitLab) => icons::gitlab(14.0, c(DIM)),
        Some(RemoteKind::GitHub) => icons::github(14.0, c(DIM)),
        Some(RemoteKind::Other) => icons::server(14.0, c(DIM)),
        None => icons::folder(14.0, c(DIM)),
    }
}

/// A category in the sidebar; a category of the user's own can be deleted.
fn category_row(ctx: &Ctx, name: String, n: usize, own: bool, icon: Svg) -> View {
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
    .child(icon)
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
        let field = element_ref();
        view()
            .h(px(30.0))
            .mx(px(4.0))
            .px(px(8.0))
            .justify_center()
            .border_1()
            .border_color(ca(ACCENT, 0.6))
            .rounded(px(6.0))
            .bg(c(FIELD))
            .cursor(Cursor::Text)
            .on_press(move || field.focus())
            .test_id("new-category-box")
            .child(
                input()
                    .element_ref(&field)
                    .test_id("new-category")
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
        last,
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
    /// The merge request the card is about, shown when the project opens.
    focus: Option<Focus>,
}

/// What deserves a look, worst first.
fn alerts(projects: &[Project], prefs: &Prefs, mrs: &MergeRequests) -> Vec<Alert> {
    let shown: Vec<&Project> = projects
        .iter()
        .filter(|p| !prefs.is_hidden(&p.id))
        .collect();
    let mut out = Vec::new();
    let (mut failed, mut conflicts) = (Vec::new(), Vec::new());
    for p in &shown {
        let Some(list) = mrs.get(&p.id) else { continue };
        for m in local(p, list) {
            let card = |kind: &str, color: u32| Alert {
                kind: kind.into(),
                color,
                title: format!("{} · {}", p.name, m.reference()),
                detail: m.title.clone(),
                project: p.id.clone(),
                focus: Some(Focus::MergeRequest {
                    branch: m.source_branch.clone(),
                    number: m.number,
                }),
            };
            if m.pipeline == Some(PipelineStatus::Failed) {
                failed.push(card("Pipeline failed", RED));
            }
            if m.merge_status == MergeStatus::Conflicts {
                conflicts.push(card("Conflicts", AMBER));
            }
        }
    }
    out.append(&mut failed);
    out.append(&mut conflicts);
    for p in &shown {
        for w in p.worktrees.iter().filter(|w| w.merged && !w.is_main) {
            out.push(Alert {
                kind: "Worktree to clean".into(),
                color: AMBER,
                title: format!("{} · {}", p.name, w.branch.as_deref().unwrap_or("detached")),
                detail: "Branch merged, worktree still there".into(),
                project: p.id.clone(),
                focus: None,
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
            focus: None,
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
                focus: None,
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
                focus: None,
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

fn alert_card(a: Alert, ctx: &Ctx) -> View {
    let id = a.project;
    let focus = a.focus;
    let (open, next) = (ctx.open, ctx.focus.clone());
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
        .on_press(move || {
            next.replace(focus.clone());
            open.set(Some(id.clone()));
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w(px(0.0))
                .child(dot(7.0, c(a.color)))
                .child(
                    label(a.kind, 12.0, a.color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .min_w(px(0.0))
                        .truncate(),
                ),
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

fn main(
    ctx: &Ctx,
    rows: Memo<Rc<Vec<usize>>>,
    lines: Memo<Rc<Vec<Line>>>,
    skeletons: Memo<usize>,
    list: ElementRef,
) -> View {
    let (projects, prefs, mrs, progress) = (ctx.projects, ctx.prefs, ctx.mrs, ctx.progress);
    let card_ctx = ctx.clone();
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
        let list = prefs.with(|pr| projects.with(|ps| mrs.with(|m| alerts(ps, pr, m))));
        if list.is_empty() {
            return strip.child(all_clear());
        }
        let empty = ALERT_SLOTS.saturating_sub(list.len());
        strip
            .child(
                list.into_iter()
                    .map(|a| alert_card(a, &card_ctx))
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
        .child(table(ctx, rows, lines, skeletons, list))
}

/// Column widths, as the mockup's grid: flexible name and commit columns.
fn columns<
    A: IntoElement,
    B: IntoElement,
    C: IntoElement,
    D: IntoElement,
    E: IntoElement,
    F: IntoElement,
    G: IntoElement,
>(
    row: View,
    cells: (A, B, C, D, E, F, G),
) -> View {
    // A narrow window drops the least useful columns first, so the name and
    // the commit keep room. `hide_below` is a window width in points.
    let cell = |w: f32, hide_below: f32| {
        view()
            .w(px(w))
            .flex_none()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .style_when(
                move || window().width.0 < hide_below,
                nsh_core::element::StyleRefinement::hidden,
            )
    };
    row.flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .child(
            view()
                .flex_grow(1.7)
                .basis(px(0.0))
                .min_w(px(200.0))
                .overflow_hidden()
                .child(cells.0),
        )
        .child(cell(120.0, 0.0).child(cells.1))
        .child(cell(92.0, 1320.0).child(cells.2))
        .child(cell(92.0, 1220.0).child(cells.3))
        .child(cell(MR_W, 1100.0).child(cells.4))
        .child(
            view()
                .flex_grow(3.0)
                .basis(px(0.0))
                .min_w(px(160.0))
                .overflow_hidden()
                .child(cells.5),
        )
        .child(cell(120.0, 1440.0).child(cells.6))
}

fn table(
    ctx: &Ctx,
    rows: Memo<Rc<Vec<usize>>>,
    lines: Memo<Rc<Vec<Line>>>,
    skeletons: Memo<usize>,
    list_ref: ElementRef,
) -> View {
    let head = |s: &'static str| label(s, 11.0, DIM).font_weight(FontWeight::SEMIBOLD);
    let ctx = ctx.clone();
    let empty = dynamic(move || {
        let nothing = lines.with(|r| r.is_empty()) && skeletons.get() == 0;
        nothing.then(|| {
            view().flex_1().items_center().justify_center().child(label(
                "No projects match",
                13.0,
                DIM,
            ))
        })
    });
    // Where the category headers are: they stick to the top while scrolled past.
    let headers = computed(move || {
        lines.with(|l| {
            l.iter()
                .enumerate()
                .filter(|(_, l)| matches!(l, Line::Header(..)))
                .map(|(at, _)| at)
                .collect::<Vec<usize>>()
        })
    });
    let make_list = move |ctx: Ctx, sticky: Vec<usize>| {
        virtual_list(
            move || lines.with(|r| r.len()) + skeletons.get(),
            move |at| {
                let ctx = ctx.clone();
                dynamic(move || {
                    let line = lines.with(|l| l.get(at.index()).cloned());
                    Some(match line {
                        Some(Line::Header(name, count)) => {
                            let icon = ctx.projects.with(|ps| category_icon(&name, ps));
                            category_header(&name, count, icon)
                        }
                        Some(Line::Row(_)) => line_row(&ctx, rows, lines, at.index()),
                        None => view()
                            .h(px(ROW_H))
                            .border_b_1()
                            .border_color(white_a(0.05))
                            .child(skeleton_row(at.index())),
                    })
                })
            },
        )
        .estimated_item_size(px(ROW_H))
        .initial_scroll_index(0)
        .sticky_header_indices(sticky)
        .element_ref(&list_ref)
        .flex_1()
    };
    // Made again on a new filter or sort, so the list starts at its top row,
    // and when the headers move: their places are fixed in the list.
    let (filter, sort) = (ctx.filter, ctx.sort);
    let list = dynamic(move || {
        let _ = (filter.get(), sort.get());
        let sticky = headers.get();
        let ctx = ctx.clone();
        untracked(move || make_list(ctx, sticky))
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
                head("MR · CI"),
                head("Last commit"),
                head("14 days"),
            ),
        ))
        .child(empty)
        .child(view().flex_1().min_h(px(0.0)).child(list))
}

/// The line before a category's projects, when the list is sorted by category.
/// Opaque, as it sticks over the rows that scroll under it.
fn category_header(name: &str, count: usize, icon: Svg) -> View {
    view()
        .h(px(HEADER_H))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .bg(c(CATEGORY_BG))
        .border_t_1()
        .border_b_1()
        .border_color(hairline())
        .test_id(&format!("category-{name}"))
        .child(icon)
        .child(
            label(name.to_owned(), 12.0, FG2)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .flex_shrink(1.0)
                .min_w(px(0.0)),
        )
        .child(label(plural(count, "project", "projects"), 11.0, DIM).flex_none())
}

/// A project's line of the table, at line `at`.
fn line_row(ctx: &Ctx, rows: Memo<Rc<Vec<usize>>>, lines: Memo<Rc<Vec<Line>>>, at: usize) -> View {
    let (open, selected) = (ctx.open, ctx.selected);
    let (projects, prefs, mrs) = (ctx.projects, ctx.prefs, ctx.mrs);
    let id_at = move || {
        let Some(Line::Row(r)) = lines.with_untracked(|l| l.get(at).cloned()) else {
            return None;
        };
        let i = rows.with_untracked(|rs| rs.get(r).copied())?;
        projects.with_untracked(|ps| ps.get(i).map(|p| p.id.clone()))
    };
    let menu_ctx = ctx.clone();
    view()
        .h(px(ROW_H))
        .border_b_1()
        .border_color(white_a(0.05))
        .cursor(Cursor::Pointer)
        .bg(move || {
            let on = selected.with(|s| s.as_ref().is_some_and(|s| id_at().as_ref() == Some(s)));
            if on { ca(ACCENT, 0.14) } else { white_a(0.0) }
        })
        .hover(|s| s.bg(white_a(0.04)))
        .test_id(&format!("row-{at}"))
        .on_press(move || {
            if let Some(id) = id_at() {
                open.set(Some(id));
            }
        })
        .on_context_menu(move |_: &ContextMenuEvent| {
            if let Some(id) = id_at() {
                project_menu(&menu_ctx, &id);
            }
        })
        .child(dynamic(move || {
            let index = lines.with(|l| match l.get(at) {
                Some(Line::Row(r)) => rows.with(|rs| rs.get(*r).copied()),
                _ => None,
            })?;
            Some(projects.with(|ps| {
                let p = &ps[index];
                let favourite = prefs.with(|pr| pr.is_favourite(&p.id));
                let mr = mrs.with(|m| mr_cell(p, m));
                project_row(p, favourite, prefs, mr)
            }))
        }))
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
            bar(120.0 * w, 8.0),
            bar(260.0 * w, 9.0),
            bar(96.0, 8.0),
        ),
    )
}

/// The project's tile, name, favourite star and branch.
fn name_cell(p: &Project, favourite: bool, prefs: Signal<Prefs>) -> View {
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
    view()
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
                        .min_w(px(0.0))
                        .child(
                            label(p.name.clone(), 13.0, FG)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_shrink(1.0)
                                .min_w(px(0.0))
                                .truncate(),
                        )
                        .child(view().flex_none().child(star)),
                )
                .child(mono(p.branch.clone(), 12.0, MUTED).truncate()),
        )
}

fn project_row(p: &Project, favourite: bool, prefs: Signal<Prefs>, mr: View) -> View {
    let name = name_cell(p, favourite, prefs);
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
            // A fixed slot, so subjects end and times line up at the same x on every row.
            .child(
                label(ago(cm.time), 12.0, DIM)
                    .tabular_nums()
                    .text_right()
                    .w(px(56.0))
                    .flex_none(),
            ),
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
        (name, changes, worktrees, sync, mr, last, bars),
    )
}

/// The merge request of the current branch, or how many others are open.
fn mr_cell(p: &Project, mrs: &MergeRequests) -> View {
    let cell = view().flex_1().min_w(px(0.0));
    let Some(list) = mrs.get(&p.id).filter(|l| !l.is_empty()) else {
        return cell;
    };
    match of_branch(list, &p.branch) {
        Some(m) => cell.child(mr_line(m, 12.0, true)),
        None => cell.child(label(format!("{} open", list.len()), 12.0, DIM)),
    }
}
