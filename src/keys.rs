//! Keyboard shortcuts: the menu bar, the keys of the whole app, and the
//! list of shortcuts that `mod+/` shows. `mod` is Command on macOS, Ctrl elsewhere.

use gitublo_core::Project;
use nsh_core::desktop::MenuRole;
use nsh_core::element::desktop::{MenuItem, set_application_menu};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::dashboard::Filter;
use crate::merge_requests::{of_branch, open_in_browser};
use crate::style::{BG, DIM, FG, FG2, FIELD, MONO, c, white_a};
use crate::widgets::{label, section};

/// The sidebar views that `mod+1` to `mod+6` pick, in their order.
pub const VIEWS: [Filter; 6] = [
    Filter::All,
    Filter::Changes,
    Filter::NotPushed,
    Filter::MergeRequests,
    Filter::Behind,
    Filter::Idle,
];

/// Every shortcut, as the help lists them: keys (`|` between two that do
/// the same), then what they do.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            (
                "mod+k",
                "Search everything. On the list, it filters the table too",
            ),
            ("mod+r", "Refresh now"),
            ("mod+1", "Pick a view, 1 to 6"),
            ("mod+o", "Open the merge request, or the project online"),
            ("mod+/", "Show these shortcuts"),
        ],
    ),
    (
        "Search",
        &[
            ("up|down", "Move the selection"),
            ("enter", "Open the result"),
            ("mod+enter", "Open it on GitLab or GitHub"),
            ("tab|shift+tab", "Next or previous group"),
            ("escape", "Close the search"),
        ],
    ),
    (
        "Project list",
        &[
            ("up|down", "Move the selection"),
            ("enter|mod+down", "Open the selected project"),
        ],
    ),
    (
        "Project",
        &[
            ("escape|mod+[", "Back to all projects"),
            ("up|down", "Previous or next commit"),
            ("shift+mod+m", "Changes or merge request"),
            ("shift+mod+w", "Next worktree"),
            ("shift+mod+d", "Split or unified diff"),
            ("mod+l", "Lines, words or characters"),
        ],
    ),
];

/// The menu bar: the platform's usual menus, and the app's few commands.
pub fn menu(ctx: &Ctx) {
    let palette = ctx.palette;
    let refresh = ctx.clone();
    let help = ctx.help;
    set_application_menu(vec![
        MenuItem::submenu(
            "Gitublo",
            [
                MenuItem::role(MenuRole::About),
                MenuItem::separator(),
                MenuItem::role(MenuRole::Hide),
                MenuItem::role(MenuRole::HideOthers),
                MenuItem::role(MenuRole::ShowAll),
                MenuItem::separator(),
                MenuItem::role(MenuRole::Quit),
            ],
        ),
        MenuItem::submenu(
            "Edit",
            [
                MenuItem::role(MenuRole::Undo),
                MenuItem::role(MenuRole::Redo),
                MenuItem::separator(),
                MenuItem::role(MenuRole::Cut),
                MenuItem::role(MenuRole::Copy),
                MenuItem::role(MenuRole::Paste),
                MenuItem::role(MenuRole::SelectAll),
                MenuItem::separator(),
                MenuItem::new("Search…")
                    .shortcut("mod+k")
                    .on_select(move || palette.update(|p| *p = !*p)),
            ],
        ),
        MenuItem::submenu(
            "View",
            [
                MenuItem::new("Refresh now")
                    .shortcut("mod+r")
                    .on_select(move || refresh.refresh_all()),
                MenuItem::separator(),
                MenuItem::new("Keyboard shortcuts")
                    .shortcut("mod+/")
                    .on_select(move || help.update(|h| *h = !*h)),
            ],
        ),
        MenuItem::submenu(
            "Window",
            [
                MenuItem::role(MenuRole::Minimize),
                MenuItem::role(MenuRole::Zoom),
                MenuItem::role(MenuRole::ToggleFullScreen),
                MenuItem::separator(),
                MenuItem::role(MenuRole::Close),
            ],
        ),
    ]);
}

