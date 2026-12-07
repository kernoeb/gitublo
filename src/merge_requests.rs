//! What merge requests share: their status words, their description, links.

use gitublo_core::{MergeRequest, MergeStatus, RemoteKind};
use nsh_base::text_view;
use nsh_base::text_view::{MarkdownOptions, TextViewLinkPressEvent};
use nsh_core::prelude::*;

use crate::style::{AMBER, DIM, FG3, GREEN, MUTED, RED, c};
use crate::widgets::label;

/// What stops the merge, or that nothing does. None when it is not known.
pub fn status_text(s: MergeStatus) -> Option<(&'static str, u32)> {
    Some(match s {
        MergeStatus::Ready => ("Ready to merge", GREEN),
        MergeStatus::Conflicts => ("Conflicts", RED),
        MergeStatus::NeedsRebase => ("Needs a rebase", AMBER),
        MergeStatus::NeedsApproval => ("Needs approval", AMBER),
        MergeStatus::ChangesRequested => ("Changes requested", AMBER),
        MergeStatus::OpenThreads => ("Unresolved threads", AMBER),
        MergeStatus::WaitingForPipeline => ("Waits for the pipeline", MUTED),
        MergeStatus::Checking => ("Checking", MUTED),
        MergeStatus::Blocked => ("Blocked", AMBER),
        MergeStatus::Draft | MergeStatus::Unknown => return None,
    })
}

pub fn site(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::GitLab => "GitLab",
        RemoteKind::GitHub => "GitHub",
        RemoteKind::Other => "browser",
    }
}

pub fn of_branch<'a>(list: &'a [MergeRequest], branch: &str) -> Option<&'a MergeRequest> {
    list.iter().find(|m| m.is_for(branch))
}

pub fn open_in_browser(url: String) {
    spawn(async move {
        if !open_url(url.clone()).await {
            log::warn!("could not open {url}");
        }
    });
}

/// The description as Markdown. Links open in the browser, on the merge
/// request's server for a path.
pub fn description(m: &MergeRequest) -> AnyElement {
    if m.description.trim().is_empty() {
        return label("No description", 13.0, DIM).into_element();
    }
    let base = origin(&m.url).to_owned();
    // Formulas read "$5 and $6" wrongly, and images would load from the
    // server without the user's login, so they show their text.
    let options = MarkdownOptions {
        math: false,
        images: false,
        ..MarkdownOptions::default()
    };
    text_view()
        .markdown(m.description.clone())
        .options(options)
        .selectable(true)
        .text_size(px(13.0))
        .text_color(c(FG3))
        .on_link_press(move |e: &TextViewLinkPressEvent| {
            if let Some(url) = absolute(&e.url, &base) {
                open_in_browser(url);
            }
        })
        .into_element()
}

/// The scheme and host of a web URL, without its path.
fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    url[after_scheme..]
        .find('/')
        .map_or(url, |i| &url[..after_scheme + i])
}

/// The URL a link of a description opens: a path is on the merge request's
/// server; only web links open.
fn absolute(url: &str, origin: &str) -> Option<String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Some(url.to_owned())
    } else if url.starts_with('/') && !url.starts_with("//") {
        Some(format!("{origin}{url}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_open_on_the_server() {
        let o = origin("https://gitlab.example.com/acme/shop/-/merge_requests/3");
        assert_eq!(o, "https://gitlab.example.com");
        assert_eq!(
            absolute("/uploads/a.png", o).as_deref(),
            Some("https://gitlab.example.com/uploads/a.png")
        );
        assert_eq!(
            absolute("https://x.test/a", o).as_deref(),
            Some("https://x.test/a")
        );
        assert_eq!(absolute("#heading", o), None);
        assert_eq!(absolute("javascript:alert(1)", o), None);
        assert_eq!(absolute("//evil.test", o), None);
    }
}
