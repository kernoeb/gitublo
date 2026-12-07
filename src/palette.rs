//! The command palette (`mod+k`): one field that finds projects, branches,
//! merge requests, recent commits and actions, from any screen.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::search::{self, Action, Corpus, Group, Hit, Results, Target};
use crate::style::{ACCENT, BG, DIM, FG, FIELD, MONO, MUTED, c, ca, hairline, white_a};
use crate::widgets::{dot, label, section, tile};
use crate::{Ctx, Focus, icons, keys};

const WIDTH: f32 = 640.0;
const MAX_HEIGHT: f32 = 480.0;
const ROW_H: f32 = 34.0;

/// A value shared without copies; two are equal only when they are the same.
#[derive(Clone)]
struct Same<T>(T);

impl<T> PartialEq for Same<Arc<T>> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> PartialEq for Same<Rc<T>> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A line of the list: a result, or the row that shows the rest of a group.
#[derive(Clone)]
enum Row {
    Hit(Hit),
    More(Group, usize),
}

/// The rows of each group, in the order they show.
fn rows_of(results: &Results, expanded: Option<Group>) -> Vec<(Group, Vec<Row>)> {
    results
        .groups
        .iter()
        .map(|(g, hits, total)| {
            let mut rows: Vec<Row> = hits.iter().cloned().map(Row::Hit).collect();
            if expanded != Some(*g) && *total > hits.len() {
                rows.push(Row::More(*g, total - hits.len()));
            }
            (*g, rows)
        })
        .collect()
}

/// The palette over the window, while `ctx.palette` is on.
pub fn overlay(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    let open = ctx.palette;
    dynamic(move || open.get().then(|| palette(&ctx)))
}

fn palette(ctx: &Ctx) -> View {
    let query = signal(String::new());
    let expanded = signal(None::<Group>);
    let selected = signal(0usize);
    let results = signal(Same(Rc::new(Results::default())));
    let corpus = signal(Same(Arc::new(Corpus {
        entries: Vec::new(),
        names: HashMap::new(),
        commits: ctx.commit_index.clone(),
    })));
    keep_corpus(ctx, corpus);
    run_searches(query, expanded, corpus, results);
    let flat = computed(move || {
        results.with(|r| {
            Same(Rc::new(
                rows_of(&r.0, expanded.get())
                    .into_iter()
                    .flat_map(|(_, rows)| rows)
                    .collect::<Vec<Row>>(),
            ))
        })
    });
    let field = element_ref();
    let refs: Rc<RefCell<Vec<ElementRef>>> = Rc::default();
    bind_keys(ctx, selected, flat, expanded, results);
    reveal_selected(selected, refs.clone());
    let close = ctx.palette;
    let list = {
        let ctx = ctx.clone();
        dynamic(move || {
            let groups = results.with(|r| rows_of(&r.0, expanded.get()));
            refs.borrow_mut().clear();
            if groups.is_empty() {
                return view().py(px(18.0)).items_center().child(label(
                    "Nothing matches",
                    13.0,
                    DIM,
                ));
            }
            let mut at = 0;
            let mut body = view().py(px(6.0));
            for (g, rows) in groups {
                body = body.child(section(g.title()).px(px(16.0)).pt(px(8.0)).pb(px(4.0)));
                for row in rows {
                    let handle = element_ref();
                    refs.borrow_mut().push(handle);
                    body = body
                        .child(row_view(&ctx, &row, at, selected, expanded).element_ref(&handle));
                    at += 1;
                }
            }
            body
        })
    };
    // On the dashboard the table behind follows the query. Closing the
    // palette, by Escape or by opening a result, gives the table back whole.
    let matches = ctx.matches;
    cleanup(move || matches.set(None));
    effect(move || {
        let found = results.with(|r| r.0.projects.clone());
        untracked(|| matches.set(found.map(Rc::new)));
    });
    let input_row = input_row(field, query, expanded, selected);
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
        .items_center()
        .test_id("palette")
        .child(
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .bg(rgb(BG).opacity(0.6))
                .test_id("palette-backdrop")
                .on_press(move || close.set(false)),
        )
        .child(
            view()
                .mt(px(72.0))
                .w(px(WIDTH))
                .max_h(px(MAX_HEIGHT))
                .rounded(px(12.0))
                .border_1()
                .border_color(white_a(0.12))
                .bg(c(FIELD))
                .overflow_hidden()
                .child(input_row)
                .child(scroll().flex_shrink(1.0).min_h(px(0.0)).child(list))
                .child(footer()),
        )
}

