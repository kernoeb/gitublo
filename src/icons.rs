//! Inline stroke icons. They draw in the element's text colour.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

const SEARCH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/></svg>"#;
const FOLDER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M3 7h6l2 2h10v10H3z"/></svg>"#;
const WORKTREE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="9" r="2"/><path d="M6 7v10M18 11c0 4-6 3-12 6"/></svg>"#;
const BACK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"/></svg>"#;
const STAR: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2l3 7 7 .6-5.3 4.7 1.6 7.2L12 17.8 5.7 21.5l1.6-7.2L2 9.6 9 9z"/></svg>"#;

fn icon(markup: &'static str, size: f32, color: AdaptiveColor) -> Svg {
    svg(ImageSrc::svg_markup(markup))
        .size(px(size))
        .text_color(color)
}

pub fn search(size: f32, color: AdaptiveColor) -> Svg {
    icon(SEARCH, size, color)
}
pub fn folder(size: f32, color: AdaptiveColor) -> Svg {
    icon(FOLDER, size, color)
}
pub fn worktree(size: f32, color: AdaptiveColor) -> Svg {
    icon(WORKTREE, size, color)
}
pub fn back(size: f32, color: AdaptiveColor) -> Svg {
    icon(BACK, size, color)
}
pub fn star(size: f32, color: AdaptiveColor) -> Svg {
    icon(STAR, size, color)
}
