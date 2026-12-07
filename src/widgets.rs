//! Small pieces both screens use.

use nsh_core::prelude::*;

use crate::style::{
    ACCENT, BG, DIM, FG, MONO, MUTED, c, ca, monogram, project_color, tag_color, white_a,
};

pub fn label(s: impl Into<SharedString>, size: f32, color: u32) -> Text {
    text(s.into()).text_size(px(size)).text_color(c(color))
}

pub fn mono(s: impl Into<SharedString>, size: f32, color: u32) -> Text {
    label(s, size, color).font_family(MONO)
}

pub fn dot(size: f32, color: AdaptiveColor) -> View {
    view().size(px(size)).rounded(px(size / 2.0)).bg(color)
}

/// Section heading in a sidebar: "Views", "Worktrees · 3".
pub fn section(s: impl Into<SharedString>) -> Text {
    label(s, 11.0, DIM).font_weight(FontWeight::SEMIBOLD)
}

/// The conventional-commit type, filled with its colour.
pub fn tag(kind: &str) -> View {
    view()
        .flex_none()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .bg(c(tag_color(kind)))
        .child(label(kind.to_owned(), 11.0, 0xff_ff_ff).font_weight(FontWeight::SEMIBOLD))
}

/// Tag, scope and bold subject on one line; the subject is cut first.
pub fn commit_line(kind: Option<&str>, scope: Option<&str>, subject: &str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .min_w(px(0.0))
        .flex_1()
        .child(kind.map(tag))
        .child(scope.map(|s| label(s.to_owned(), 13.0, MUTED).flex_none()))
        .child(
            label(subject.to_owned(), 13.0, FG)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .flex_1()
                .min_w(px(0.0)),
        )
}

/// A project's monogram tile.
pub fn tile(name: &str, size: f32) -> View {
    let color = project_color(name);
    view()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.24))
        .bg(c(color))
        .items_center()
        .justify_center()
        .child(
            label(
                monogram(name),
                if size < 20.0 {
                    9.0
                } else {
                    (size * 0.4).round()
                },
                0xff_ff_ff,
            )
            .font_weight(FontWeight::BOLD),
        )
}

/// A row of options with a hairline around it; the chosen one is tinted.
pub fn pill_switch(
    options: &'static [&'static str],
    chosen: Signal<usize>,
    height: f32,
    size: f32,
) -> View {
    view()
        .flex_row()
        .flex_none()
        .gap(px(2.0))
        .p(px(2.0))
        .border_1()
        .border_color(white_a(0.12))
        .rounded(px(height / 3.0 + 2.0))
        .window_drag(false)
        .child(options.iter().enumerate().map(move |(i, name)| {
            view()
                .h(px(height))
                .px(px(if size < 13.0 { 10.0 } else { 12.0 }))
                .items_center()
                .justify_center()
                .rounded(px(height / 3.0))
                .cursor(Cursor::Pointer)
                .bg(move || {
                    if chosen.get() == i {
                        ca(ACCENT, 0.18)
                    } else {
                        white_a(0.0)
                    }
                })
                .hover(|s| s.bg(white_a(0.05)))
                .on_press(move || chosen.set(i))
                .child(
                    text(*name)
                        .text_size(px(size))
                        .text_color(move || c(if chosen.get() == i { FG } else { MUTED })),
                )
        }))
}

/// A quiet bordered button.
pub fn outline_button(s: impl Into<SharedString>, on_press: impl Fn() + 'static) -> View {
    view()
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .border_1()
        .border_color(white_a(0.12))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .window_drag(false)
        .hover(|s| s.bg(white_a(0.05)))
        .on_press(on_press)
        .child(label(s, 12.0, FG))
}

/// Initials on a colour per person, overlapping like the mockup's avatars.
pub fn avatars(names: &[String]) -> View {
    view()
        .flex_row()
        .flex_none()
        .child(names.iter().take(3).enumerate().map(|(i, name)| {
            let initial: String = name.chars().take(1).collect();
            let color = if name.starts_with("Claude") {
                0xc4_73_4a
            } else {
                0x55_60_7a
            };
            view()
                .size(px(18.0))
                .rounded(px(9.0))
                .bg(c(color))
                .border_1()
                .border_color(c(BG))
                .ml(px(if i == 0 { 0.0 } else { -5.0 }))
                .items_center()
                .justify_center()
                .child(label(initial.to_uppercase(), 9.0, 0xff_ff_ff).font_weight(FontWeight::BOLD))
        }))
}

/// A shortcut as a small key cap: "⌘O" on macOS, "Ctrl+O" elsewhere.
pub fn key_cap(keys: &str) -> Text {
    text(key_label(keys))
        .flex_none()
        .text_size(px(11.0))
        .text_color(c(DIM))
        .px(px(5.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(white_a(0.10))
}

/// An `outline_button` with its shortcut at the right. A long title is cut,
/// never the key.
pub fn key_button(s: impl Into<SharedString>, keys: &str, on_press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .h(px(26.0))
        .px(px(10.0))
        .gap(px(8.0))
        .items_center()
        .border_1()
        .border_color(white_a(0.12))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .window_drag(false)
        .hover(|s| s.bg(white_a(0.05)))
        .on_press(on_press)
        .child(
            label(s, 12.0, FG)
                .truncate()
                .flex_shrink(1.0)
                .min_w(px(0.0)),
        )
        .child(key_cap(keys))
}
