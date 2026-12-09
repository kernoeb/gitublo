//! Lucide icons, plus the two forge marks Lucide does not have. They draw in
//! the element's text colour.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use nsh_icon::Icon;
use nsh_icon_lucide::Lucide;

// The forge marks are single-colour strokes, after Feather's (MIT).
const GITLAB: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22.65 14.39L12 22.13 1.35 14.39a.84.84 0 0 1-.3-.94l1.22-3.78 2.44-7.51A.42.42 0 0 1 4.82 2a.43.43 0 0 1 .58 0 .42.42 0 0 1 .11.18l2.44 7.49h8.1l2.44-7.51A.42.42 0 0 1 18.6 2a.43.43 0 0 1 .58 0 .42.42 0 0 1 .11.18l2.44 7.51L23 13.45a.84.84 0 0 1-.35.94z"/></svg>"#;
const GITHUB: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 19c-5 1.5-5-2.5-7-3m14 6v-3.87a3.37 3.37 0 0 0-.94-2.61c3.14-.35 6.44-1.54 6.44-7A5.44 5.44 0 0 0 20 4.77 5.07 5.07 0 0 0 19.91 1S18.73.65 16 2.48a13.38 13.38 0 0 0-7 0C6.27.65 5.09 1 5.09 1A5.07 5.07 0 0 0 5 4.77a5.44 5.44 0 0 0-1.5 3.78c0 5.42 3.3 6.61 6.44 7A3.37 3.37 0 0 0 9 18.13V22"/></svg>"#;

// Lucide's star, filled: a favourite reads better as a solid star.
const STAR: Icon = Icon::new(
    "star-filled",
    "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='currentColor' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z'/%3E%3C/svg%3E",
);

fn icon(src: impl IntoReactive<ImageSrc>, size: f32, color: AdaptiveColor) -> Svg {
    svg(src).size(px(size)).text_color(color)
}

fn markup(markup: &'static str, size: f32, color: AdaptiveColor) -> Svg {
    icon(ImageSrc::svg_markup(markup), size, color)
}

pub fn search(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Search, size, color)
}
pub fn worktree(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::GitBranch, size, color)
}
pub fn arrow_up(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::ArrowUp, size, color)
}
pub fn tag(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Tag, size, color)
}
pub fn star(size: f32, color: AdaptiveColor) -> Svg {
    icon(STAR, size, color)
}
pub fn gitlab(size: f32, color: AdaptiveColor) -> Svg {
    markup(GITLAB, size, color)
}
pub fn github(size: f32, color: AdaptiveColor) -> Svg {
    markup(GITHUB, size, color)
}
pub fn bot(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Bot, size, color)
}
pub fn lock(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Lock, size, color)
}
pub fn globe(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Globe, size, color)
}
pub fn building(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Building2, size, color)
}
pub fn ticket(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Ticket, size, color)
}
pub fn finder(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Folder, size, color)
}
pub fn pencil(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Pencil, size, color)
}
pub fn gear(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::Settings, size, color)
}
pub fn close(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::X, size, color)
}
pub fn sliders(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::SlidersHorizontal, size, color)
}
pub fn chevron(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::ChevronDown, size, color)
}
pub fn chevron_right(size: f32, color: AdaptiveColor) -> Svg {
    icon(Lucide::ChevronRight, size, color)
}

/// A small mark inside a round badge, drawn with thicker lines so it holds
/// its own at 9 points, as the bold glyphs it replaces did.
pub fn badge_mark(glyph: Icon, size: f32, color: AdaptiveColor) -> Svg {
    icon(glyph.src_with_stroke_width(3.0), size, color)
}
