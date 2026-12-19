//! Small pieces both screens use.

use nsh_core::prelude::*;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use gitublo_core::PipelineStatus;
use nsh_core::element::input;
use nsh_icon::Icon;
use nsh_icon_lucide::Lucide;

use crate::style::{
    ACCENT, BG, DIM, FAINT, FG, GREEN, MERGED, MONO, RED, c, ca, monogram, person_color,
    project_color, white_a,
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

/// A project's monogram tile.
pub fn tile(name: &str, size: f32) -> View {
    let color = project_color(name);
    let font = if size < 20.0 {
        9.0
    } else {
        (size * 0.4).round()
    };
    let letters = monogram(name);
    // The text box is rounded up to whole pixels and holds the whole line
    // height, so centring it leaves capitals low and left: centre their
    // middle instead, from the font's own measures.
    let width = text_metrics(&format!("700 {font}px system-ui"), &letters)
        .width
        .0;
    let middle = signal(CAPITALS.with(|c| c.borrow().get(&font.to_bits()).copied()));
    view()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.24))
        .bg(c(color))
        .child(
            label(letters, font, 0xff_ff_ff)
                .font_weight(FontWeight::BOLD)
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .on_text_layout(move |g| {
                    if let [line] = g.lines().as_slice() {
                        let leading = line.height.0 - line.ascender.0 - line.descender.0;
                        let mid =
                            line.y.0 + leading / 2.0 + line.ascender.0 - line.cap_height.0 / 2.0;
                        CAPITALS.with(|c| c.borrow_mut().insert(font.to_bits(), mid));
                        if middle.get_untracked() != Some(mid) {
                            middle.set(Some(mid));
                        }
                    }
                })
                .translate_x(px((size - width) / 2.0))
                .translate_y(move || {
                    // At 1x, macOS draws the tops of small capitals about 0.3 px
                    // above their cap height (measured), so they look high.
                    let thicker = if pixel_ratio() < 1.5 { 0.17 } else { 0.0 };
                    px(size / 2.0 - middle.get().unwrap_or(size / 2.0) + thicker)
                })
                // Only the first tile of a size waits a frame for its measures.
                .opacity(move || if middle.get().is_some() { 1.0_f32 } else { 0.0 }),
        )
}

thread_local! {
    /// How far below the top of its text box the middle of the capitals
    /// is, by font size: the same for every monogram of that size.
    static CAPITALS: RefCell<HashMap<u32, f32>> = RefCell::default();
}

