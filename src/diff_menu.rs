//! The diff options menu: how changes are highlighted, the layout, and three
//! switches. Every choice is kept in the config file.

use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::DiffPrefs;
use crate::style::{ACCENT, DIM, FG, MENU, c, ca, white_a};
use crate::widgets::{key_cap, label, radio, switch};

const WIDTH: f32 = 288.0;

pub fn menu(ctx: &Ctx, open: Signal<bool>) -> AnyElement {
    let ctx = ctx.clone();
    dynamic(move || open.get().then(|| body(&ctx, open)))
}

fn heading(s: &'static str) -> View {
    view()
        .pt(px(6.0))
        .pb(px(4.0))
        .px(px(10.0))
        .child(label(s, 11.0, DIM).font_weight(FontWeight::SEMIBOLD))
}

fn item(
    control: View,
    name: &'static str,
    keys: Option<&str>,
    on_press: impl Fn() + 'static,
) -> View {
    view()
        .h(px(28.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(ca(ACCENT, 0.18)))
        .on_press(on_press)
        .child(control)
        .child(label(name, 13.0, FG).flex_1())
        .child(keys.map(key_cap))
}

fn rule() -> View {
    view().h(px(1.0)).mx(px(4.0)).my(px(6.0)).bg(white_a(0.08))
}

fn body(ctx: &Ctx, open: Signal<bool>) -> View {
    let prefs = ctx.prefs;
    let set = {
        let ctx = ctx.clone();
        move |f: fn(&mut DiffPrefs)| {
            let ctx = ctx.clone();
            move || ctx.edit_prefs(|p| f(&mut p.diff))
        }
    };
    let on = move |f: fn(&DiffPrefs) -> bool| move || prefs.with(|p| f(&p.diff));
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
        .child(
            // A press outside the menu closes it.
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .on_press(move || open.set(false)),
        )
        .child(
            view()
                .absolute()
                .top(px(80.0))
                .right(px(10.0))
                .w(px(WIDTH))
                .p(px(6.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(white_a(0.12))
                .bg(c(MENU))
                .label("Diff options")
                .test_id("diff-menu")
                .child(heading("Highlight changes by"))
                .child(item(
                    radio(on(|d| d.highlight == 0)),
                    "Lines",
                    None,
                    set(|d| d.highlight = 0),
                ))
                .child(item(
                    radio(on(|d| d.highlight == 1)),
                    "Words",
                    None,
                    set(|d| d.highlight = 1),
                ))
                .child(item(
                    radio(on(|d| d.highlight == 2)),
                    "Characters",
                    None,
                    set(|d| d.highlight = 2),
                ))
                .child(rule())
                .child(heading("Layout"))
                .child(item(
                    radio(on(|d| !d.side_by_side)),
                    "Unified",
                    None,
                    set(|d| d.side_by_side = false),
                ))
                .child(item(
                    radio(on(|d| d.side_by_side)),
                    "Side by side",
                    Some("shift+mod+d"),
                    set(|d| d.side_by_side = true),
                ))
                .child(rule())
                .child(item(
                    switch(on(|d| d.hide_whitespace)),
                    "Hide whitespace changes",
                    None,
                    set(|d| d.hide_whitespace = !d.hide_whitespace),
                ))
                .child(item(
                    switch(on(|d| d.wrap)),
                    "Wrap long lines",
                    None,
                    set(|d| d.wrap = !d.wrap),
                ))
                .child(item(
                    switch(on(|d| d.whole_file)),
                    "Show the whole file",
                    None,
                    set(|d| d.whole_file = !d.whole_file),
                )),
        )
}
