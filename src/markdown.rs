//! A changed Markdown file in the diff pane: its diff, or its new version
//! rendered ("Diff | Preview").

use std::rc::Rc;

use nsh_base::text_view;
use nsh_base::text_view::{MarkdownOptions, TextViewLinkPressEvent};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::merge_requests::open_in_browser;
use crate::style::{FG3, c};
use crate::widgets::{Segment, segmented};

/// "Diff | Preview", for a Markdown file.
pub fn mode_switch(ctx: &Ctx) -> View {
    let part = |name: &'static str, preview: bool| {
        let prefs = ctx.prefs;
        let ctx = ctx.clone();
        Segment {
            name,
            on: Rc::new(move || prefs.with(|p| p.diff.markdown_preview == preview)),
            pick: Rc::new(move || ctx.edit_prefs(|p| p.diff.markdown_preview = preview)),
        }
    };
    segmented(
        "How to show the Markdown file",
        "markdown-mode-",
        vec![part("Diff", false), part("Preview", true)],
    )
}

/// The file rendered. Web links open in the browser; other links do nothing.
pub fn preview(source: impl Fn() -> Option<SharedString> + 'static) -> AnyElement {
    // Images would need the repository's files or the network, and "$5 and
    // $6" would read as a formula: both show as their text.
    let options = MarkdownOptions {
        math: false,
        images: false,
        ..MarkdownOptions::default()
    };
    scroll()
        .flex_1()
        .min_h(px(0.0))
        .test_id("markdown-preview")
        .child(
            view().py(px(20.0)).px(px(28.0)).max_w(px(860.0)).child(
                text_view()
                    .markdown(source)
                    .options(options)
                    .selectable(true)
                    .text_size(px(14.0))
                    .text_color(c(FG3))
                    .on_link_press(|e: &TextViewLinkPressEvent| {
                        if e.url.starts_with("https://") || e.url.starts_with("http://") {
                            open_in_browser(e.url.to_string());
                        }
                    }),
            ),
        )
        .into_element()
}