/// Searches again on each change of the query, off the UI thread. A search
/// that ends after a newer one started is dropped.
fn run_searches(
    query: Signal<String>,
    expanded: Signal<Option<Group>>,
    corpus: Signal<Same<Arc<Corpus>>>,
    results: Signal<Same<Rc<Results>>>,
) {
    let generation = Rc::new(Cell::new(0u64));
    effect(move || {
        let q = query.get();
        let open = expanded.get();
        let all = corpus.get().0;
        let current = generation.get() + 1;
        generation.set(current);
        // With no query only a few entries show, and no commits: at once.
        if q.trim().is_empty() || q.trim() == ">" {
            results.set(Same(Rc::new(search::search(&all, &q, open))));
            return;
        }
        let latest = generation.clone();
        let asked = Instant::now();
        spawn(async move {
            let shown = q.clone();
            let found = blocking(move || {
                let started = Instant::now();
                let r = search::search(&all, &q, open);
                (r, started.elapsed())
            })
            .await;
            if latest.get() != current {
                return;
            }
            if let Ok((r, took)) = found {
                if search::timing() {
                    log::info!(
                        "palette {shown:?}: matched in {:.1} ms, shown {:.1} ms after the key",
                        took.as_secs_f64() * 1000.0,
                        asked.elapsed().as_secs_f64() * 1000.0
                    );
                }
                results.set(Same(Rc::new(r)));
            }
        });
    });
}

/// The palette's keys. Bound while it shows, so they win over the screen's.
fn bind_keys(
    ctx: &Ctx,
    selected: Signal<usize>,
    flat: Memo<Same<Rc<Vec<Row>>>>,
    expanded: Signal<Option<Group>>,
    results: Signal<Same<Rc<Results>>>,
) {
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    let repeat = KeyOptions {
        repeat: true,
        ..always
    };
    let close = ctx.palette;
    on_key_with("escape", always, move |_| {
        keys::used_escape();
        close.set(false);
    });
    let step = move |down: bool| {
        let count = flat.with_untracked(|f| f.0.len());
        if count == 0 {
            return;
        }
        selected.update(|s| {
            *s = if down {
                (*s + 1).min(count - 1)
            } else {
                s.saturating_sub(1)
            };
        });
    };
    on_key_with("down", repeat, move |_| step(true));
    on_key_with("up", repeat, move |_| step(false));
    // The first row of each group, by position in the list.
    let starts = move || {
        results.with_untracked(|r| {
            let mut at = 0;
            rows_of(&r.0, expanded.get_untracked())
                .iter()
                .map(|(_, rows)| {
                    let start = at;
                    at += rows.len();
                    start
                })
                .collect::<Vec<usize>>()
        })
    };
    on_key_with("tab", always, move |_| {
        let s = selected.get_untracked();
        let next = starts().into_iter().find(|&g| g > s);
        if let Some(next) = next.or_else(|| starts().first().copied()) {
            selected.set(next);
        }
    });
    on_key_with("shift+tab", always, move |_| {
        let s = selected.get_untracked();
        let list = starts();
        let current = list.iter().rposition(|&g| g <= s).unwrap_or(0);
        let previous = if current == 0 {
            list.len().saturating_sub(1)
        } else {
            current - 1
        };
        if let Some(&at) = list.get(previous) {
            selected.set(at);
        }
    });
    for (keystroke, alt) in [("enter", false), ("mod+enter", true)] {
        let ctx = ctx.clone();
        on_key_with(keystroke, always, move |_| {
            let row = flat.with_untracked(|f| f.0.get(selected.get_untracked()).cloned());
            if let Some(row) = row {
                act(&ctx, &row, alt, expanded);
            }
        });
    }
}

