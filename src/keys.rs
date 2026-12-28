//! Keyboard shortcuts: the menu bar, the keys of the whole app, and the
//! list of shortcuts that `mod+/` shows. `mod` is Command on macOS, Ctrl elsewhere.

use gitublo_core::Project;
use nsh_core::desktop::MenuRole;
use nsh_core::element::desktop::{MenuItem, set_application_menu};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::merge_requests::{of_branch, open_in_browser};
use crate::style::{BG, DIM, FG, FG2, FIELD, c, white_a};
use crate::widgets::{label, section};

/// Every shortcut, as the help lists them: keys (`|` between two that do
/// the same), then what they do.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Search",
        &[
            (
                "mod+k",
                "Find a project, branch, merge request, commit or action",
            ),
            ("up|down", "Move in the results"),
            ("enter", "Open the result"),
            ("mod+enter", "Open it on GitLab or GitHub"),
            ("tab|shift+tab", "Next or previous group"),
            ("escape", "Close the search"),
        ],
    ),
    (
        "Navigation",
        &[
            ("left|right", "Previous or next pane"),
            ("up|down", "Move in the pane, or scroll the diff"),
            ("shift+up|shift+down", "Select several commits"),
            ("pageup|pagedown", "Move 10 rows, or a page of the diff"),
            ("home|end", "First or last row"),
            ("alt+up|alt+down", "First or last row"),
            ("enter", "Next pane"),
            ("escape", "Back one pane, or close the menu"),
            (LETTERS, "Project whose name starts with them"),
        ],
    ),
    (
        "Project",
        &[
            ("mod+1", "Filter branches and merge requests"),
            ("mod+2", "Filter commits"),
            ("mod+3", "Filter files"),
            ("shift+mod+m", "Open or close the merge request"),
            ("shift+mod+f", "Show the worktree's folder"),
            ("mod+i", "Open the issue"),
            ("mod+o", "Open the merge request or project online"),
        ],
    ),
    (
        "Diff",
        &[
            ("n|]", "Next change"),
            ("shift+n|[", "Previous change"),
            ("mod+d", "Diff options"),
            ("shift+mod+d", "Unified or side by side"),
        ],
    ),
    (
        "Window",
        &[
            ("alt+mod+1", "Show the projects with changes"),
            ("alt+mod+2", "Show all projects"),
            ("mod+r", "Refresh now"),
            ("mod+/", "Show these shortcuts"),
            ("mod+n", "Add folders, from the watched ones"),
            ("mod+o", "Pick folders, in the add sheet"),
            ("mod+enter", "Add what is selected, in the add sheet"),
        ],
    ),
];

/// The keys of the type-ahead in the project list, as the help names them.
const LETTERS: &str = "letters";

/// How many groups of `HELP` go in the left column.
const LEFT_GROUPS: usize = 2;

/// The keys of a shortcut's label, one per cap: "⇧⌘M" gives ⇧, ⌘ and M,
/// "Ctrl+Shift+M" gives Ctrl, Shift and M.
fn key_parts(label: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = label;
    while let Some(c) = rest.chars().next().filter(|c| "⌃⌥⇧⌘".contains(*c)) {
        parts.push(c.to_string());
        rest = &rest[c.len_utf8()..];
    }
    match rest.rsplit_once('+') {
        Some((mods, key)) if !key.is_empty() && !mods.is_empty() => {
            parts.extend(mods.split('+').map(str::to_owned));
            parts.push(key.to_owned());
        }
        _ if !rest.is_empty() => parts.push(rest.to_owned()),
        _ => {}
    }
    parts
}

/// The menu bar: the platform's usual menus, and the app's few commands.
pub fn menu(ctx: &Ctx) {
    let palette = ctx.palette;
    let refresh = ctx.clone();
    let (changed, all) = (ctx.clone(), ctx.clone());
    let help = ctx.help;
    let updates = ctx.clone();
    set_application_menu(vec![
        MenuItem::submenu(
            "Gitublo",
            [
                MenuItem::role(MenuRole::About),
                MenuItem::new("Check for updates…")
                    .on_select(move || updates.updates.check(&updates, true)),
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
                MenuItem::new("Find…")
                    .shortcut("mod+k")
                    .on_select(move || palette.update(|p| *p = !*p)),
            ],
        ),
        MenuItem::submenu(
            "View",
            [
                MenuItem::new("Projects with changes")
                    .shortcut("alt+mod+1")
                    .on_select(move || crate::sidebar::set_show_all(&changed, false)),
                MenuItem::new("All projects")
                    .shortcut("alt+mod+2")
                    .on_select(move || crate::sidebar::set_show_all(&all, true)),
                MenuItem::separator(),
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

/// The keys of the whole app, bound once in the root. The project screen
/// binds its own.
pub fn bind(ctx: &Ctx) {
    let help = ctx.help;
    on_key("shift+mod+/", move |_| help.update(|h| *h = !*h));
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
            let group =
                |(title, keys): &(&'static str, &'static [(&'static str, &'static str)])| {
                    view()
                        .gap(px(2.0))
                        .child(section(*title).pb(px(4.0)))
                        .child(
                            keys.iter()
                                .map(|(keys, what)| {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(12.0))
                                        .min_h(px(26.0))
                                        .child(label(*what, 13.0, FG2).flex_1().min_w(px(0.0)))
                                        .child(shortcut_caps(keys))
                                })
                                .collect::<Vec<_>>(),
                        )
                };
            let column =
                |groups: &'static [(&'static str, &'static [(&'static str, &'static str)])]| {
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(18.0))
                        .child(groups.iter().map(group).collect::<Vec<_>>())
                };
            let groups = view()
                .flex_row()
                .gap(px(40.0))
                .child(column(&HELP[..LEFT_GROUPS]))
                .child(column(&HELP[LEFT_GROUPS..]));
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
                        .w(px(900.0))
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

/// A shortcut as key caps, one per key, "or" between two shortcuts.
fn shortcut_caps(keys: &str) -> View {
    let mut row = view().flex_row().flex_none().items_center().gap(px(3.0));
    if keys == LETTERS {
        return row
            .child(big_cap("A"))
            .child(label("to", 12.0, DIM).px(px(3.0)))
            .child(big_cap("Z"));
    }
    for (i, one) in keys.split('|').enumerate() {
        if i > 0 {
            row = row.child(label("or", 12.0, DIM).px(px(4.0)));
        }
        for part in key_parts(&key_label(one)) {
            row = row.child(big_cap(part));
        }
    }
    row
}

/// One key of the shortcut list: a cap with a hairline, its glyph readable.
fn big_cap(glyph: impl Into<SharedString>) -> View {
    view()
        .h(px(20.0))
        .min_w(px(20.0))
        .px(px(5.0))
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_1()
        .border_color(white_a(0.13))
        .bg(white_a(0.07))
        .child(label(glyph, 12.5, FG).line_height(px(16.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cap_per_key() {
        assert_eq!(key_parts("⇧⌘M"), ["⇧", "⌘", "M"]);
        assert_eq!(key_parts("⌘K"), ["⌘", "K"]);
        assert_eq!(key_parts("↑"), ["↑"]);
        assert_eq!(key_parts("Ctrl+Shift+M"), ["Ctrl", "Shift", "M"]);
        assert_eq!(key_parts("PgUp"), ["PgUp"]);
        assert_eq!(key_parts("+"), ["+"]);
    }
}
