//! The keyboard across the panes, as in Finder's column view: ← and → move
//! between the panes, ↑ and ↓ in the one the keyboard is in.

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::{Ctx, Pane, sidebar};

/// A move of the selection in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

/// Rows a page key jumps.
const PAGE: usize = 10;

impl Move {
    /// The position after the move, in a list of `len` from `at`. Moves stop
    /// at the ends; with nothing selected, any move picks the first row.
    pub fn apply(self, at: Option<usize>, len: usize) -> Option<usize> {
        let last = len.checked_sub(1)?;
        Some(match (self, at) {
            (Move::First, _) | (_, None) => 0,
            (Move::Last, _) => last,
            (Move::Down, Some(i)) => (i + 1).min(last),
            (Move::Up, Some(i)) => i.saturating_sub(1),
            (Move::PageDown, Some(i)) => (i + PAGE).min(last),
            (Move::PageUp, Some(i)) => i.saturating_sub(PAGE),
        })
    }
}

/// A sheet, the palette or the shortcuts cover the window: the panes keep
/// still under them.
fn covered(ctx: &Ctx) -> bool {
    ctx.palette.get_untracked() || ctx.help.get_untracked() || ctx.sheets.any()
}

fn screen(ctx: &Ctx) -> Option<crate::project::Controls> {
    *ctx.screen.borrow()
}

/// Moves the keyboard to the next or previous pane. The panes right of the
/// project list need an open project.
fn change_pane(ctx: &Ctx, forward: bool) {
    let pane = ctx.pane.get_untracked();
    let next = if forward {
        pane.next()
    } else {
        pane.previous()
    };
    if let Some(next) = next
        && (next == Pane::Projects || screen(ctx).is_some())
    {
        ctx.pane.set(next);
    }
}

fn step(ctx: &Ctx, mv: Move) {
    if covered(ctx) {
        return;
    }
    match ctx.pane.get_untracked() {
        Pane::Projects => sidebar::move_selection(ctx, mv),
        pane => {
            if let Some(s) = screen(ctx) {
                s.move_in(pane, mv);
            }
        }
    }
}

/// The keys of the panes, bound once in the root: the project screen comes
/// and goes with the open project, the pane the keyboard is in stays.
pub fn bind(ctx: &Ctx) {
    let options = |when: When, repeat: bool| KeyOptions {
        when,
        repeat,
        ..KeyOptions::default()
    };
    // Up and down also work from a filter field: type, then pick in the list.
    let moves = [
        ("up", Move::Up, When::Always),
        ("down", Move::Down, When::Always),
        ("pageup", Move::PageUp, When::NotEditing),
        ("pagedown", Move::PageDown, When::NotEditing),
        ("home", Move::First, When::NotEditing),
        ("end", Move::Last, When::NotEditing),
        ("alt+up", Move::First, When::NotEditing),
        ("alt+down", Move::Last, When::NotEditing),
    ];
    for (keys, mv, when) in moves {
        let ctx = ctx.clone();
        on_key_with(keys, options(when, true), move |_| step(&ctx, mv));
    }
    for (keys, mv) in [("shift+up", Move::Up), ("shift+down", Move::Down)] {
        let ctx = ctx.clone();
        on_key_with(keys, options(When::NotEditing, true), move |_| {
            if !covered(&ctx)
                && let Some(s) = screen(&ctx)
            {
                s.extend_in(ctx.pane.get_untracked(), mv);
            }
        });
    }
    for (keys, forward) in [("left", false), ("right", true)] {
        let ctx = ctx.clone();
        on_key_with(keys, options(When::NotEditing, false), move |_| {
            if !covered(&ctx) {
                change_pane(&ctx, forward);
            }
        });
    }
    {
        let ctx = ctx.clone();
        on_key_with("enter", options(When::NotEditing, false), move |_| {
            if !covered(&ctx) && ctx.pane.get_untracked() != Pane::Diff {
                change_pane(&ctx, true);
            }
        });
    }
    {
        let ctx = ctx.clone();
        on_key_with("escape", options(When::NotEditing, false), move |_| {
            if covered(&ctx) || crate::keys::escape_was_for_a_field() {
                return;
            }
            if screen(&ctx).is_some_and(|s| s.close_overlay()) {
                return;
            }
            change_pane(&ctx, false);
        });
    }
    for (keys, next) in [("]", true), ("[", false), ("n", true), ("shift+n", false)] {
        let ctx = ctx.clone();
        on_key_with(keys, options(When::NotEditing, true), move |_| {
            if covered(&ctx) {
                return;
            }
            let pane = ctx.pane.get_untracked();
            let letter = keys.ends_with('n');
            // N in the project list is a letter like the others.
            if letter && pane == Pane::Projects {
                if keys == "n" {
                    sidebar::type_ahead(&ctx, 'n');
                }
            } else if (!letter || matches!(pane, Pane::Files | Pane::Diff))
                && let Some(s) = screen(&ctx)
            {
                s.jump_to_change(next);
            }
        });
    }
    for ch in ('a'..='z').chain('0'..='9').filter(|c| *c != 'n') {
        let ctx = ctx.clone();
        on_key_with(
            &ch.to_string(),
            options(When::NotEditing, false),
            move |_| {
                if !covered(&ctx) && ctx.pane.get_untracked() == Pane::Projects {
                    sidebar::type_ahead(&ctx, ch);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_stop_at_the_ends() {
        assert_eq!(Move::Down.apply(None, 3), Some(0));
        assert_eq!(Move::Down.apply(Some(2), 3), Some(2));
        assert_eq!(Move::Up.apply(Some(0), 3), Some(0));
        assert_eq!(Move::Up.apply(Some(1), 3), Some(0));
        assert_eq!(Move::Down.apply(None, 0), None);
        assert_eq!(Move::PageDown.apply(Some(5), 30), Some(15));
        assert_eq!(Move::PageDown.apply(Some(25), 30), Some(29));
        assert_eq!(Move::PageUp.apply(Some(5), 30), Some(0));
        assert_eq!(Move::Last.apply(Some(1), 30), Some(29));
        assert_eq!(Move::First.apply(None, 30), Some(0));
    }

    #[test]
    fn panes_go_left_to_right() {
        assert_eq!(Pane::Projects.next(), Some(Pane::Branches));
        assert_eq!(Pane::Files.next(), Some(Pane::Diff));
        assert_eq!(Pane::Diff.next(), None);
        assert_eq!(Pane::Projects.previous(), None);
        assert_eq!(Pane::History.previous(), Some(Pane::Branches));
    }
}
