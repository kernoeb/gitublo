//! The sheet that lists what Gitublo watches: folders, each with how deep
//! the search goes, and single repositories.

use std::path::Path;

use nsh_core::element::desktop::{MenuItem, popup_menu};
use nsh_core::prelude::*;
use nsh_icon_lucide::Lucide;

use crate::Ctx;
use crate::add_sheet::{Sheet, button, depth_words, heading, primary, section_title};
use crate::data::Root;
use crate::folders;
use crate::style::{DIM, FG, FG2, GREY, MONO, c, hairline, plural, tilde, white_a};
use crate::widgets::{label, mono, tile};

/// The depths the menu offers.
const DEPTHS: [usize; 4] = [1, 2, 3, 5];

pub fn watched_sheet(ctx: &Ctx) -> View {
    let sheets = ctx.sheets;
    let done = move || {
        sheets.close(Sheet::Watched);
    };
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    on_key_with("escape", always, move |_| {
        crate::keys::used_escape();
        done();
    });
    on_key_with("mod+n", always, move |_| sheets.open(Sheet::Add));
    let projects = ctx.projects;
    view()
        .test_id("watched-sheet")
        .min_h(px(0.0))
        .flex_shrink(1.0)
        .child(
            heading("Folders and repositories", move || {
                let n = projects.with(Vec::len);
                format!(
                    "Gitublo shows the Git repositories it finds here. {} in all.",
                    plural(n, "repository", "repositories")
                )
            })
            .px(px(24.0))
            .pt(px(20.0))
            .pb(px(16.0)),
        )
        .child(
            scroll()
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .child(folder_list(ctx))
                .child(repo_list(ctx)),
        )
        .child(
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(56.0))
                .mt(px(20.0))
                .px(px(24.0))
                .border_t_1()
                .border_color(hairline())
                .child(button("Add…", Some("mod+n"), "watched-add", move || {
                    sheets.open(Sheet::Add);
                }))
                .child(view().flex_1())
                .child(primary(
                    || "Done".to_owned(),
                    || true,
                    "escape",
                    "watched-done",
                    done,
                )),
        )
}

fn folder_list(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    dynamic(move || {
        let roots = ctx.roots.get();
        if roots.is_empty() {
            return None;
        }
        let default = ctx.prefs.with(|p| p.depth);
        Some(
            view()
                .child(
                    section_title("Folders", "New repositories inside appear on their own")
                        .px(px(24.0))
                        .pt(px(4.0))
                        .pb(px(6.0)),
                )
                .child(
                    view().border_t_1().border_color(hairline()).child(
                        roots
                            .into_iter()
                            .map(|r| folder_row(&ctx, &r, default))
                            .collect::<Vec<_>>(),
                    ),
                ),
        )
    })
    .into_element()
}

fn folder_row(ctx: &Ctx, root: &Root, default: usize) -> View {
    let depth = root.depth_or(default);
    let shown = tilde(&root.path);
    let count = {
        let (projects, root) = (ctx.projects, root.clone());
        move || {
            projects.with(|ps| {
                plural(
                    folders::count_under(&root, default, ps),
                    "repository",
                    "repositories",
                )
            })
        }
    };
    let menu = {
        let (ctx, path) = (ctx.clone(), root.path.clone());
        move || {
            let items = DEPTHS
                .iter()
                .map(|&d| {
                    let (ctx, path) = (ctx.clone(), path.clone());
                    MenuItem::new(depth_words(d, crate::data::DEPTH))
                        .checked(d == depth)
                        .on_select(move || folders::set_depth(&ctx, &path, d))
                })
                .collect();
            drop(popup_menu(items));
        }
    };
    let remove = {
        let (ctx, path) = (ctx.clone(), root.path.clone());
        move || folders::remove_root(&ctx, &path)
    };
    let words = depth_words(depth, crate::data::DEPTH);
    let words = words.trim_end_matches(" (default)").to_owned();
    row(48.0)
        .child(svg(Lucide::Folder).size(px(16.0)).text_color(c(DIM)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(mono(shown.clone(), 12.0, FG))
                .child(text(count).text_size(px(12.0)).text_color(c(GREY))),
        )
        .child(
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(white_a(0.10))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.06)))
                .role(AccessibilityRole::Button)
                .label(format!("How deep to look in {shown}: {words}"))
                .test_id(&format!("depth-{}", name(&root.path)))
                .on_press(menu)
                .child(label(words.clone(), 12.0, FG2))
                .child(svg(Lucide::ChevronDown).size(px(10.0)).text_color(c(DIM))),
        )
        .child(remove_button(
            format!("Remove {shown}"),
            &format!("remove-{}", name(&root.path)),
            remove,
        ))
}

fn repo_list(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    dynamic(move || {
        let repos = ctx.prefs.with(crate::data::Prefs::added_projects);
        if repos.is_empty() {
            return None;
        }
        let has_folders = ctx.roots.with(|r| !r.is_empty());
        Some(
            view()
                .child(
                    section_title(
                        "Single repositories",
                        "Only these, nothing else from their folder",
                    )
                    .px(px(24.0))
                    .pt(px(if has_folders { 18.0 } else { 4.0 }))
                    .pb(px(6.0)),
                )
                .child(
                    view().border_t_1().border_color(hairline()).child(
                        repos
                            .into_iter()
                            .map(|p| repo_row(&ctx, &p))
                            .collect::<Vec<_>>(),
                    ),
                ),
        )
    })
    .into_element()
}

fn repo_row(ctx: &Ctx, path: &Path) -> View {
    let n = name(path);
    let remove = {
        let (ctx, path) = (ctx.clone(), path.to_path_buf());
        move || folders::remove_repo(&ctx, &path)
    };
    row(40.0)
        .child(tile(&n, 20.0))
        .child(label(n.clone(), 13.0, FG).font_weight(FontWeight::MEDIUM))
        .child(
            text(tilde(path))
                .flex_1()
                .min_w(px(0.0))
                .font_family(MONO)
                .text_size(px(11.0))
                .text_color(c(GREY))
                .number_of_lines(1),
        )
        .child(remove_button(
            format!("Remove {n}"),
            &format!("remove-{n}"),
            remove,
        ))
}

fn remove_button(words: String, id: &str, on: impl Fn() + 'static) -> View {
    view()
        .flex_none()
        .h(px(26.0))
        .px(px(8.0))
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(white_a(0.06)))
        .role(AccessibilityRole::Button)
        .label(words)
        .test_id(id)
        .on_press(on)
        .child(label("Remove", 12.0, DIM))
}

fn row(height: f32) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(height))
        .px(px(24.0))
        .border_b_1()
        .border_color(white_a(0.05))
        .hover(|s| s.bg(white_a(0.035)))
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