/// Keeps the selected row in view.
fn reveal_selected(selected: Signal<usize>, refs: Rc<RefCell<Vec<ElementRef>>>) {
    effect(move || {
        let at = selected.get();
        let Some(row) = refs.borrow().get(at).copied() else {
            return;
        };
        let mut options = RevealOptions::default();
        options.vertical = ScrollAlignment::Nearest;
        options.animated = false;
        row.reveal(options);
    });
}

/// What Enter (or `mod+enter`, `alt`) does on `row`.
fn act(ctx: &Ctx, row: &Row, alt: bool, expanded: Signal<Option<Group>>) {
    let hit = match row {
        Row::More(g, _) => {
            expanded.set(Some(*g));
            return;
        }
        Row::Hit(hit) => hit,
    };
    ctx.palette.set(false);
    match &hit.target {
        Target::Project(id) if alt => {
            if let Some(p) = ctx.project(id) {
                keys::open_online(ctx, &p, None);
            }
        }
        Target::Project(id) => ctx.go(id, None),
        Target::Worktree { project, .. } if alt => {
            if let Some(p) = ctx.project(project) {
                keys::open_online(ctx, &p, Some(&hit.title));
            }
        }
        Target::Worktree { project, path } => {
            ctx.go(project, Some(Focus::Worktree(path.clone())));
        }
        Target::MergeRequest { url, .. } if alt => {
            crate::merge_requests::open_in_browser(url.clone());
        }
        Target::MergeRequest {
            project,
            branch,
            number,
            ..
        } => ctx.go(
            project,
            Some(Focus::MergeRequest {
                branch: branch.clone(),
                number: *number,
            }),
        ),
        Target::Commit { project, sha } => ctx.go(project, Some(Focus::Commit(sha.clone()))),
        Target::Action(a) => run(ctx, a),
    }
}

fn run(ctx: &Ctx, action: &Action) {
    let screen = *ctx.screen.borrow();
    match action {
        Action::Refresh => ctx.refresh_all(),
        Action::ChangeFolders => crate::first_run::choose_folders(ctx),
        Action::View(f) => {
            ctx.open.set(None);
            ctx.filter.set(f.clone());
        }
        Action::Shortcuts => ctx.help.set(true),
        Action::SplitOrUnified => {
            if let Some(s) = screen {
                s.layout.update(|l| *l = 1 - *l);
            }
        }
        Action::Highlight(n) => {
            if let Some(s) = screen {
                s.inline.set(*n);
            }
        }
        Action::MergeRequestPanel => {
            if let Some(s) = screen {
                s.toggle_mr_panel();
            }
        }
    }
}

fn row_view(
    ctx: &Ctx,
    row: &Row,
    at: usize,
    selected: Signal<usize>,
    expanded: Signal<Option<Group>>,
) -> View {
    let base = view()
        .h(px(ROW_H))
        .flex_none()
        .mx(px(6.0))
        .px(px(10.0))
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .bg(move || {
            if selected.get() == at {
                ca(ACCENT, 0.18)
            } else {
                white_a(0.0)
            }
        })
        .hover(|s| s.bg(white_a(0.05)))
        .test_id(&format!("palette-row-{at}"));
    let pressed = {
        let (ctx, row) = (ctx.clone(), row.clone());
        move || act(&ctx, &row, false, expanded)
    };
    let base = base.on_press(pressed);
    let hit = match row {
        Row::More(_, n) => {
            return base.child(view().w(px(20.0))).child(label(
                format!("Show {n} more"),
                12.0,
                MUTED,
            ));
        }
        Row::Hit(hit) => hit,
    };
    let icon_box = view()
        .w(px(20.0))
        .flex_none()
        .items_center()
        .justify_center();
    let icon = match hit.group {
        Group::Projects => icon_box.child(tile(&hit.title, 20.0)),
        Group::Branches => icon_box.child(icons::worktree(14.0, c(DIM))),
        Group::MergeRequests if hit.title.starts_with('#') => {
            icon_box.child(icons::github(14.0, c(DIM)))
        }
        Group::MergeRequests => icon_box.child(icons::gitlab(14.0, c(DIM))),
        Group::Commits => icon_box.child(dot(6.0, c(DIM))),
        Group::Actions => icon_box.child(label("›", 15.0, DIM)),
    };
    let mut title = marked(&hit.title, &hit.title_marks, 13.0, FG)
        .truncate()
        .flex_shrink(1.0)
        .min_w(px(0.0));
    if hit.group == Group::Branches {
        title = title.font_family(MONO);
    }
    base.child(icon)
        .child(title)
        .child(
            marked(&hit.detail, &hit.detail_marks, 12.0, DIM)
                .truncate()
                .flex_1()
                .flex_shrink(2.0)
                .min_w(px(0.0)),
        )
        .child(hit.keys.map(|k| {
            text(key_label(k))
                .text_size(px(11.0))
                .text_color(c(DIM))
                .flex_none()
        }))
}

