//! The screen shown until the user chooses which folders to search.

use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;

use crate::Ctx;
use crate::style::{ACCENT, CHROME, FG, c, hairline};
use crate::widgets::label;

pub fn first_run(ctx: &Ctx) -> View {
    let pick = ctx.clone();
    view()
        .flex_1()
        .child(
            view()
                .h(px(44.0))
                .flex_none()
                .bg(c(CHROME))
                .border_b_1()
                .border_color(hairline())
                .window_drag(true),
        )
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(18.0))
                .pb(px(44.0))
                .child(label(
                    "Choose the folders that hold your Git repositories.",
                    15.0,
                    FG,
                ))
                .child(
                    view()
                        .h(px(32.0))
                        .px(px(16.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .bg(c(ACCENT))
                        .cursor(Cursor::Pointer)
                        .hover(|s| s.opacity(0.9))
                        .test_id("choose-folders")
                        .on_press(move || choose_folders(&pick))
                        .child(
                            label("Choose folders…", 13.0, 0xff_ff_ff)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                ),
        )
}

/// Opens the system's folder picker; the folders chosen replace the current ones.
pub fn choose_folders(ctx: &Ctx) {
    let ctx = ctx.clone();
    let dialog = OpenDialog::folders()
        .multiple(true)
        .title("Folders to search")
        .button_label("Choose");
    spawn(async move {
        match pick_paths(dialog).await {
            Ok(Some(paths)) if !paths.is_empty() => ctx.set_roots(paths),
            Ok(_) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        }
    });
}