/// A shortcut as a small key cap: "⌘O" on macOS, "Ctrl+O" elsewhere.
pub fn key_cap(keys: &str) -> Text {
    text(key_label(keys))
        .flex_none()
        .text_size(px(12.0))
        .text_color(c(DIM))
        .px(px(5.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(white_a(0.10))
}

/// A smaller key cap, inside filter fields: "⌘1".
pub fn small_key(keys: &str) -> Text {
    text(key_label(keys))
        .flex_none()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(c(FAINT))
        .px(px(4.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(white_a(0.10))
}

/// A hint shown above an element while the pointer rests on it.
pub fn tip(s: impl Into<SharedString>) -> AnyElement {
    view()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(white_a(0.12))
        .bg(c(crate::style::MENU))
        .child(label(s, 12.0, FG))
        .into_element()
}

/// What a pipeline badge shows: a merged branch, or a pipeline's state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Badge {
    Merged,
    Pipeline(Option<PipelineStatus>),
}

impl Badge {
    /// The mark (none: a dot), its colour, and the words a screen reader and
    /// a tooltip use.
    pub fn parts(self) -> (Option<Icon>, u32, &'static str) {
        match self {
            Badge::Merged => (Some(Lucide::GitMerge), MERGED, "Merged"),
            Badge::Pipeline(Some(PipelineStatus::Passed)) => {
                (Some(Lucide::Check), GREEN, "Pipeline passed")
            }
            Badge::Pipeline(Some(PipelineStatus::Failed)) => {
                (Some(Lucide::X), RED, "Pipeline failed")
            }
            Badge::Pipeline(Some(PipelineStatus::Running)) => (None, ACCENT, "Pipeline running"),
            Badge::Pipeline(Some(PipelineStatus::Pending)) => (None, DIM, "Pipeline waiting"),
            Badge::Pipeline(Some(PipelineStatus::Manual)) => {
                (None, DIM, "Pipeline waits for a manual job")
            }
            Badge::Pipeline(Some(PipelineStatus::Canceled)) => {
                (Some(Lucide::X), DIM, "Pipeline canceled")
            }
            Badge::Pipeline(Some(PipelineStatus::Skipped)) => (None, DIM, "Pipeline skipped"),
            Badge::Pipeline(None) => (None, DIM, "No pipeline"),
        }
    }
}

/// A small round badge: a green check passed, a red cross failed, a blue dot
/// running, grey for the rest, a purple merge mark for a merged branch.
pub fn badge(b: Badge) -> View {
    let (mark, color, words) = b.parts();
    view()
        .flex_none()
        .size(px(14.0))
        .rounded(px(7.0))
        .bg(ca(color, if b == Badge::Merged { 0.13 } else { 0.2 }))
        .items_center()
        .justify_center()
        .label(words)
        .tooltip(tip(words))
        .child(match mark {
            Some(m) => crate::icons::badge_mark(m, 9.0, c(color)).into_element(),
            None => dot(3.0, c(color)).into_element(),
        })
}

/// Profile pictures found so far, by "host\nemail". None: the person has none.
pub type Pictures = Signal<HashMap<String, Option<PathBuf>>>;

pub fn picture_key(host: &str, email: &str) -> String {
    format!("{host}\n{}", email.trim().to_lowercase())
}

/// A person's picture, or their initial on a colour of their own (a bot
/// icon for an assistant).
pub fn avatar(pictures: Pictures, host: Option<&str>, name: &str, email: &str, size: f32) -> View {
    let key = host.map(|h| picture_key(h, email));
    let initial: String = name.chars().take(1).collect::<String>().to_uppercase();
    let color = person_color(name);
    let assistant = gitublo_core::is_assistant(email);
    let path = computed(move || {
        key.as_ref()
            .and_then(|k| pictures.with(|p| p.get(k).cloned().flatten()))
    });
    view()
        .flex_none()
        .size(px(size))
        .rounded(px(size / 2.0))
        .overflow_hidden()
        .bg(c(color))
        .items_center()
        .justify_center()
        .child(dynamic(move || {
            // Only this person's picture draws the avatar again, not another
            // person's arriving.
            match path.get() {
                Some(path) => image(format!("file://{}", path.display()))
                    .size(px(size))
                    .into_element(),
                // An assistant or a bot reads as one, not as an unknown person.
                None if assistant => {
                    crate::icons::bot((size * 0.62).round(), c(0xff_ff_ff)).into_element()
                }
                None => label(initial.clone(), (size * 0.5).round(), 0xff_ff_ff)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_element(),
            }
        }))
}

/// A quiet filter field: a search icon, the input, and its key cap. A press
/// anywhere in the row gives it the keyboard.
pub fn filter_field(
    query: Signal<String>,
    field: ElementRef,
    placeholder: impl Fn() -> String + 'static,
    keys: &str,
    id: &'static str,
) -> View {
    let escape = crate::keys::field_escape(query, field);
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .cursor(Cursor::Text)
        .on_press(move || field.focus())
        .child(crate::icons::search(12.0, c(FAINT)))
        .child(
            input()
                .element_ref(&field)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .text_color(c(FG))
                .value(move || query.get())
                .placeholder(placeholder)
                .placeholder_color(rgb(FAINT).to_hsla())
                .test_id(id)
                .on_key_press(escape)
                .on_submit(move |_: &str| field.blur())
                .on_change(move |t: &str| query.set(t.to_owned())),
        )
        .child(small_key(keys))
}

/// A light switch, on the left of a menu item.
pub fn switch(on: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .flex_none()
        .flex_row()
        .w(px(22.0))
        .h(px(13.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(move || {
            if on() {
                ca(ACCENT, 0.45)
            } else {
                white_a(0.12)
            }
        })
        .child(
            view()
                .ml(move || px(if on() { 9.0 } else { 0.0 }))
                .size(px(9.0))
                .rounded(px(5.0))
                .bg(move || if on() { c(FG) } else { white_a(0.55) }),
        )
}

/// A radio button of a menu.
pub fn radio(on: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .flex_none()
        .size(px(14.0))
        .rounded(px(7.0))
        .border(px(1.5))
        .border_color(move || if on() { c(ACCENT) } else { white_a(0.3) })
        .items_center()
        .justify_center()
        .child(
            view()
                .size(px(6.0))
                .rounded(px(3.0))
                .bg(move || if on() { c(ACCENT) } else { white_a(0.0) }),
        )
}

/// Initials of each person on their colour, overlapping, or their pictures.
/// The first person, the author, is on top.
pub fn faces(
    pictures: Pictures,
    host: Option<&str>,
    names: &[String],
    emails: &[String],
    size: f32,
) -> View {
    view()
        .flex_row()
        .flex_none()
        .child(names.iter().take(4).enumerate().map(|(i, name)| {
            let email = emails.get(i).map_or("", String::as_str);
            avatar(pictures, host, name, email, size)
                .border_1()
                .border_color(c(BG))
                .ml(px(if i == 0 { 0.0 } else { -size / 3.0 }))
                .z_index(4 - i32::try_from(i).unwrap_or(4))
        }))
}

/// The background of a row that can be selected: the selection's colour
/// whenever it is selected, hovered or not, and the hover wash only on the
/// other rows, so a click shows at once under the pointer.
pub trait SelectableRow {
    #[must_use]
    fn selected_bg(
        self,
        selected: impl Fn() -> Option<AdaptiveColor> + 'static,
        wash: AdaptiveColor,
    ) -> Self;
}

impl SelectableRow for View {
    fn selected_bg(
        self,
        selected: impl Fn() -> Option<AdaptiveColor> + 'static,
        wash: AdaptiveColor,
    ) -> Self {
        let hovered = signal(false);
        self.on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
            .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
            .bg(move || {
                selected().unwrap_or_else(|| if hovered.get() { wash } else { white_a(0.0) })
            })
    }
}

/// One choice of a [`segmented`] switch: its name, whether it is on, and
/// what picking it does.
pub struct Segment {
    pub name: &'static str,
    pub on: std::rc::Rc<dyn Fn() -> bool>,
    pub pick: std::rc::Rc<dyn Fn()>,
}

/// Choices side by side in one box, the one on lit: "2-up | Swipe".
/// Each test id is `id` then the name, in lower case with dashes.
pub fn segmented(group: &'static str, id: &'static str, parts: Vec<Segment>) -> View {
    let mut row = view()
        .flex_row()
        .flex_none()
        .p(px(2.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(white_a(0.10))
        .role(AccessibilityRole::Radiogroup)
        .label(group);
    for Segment { name, on, pick } in parts {
        let lit = on.clone();
        let colour = on.clone();
        row = row.child(
            view()
                .h(px(22.0))
                .px(px(9.0))
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .bg(move || if lit() { white_a(0.12) } else { white_a(0.0) })
                .cursor(Cursor::Pointer)
                .role(AccessibilityRole::Radio)
                .label(name)
                .test_id(&format!("{id}{}", name.to_lowercase().replace(' ', "-")))
                .on_press(move || {
                    if !on() {
                        pick();
                    }
                })
                .child(
                    text(name)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || c(if colour() { FG } else { DIM })),
                ),
        );
    }
    row
}