/// The keys of the whole app, bound once in the root.
pub fn bind(ctx: &Ctx) {
    for (i, view) in VIEWS.into_iter().enumerate() {
        let ctx = ctx.clone();
        on_key(&format!("mod+{}", i + 1), move |_| {
            ctx.open.set(None);
            ctx.filter.set(view.clone());
        });
    }
    let help = ctx.help;
    on_key("shift+mod+/", move |_| help.update(|h| *h = !*h));
    let back = ctx.open;
    on_key("mod+[", move |_| back.set(None));
    let open = ctx.clone();
    // The project screen binds its own: it knows the worktree on show.
    on_key("mod+o", move |_| {
        if open.open.get_untracked().is_some() {
            return;
        }
        let id = open.selected_id();
        if let Some(p) = id.and_then(|id| open.project(&id)) {
            open_online(&open, &p, None);
        }
    });
}

thread_local! {
    static FIELD_ESCAPE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// The Escape of a search field: clears it, then leaves it. The key can still
/// reach the app's Escape once the field has let the keyboard go, so the
/// field marks it as used.
pub fn field_escape(query: Signal<String>, field: ElementRef) -> impl Fn(&str) + 'static {
    move |key: &str| {
        if key != "Escape" {
            return;
        }
        used_escape();
        if query.with_untracked(String::is_empty) {
            field.blur();
        } else {
            query.set(String::new());
            // macOS takes the keyboard from the field with this Escape: give it
            // back, so the next Escape only leaves the field.
            set_timeout(std::time::Duration::from_millis(10), move || field.focus());
        }
    }
}

/// Marks this Escape as used, so it does not also leave the screen.
pub fn used_escape() {
    FIELD_ESCAPE.with(|t| t.set(Some(std::time::Instant::now())));
}

/// Whether a search field has just used this Escape.
pub fn escape_was_for_a_field() -> bool {
    FIELD_ESCAPE.with(|t| {
        t.take()
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(300))
    })
}

/// Opens the merge request of `branch` (the project's current one if None),
/// or else the project's page on its server.
pub fn open_online(ctx: &Ctx, p: &Project, branch: Option<&str>) {
    let branch = branch.unwrap_or(&p.branch);
    let url = ctx
        .mrs
        .with_untracked(|m| {
            m.get(&p.id)
                .and_then(|l| of_branch(l, branch))
                .map(|mr| mr.url.clone())
        })
        .or_else(|| p.remote.as_ref().map(|r| r.web_url.clone()));
    if let Some(url) = url {
        open_in_browser(url);
    }
}

/// The list of shortcuts over the window, while `ctx.help` is on.
pub fn help_overlay(ctx: &Ctx) -> AnyElement {
    let help = ctx.help;
    dynamic(move || {
        help.get().then(|| {
            on_key_with(
                "escape",
                KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..KeyOptions::default()
                },
                move |_| help.set(false),
            );
            let groups: Vec<View> = HELP
                .iter()
                .map(|(title, keys)| {
                    view()
                        .gap(px(6.0))
                        .child(section(*title).pb(px(2.0)))
                        .child(
                            keys.iter()
                                .map(|(keys, what)| {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(14.0))
                                        .child(
                                            text(
                                                keys.split('|')
                                                    .map(key_label)
                                                    .collect::<Vec<_>>()
                                                    .join(" or "),
                                            )
                                            .font_family(MONO)
                                            .text_size(px(12.0))
                                            .text_color(c(FG))
                                            .w(px(130.0)),
                                        )
                                        .child(label(*what, 13.0, FG2))
                                })
                                .collect::<Vec<_>>(),
                        )
                })
                .collect();
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .items_center()
                .justify_center()
                .bg(rgb(BG).opacity(0.6))
                .on_press(move || help.set(false))
                .child(
                    view()
                        .w(px(480.0))
                        .p(px(22.0))
                        .gap(px(18.0))
                        .rounded(px(12.0))
                        .border_1()
                        .border_color(white_a(0.10))
                        .bg(c(FIELD))
                        .child(label("Keyboard shortcuts", 15.0, FG).font_weight(FontWeight(650)))
                        .child(groups)
                        .child(label("Press Escape to close", 12.0, DIM)),
                )
        })
    })
}
