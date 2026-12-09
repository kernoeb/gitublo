//! A changed image in the diff pane: the old and new versions side by side
//! ("2-up"), or one over the other with a slider ("Swipe", "Onion skin").

use std::sync::Arc;

use nsh_base::{SliderValue, slider};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::{ImageDiff, ImageMode, Shot, Side};
use crate::style::{DIM, FG, FG2, GREEN, RED, format_size, white_a};
use crate::widgets::label;

const PAD: f32 = 20.0;
const GAP: f32 = 24.0;
/// The words under a picture: a name and its sizes.
const CAPTION_H: f32 = 44.0;
const SLIDER_H: f32 = 28.0;
/// The side of a checkerboard tile, in points.
const TILE: f32 = 256.0;
const SQUARE: u32 = 8;

/// "2-up | Swipe | Onion skin", for an image with both versions.
pub fn mode_switch(ctx: &Ctx) -> View {
    let prefs = ctx.prefs;
    let part = |name: &'static str, mode: ImageMode| {
        let ctx = ctx.clone();
        let on = move || prefs.with(|p| p.diff.image_mode == mode);
        view()
            .h(px(22.0))
            .px(px(9.0))
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(move || if on() { white_a(0.12) } else { white_a(0.0) })
            .cursor(Cursor::Pointer)
            .role(AccessibilityRole::Radio)
            .label(name)
            .test_id(&format!(
                "image-mode-{}",
                name.to_lowercase().replace(' ', "-")
            ))
            .on_press(move || {
                if !on() {
                    ctx.edit_prefs(|p| p.diff.image_mode = mode);
                }
            })
            .child(
                text(name)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || crate::style::c(if on() { FG } else { DIM })),
            )
    };
    view()
        .flex_row()
        .flex_none()
        .p(px(2.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(white_a(0.10))
        .role(AccessibilityRole::Radiogroup)
        .label("How to compare the images")
        .child(part("2-up", ImageMode::TwoUp))
        .child(part("Swipe", ImageMode::Swipe))
        .child(part("Onion skin", ImageMode::OnionSkin))
}

/// The image view of one changed image.
pub fn image_view(ctx: &Ctx, d: Arc<ImageDiff>) -> View {
    let prefs = ctx.prefs;
    let size = signal((0.0f32, 0.0f32));
    // Where the slider is, from 0 (the new image only) to 1 (the old one only).
    let at = signal(0.5f32);
    // The mode alone: any other change to the prefs would rebuild the slider
    // under the pointer and end its drag.
    let mode = computed(move || prefs.with(|p| p.diff.image_mode));
    let body = dynamic(move || {
        let (w, h) = size.get();
        if w <= 0.0 || h <= 0.0 {
            return view();
        }
        let (w, h) = (w - 2.0 * PAD, h - 2.0 * PAD);
        if !d.both() {
            return match (&d.old, &d.new) {
                (Side::Missing, new) => one(new, "Added", GREEN, w, h),
                (old, _) => one(old, "Deleted", RED, w, h),
            };
        }
        match mode.get() {
            ImageMode::TwoUp => two_up(&d, w, h),
            mode => stacked(&d, mode, at, w, h),
        }
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .test_id("image-diff")
        .on_layout(move |b: &Bounds<Points>| {
            let new = (b.size.width.0, b.size.height.0);
            if size.get_untracked() != new {
                size.set(new);
            }
        })
        .child(
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .p(px(PAD))
                .items_center()
                .justify_center()
                .child(body),
        )
}

/// The scale that fits `w` × `h` in `bw` × `bh`, never above 1.
fn fit(w: u32, h: u32, bw: f32, bh: f32) -> f32 {
    #[allow(clippy::cast_precision_loss, reason = "image sides are far below 2^24")]
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    (bw / w).min(bh / h).clamp(0.0, 1.0)
}

#[allow(clippy::cast_precision_loss, reason = "image sides are far below 2^24")]
fn scaled(n: u32, scale: f32) -> f32 {
    (n as f32 * scale).floor().max(1.0)
}

/// "640 × 480 · 24 KB".
fn sizes(s: &Shot) -> String {
    format!("{} × {} · {}", s.width, s.height, format_size(s.bytes))
}

fn caption(name: &'static str, color: u32, side: &Side) -> View {
    let line = match side {
        Side::Shown(s) => sizes(s),
        Side::Failed(_) | Side::Missing => String::new(),
    };
    view()
        .items_center()
        .gap(px(2.0))
        .pt(px(10.0))
        .child(label(name, 12.0, color).font_weight(FontWeight::MEDIUM))
        .child(label(line, 11.0, DIM))
}

/// One version, alone: an added or a deleted image.
fn one(side: &Side, name: &'static str, color: u32, w: f32, h: f32) -> View {
    view()
        .items_center()
        .child(picture(side, w, h - CAPTION_H))
        .child(caption(name, color, side))
}

fn two_up(d: &ImageDiff, w: f32, h: f32) -> View {
    let col = ((w - GAP) / 2.0).max(1.0);
    let half = |side: &Side, name: &'static str| {
        view()
            .w(px(col))
            .items_center()
            .child(picture(side, col, h - CAPTION_H))
            .child(caption(name, FG2, side))
    };
    view()
        .flex_row()
        .items_end()
        .gap(px(GAP))
        .child(half(&d.new, "After"))
        .child(half(&d.old, "Before"))
}

/// A picture scaled to fit `w` × `h`, on a checkerboard, or why it cannot show.
fn picture(side: &Side, w: f32, h: f32) -> View {
    match side {
        Side::Shown(s) => {
            let k = fit(s.width, s.height, w, h);
            let (pw, ph) = (scaled(s.width, k), scaled(s.height, k));
            framed(pw, ph, [drawn(&s.src, 0.0, 0.0, pw, ph)])
        }
        Side::Failed(e) => view().child(label(e.clone(), 13.0, DIM)),
        Side::Missing => view(),
    }
}

/// A box of `w` × `h` with a hairline, a checkerboard, then `layers` on top.
fn framed(w: f32, h: f32, layers: impl IntoIterator<Item = View>) -> View {
    view()
        .w(px(w + 2.0))
        .h(px(h + 2.0))
        .flex_none()
        .border_1()
        .border_color(white_a(0.10))
        .child(
            view()
                .relative()
                .w(px(w))
                .h(px(h))
                .overflow_hidden()
                .child(checker(w, h))
                .children(layers),
        )
}

fn drawn(src: &ImageSrc, left: f32, top: f32, w: f32, h: f32) -> View {
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(w))
        .h(px(h))
        .child(
            image(src.clone())
                .w(px(w))
                .h(px(h))
                .object_fit(ResizeMode::Stretch),
        )
}

/// Both versions in one frame, centred on each other, with a slider under.
fn stacked(d: &ImageDiff, mode: ImageMode, at: Signal<f32>, w: f32, h: f32) -> View {
    let (Some(old), Some(new)) = (d.old.shot(), d.new.shot()) else {
        // A version that cannot be read: show both sides with their reason.
        return two_up(d, w, h);
    };
    let (fw, fh) = (old.width.max(new.width), old.height.max(new.height));
    let k = fit(fw, fh, w, h - CAPTION_H - SLIDER_H);
    let (bw, bh) = (scaled(fw, k), scaled(fh, k));
    let place = |s: &Shot| {
        let (pw, ph) = (scaled(s.width, k), scaled(s.height, k));
        drawn(
            &s.src,
            ((bw - pw) / 2.0).floor(),
            ((bh - ph) / 2.0).floor(),
            pw,
            ph,
        )
    };
    let layers = match mode {
        // The new image left of the line, which follows the thumb, and the old
        // one right of it, as After and Before read under them.
        ImageMode::Swipe => [
            place(old),
            view()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .h(px(bh))
                .w(move || px(bw * at.get()))
                .overflow_hidden()
                .border_r_1()
                .border_color(white_a(0.6))
                .child(checker(bw, bh))
                .child(place(new)),
        ],
        _ => [place(new), place(old).opacity(move || at.get())],
    };
    let frame = framed(bw, bh, layers);
    let width = (bw + 2.0).max(320.0);
    view().items_center().child(frame).child(
        view()
            .w(px(width))
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .pt(px(4.0))
            .child(end_caption("After", new))
            .child(view().flex_1().pt(px(8.0)).child(the_slider(mode, at)))
            .child(end_caption("Before", old)),
    )
}

fn end_caption(name: &'static str, s: &Shot) -> View {
    view()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .pt(px(6.0))
        .child(label(name, 12.0, FG2).font_weight(FontWeight::MEDIUM))
        .child(label(sizes(s), 11.0, DIM))
}

fn the_slider(mode: ImageMode, at: Signal<f32>) -> impl IntoElement {
    slider()
        .min(0.0)
        .max(1.0)
        .step(0.0)
        .value(move || SliderValue::Single(f64::from(at.get())))
        .accessibility_label(if mode == ImageMode::Swipe {
            "Where the new image ends"
        } else {
            "Opacity of the old image"
        })
        .test_id("image-slider")
        // Inset by half a thumb: at either end the thumb stays inside the
        // track, where presses reach it.
        .track_style(|s| s.w_full().h(px(20.0)).px(px(7.0)).justify_center())
        .indicator_style(|s| s.h(px(3.0)).rounded(px(2.0)).bg(white_a(0.14)))
        .range_style(|s| s.rounded(px(2.0)).bg(white_a(0.32)))
        .thumb_style(|s| {
            s.size(px(14.0))
                .rounded(px(7.0))
                .bg(crate::style::c(FG))
                .border_1()
                .border_color(white_a(0.25))
        })
        .on_change(move |v: &SliderValue| {
            #[allow(clippy::cast_possible_truncation, reason = "a value from 0 to 1")]
            at.set(v.start() as f32);
        })
}

thread_local! {
    static TILE_SRC: ImageSrc = tile();
}

/// One checkerboard tile, drawn at twice its size in points for sharp edges.
fn tile() -> ImageSrc {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "256"
    )]
    let side = (TILE * 2.0) as u32;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let light = ((x / (SQUARE * 2)) + (y / (SQUARE * 2))).is_multiple_of(2);
            let v = if light { 0x3a } else { 0x2c };
            pixels.extend_from_slice(&[v, v, v + 2, 255]);
        }
    }
    ImageSrc::rgba(side, side, pixels).size(Size::new(px(TILE), px(TILE)))
}

/// A checkerboard of `w` × `h`, behind transparent pixels.
fn checker(w: f32, h: f32) -> View {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a few tiles"
    )]
    let (cols, rows) = ((w / TILE).ceil() as usize, (h / TILE).ceil() as usize);
    let src = TILE_SRC.with(Clone::clone);
    #[allow(clippy::cast_precision_loss, reason = "a few tiles")]
    let width = cols as f32 * TILE;
    view()
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .w(px(width))
        .flex_row()
        .flex_wrap()
        .pointer_events(PointerEvents::None)
        .children((0..cols * rows).map(|_| image(src.clone()).w(px(TILE)).h(px(TILE)).flex_none()))
}