/// `s` with the characters at `marks` (char indices) drawn in the accent colour.
fn marked(s: &str, marks: &[u32], size: f32, color: u32) -> Text {
    let mut out = text("").text_size(px(size)).text_color(c(color));
    let mut run = String::new();
    let mut run_marked = false;
    let mut next = marks.iter().peekable();
    for (i, ch) in s.chars().enumerate() {
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        let on = next.peek().is_some_and(|&&m| m == i);
        if on {
            next.next();
        }
        if on != run_marked && !run.is_empty() {
            out = out.child(span(std::mem::take(&mut run), run_marked, color));
        }
        run_marked = on;
        run.push(ch);
    }
    if !run.is_empty() {
        out = out.child(span(run, run_marked, color));
    }
    out
}

fn span(s: String, on: bool, color: u32) -> Text {
    if on {
        text(s)
            .text_color(c(ACCENT))
            .font_weight(FontWeight::SEMIBOLD)
    } else {
        text(s).text_color(c(color))
    }
}

fn hint(keys: &str, what: &str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .child(label(
            keys.split('|').map(key_label).collect::<String>(),
            11.0,
            MUTED,
        ))
        .child(label(what.to_owned(), 11.0, DIM))
}

/// The search field, with its icon. A press anywhere on the row gives it the keyboard.
fn input_row(
    field: ElementRef,
    query: Signal<String>,
    expanded: Signal<Option<Group>>,
    selected: Signal<usize>,
) -> View {
    view()
        .h(px(48.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(16.0))
        .border_b_1()
        .border_color(hairline())
        .cursor(Cursor::Text)
        .on_press(move || field.focus())
        .child(icons::search(16.0, c(MUTED)))
        .child(
            input()
                .element_ref(&field)
                .auto_focus(true)
                .test_id("palette-input")
                .flex_1()
                .text_size(px(15.0))
                .text_color(c(FG))
                .placeholder("Search projects, branches, merge requests, commits")
                .placeholder_color(rgb(MUTED).to_hsla())
                .value(move || query.get())
                .on_change(move |t: &str| {
                    batch(|| {
                        query.set(t.to_owned());
                        expanded.set(None);
                        selected.set(0);
                    });
                }),
        )
}

fn footer() -> View {
    view()
        .h(px(30.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(16.0))
        .border_t_1()
        .border_color(hairline())
        .child(hint("up|down", "to move"))
        .child(hint("enter", "to open"))
        .child(hint("mod+enter", "to open online"))
        .child(hint("tab", "next group"))
        .child(view().flex_1())
        .child(label("Type > for actions", 11.0, DIM))
}

/// Rebuilds what the palette searches when the projects or merge requests change.
fn keep_corpus(ctx: &Ctx, corpus: Signal<Same<Arc<Corpus>>>) {
    let ctx = ctx.clone();
    effect(move || {
        let project_open = ctx.open.with(Option::is_some);
        let entries = ctx.projects.with(|ps| {
            ctx.prefs
                .with(|pr| ctx.mrs.with(|m| search::entries(ps, pr, m, project_open)))
        });
        let names = ctx
            .projects
            .with(|ps| ps.iter().map(|p| (p.id.clone(), p.name.clone())).collect());
        corpus.set(Same(Arc::new(Corpus {
            entries,
            names,
            commits: ctx.commit_index.clone(),
        })));
    });
}
