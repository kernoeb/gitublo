//! Colours, sizes and small formatters shared by the views.

use std::time::{SystemTime, UNIX_EPOCH};

use nsh_core::prelude::*;

pub const BG: u32 = 0x1b_1c_20;
pub const CHROME: u32 = 0x18_19_1c;
pub const FIELD: u32 = 0x20_21_26;
pub const FG: u32 = 0xe6_e6_ea;
pub const FG2: u32 = 0xc7_c8_cf;
pub const MUTED: u32 = 0x9a_9b_a4;
pub const DIM: u32 = 0x8b_8c_95;
pub const ACCENT: u32 = 0x5b_8c_ff;
pub const GREEN: u32 = 0x3f_b9_50;
pub const AMBER: u32 = 0xe3_a3_3b;
pub const RED: u32 = 0xf2_6d_6d;
/// Text of a row that is not selected.
pub const FG3: u32 = 0xd6_d7_dd;
/// Counts and second lines.
pub const GREY: u32 = 0x7c_7d_86;
/// Headings and hints in key caps.
pub const FAINT: u32 = 0x6f_70_7a;
/// A soft link or "running" word.
pub const LINK: u32 = 0x8f_ae_e8;
/// Merged branches: muted, not alarming.
pub const MERGED: u32 = 0xa9_9b_d6;
/// The merge request panel, a step above the window.
pub const PANEL: u32 = 0x1f_20_25;
/// Menus over the window.
pub const MENU: u32 = 0x25_26_2b;

pub const MONO: &str = "Menlo";

pub fn c(hex: u32) -> AdaptiveColor {
    rgb(hex).into()
}

/// `hex` at `alpha` (0 to 1).
pub fn ca(hex: u32, alpha: f32) -> AdaptiveColor {
    rgb(hex).opacity(alpha).into()
}

/// White at `alpha`: hairlines and hover washes on the dark surfaces.
pub fn white_a(alpha: f32) -> AdaptiveColor {
    rgb(0xff_ff_ff).opacity(alpha).into()
}

pub fn hairline() -> AdaptiveColor {
    white_a(0.07)
}

/// The background of a selected row: the accent in the pane the keyboard
/// is in, a quiet grey in the others, as in Finder.
pub fn selection(focused: bool) -> AdaptiveColor {
    if focused {
        ca(ACCENT, 0.16)
    } else {
        white_a(0.08)
    }
}

/// The soft colour of a conventional-commit type word.
pub fn tag_color(kind: &str) -> u32 {
    match kind {
        "feat" => 0x6f_bf_84,
        "fix" => 0xe0_7a_7a,
        "perf" => 0xd2_9a_62,
        "test" => 0xa9_9b_d6,
        "docs" => 0x8f_ae_e8,
        "refactor" => 0x6f_b8_b2,
        _ => DIM,
    }
}

/// A commit type in at most 5 letters: "refactor" gives "refac".
pub fn short_type(kind: &str) -> String {
    match kind {
        "refactor" => "refac".to_owned(),
        "revert" => "revrt".to_owned(),
        _ => kind.chars().take(5).collect(),
    }
}

/// A colour per person, stable across runs, for initials without a picture.
pub fn person_color(name: &str) -> u32 {
    const COLORS: [u32; 6] = [
        0x55_60_7a, 0x7a_55_60, 0x4f_6e_5a, 0x6b_5a_8a, 0x8a_6a_4a, 0x4a_6f_80,
    ];
    let hash = name
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    COLORS[hash as usize % COLORS.len()]
}

/// A muted colour per project, stable across runs.
pub fn project_color(name: &str) -> u32 {
    const COLORS: [u32; 8] = [
        0x3d_5a_99, 0x2b_7c_78, 0x7a_4f_9e, 0xa3_5d_2a, 0x3d_6f_99, 0x4f_7a_3a, 0x5a_5f_9e,
        0x8f_4a_5f,
    ];
    let hash = name
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    COLORS[hash as usize % COLORS.len()]
}

/// Two letters for a project tile: "order-service" gives "OS".
pub fn monogram(name: &str) -> String {
    let parts: Vec<&str> = name
        .split(['-', '_', ' '])
        .filter(|p| !p.is_empty())
        .collect();
    let letters: String = if parts.len() >= 2 {
        parts
            .iter()
            .take(2)
            .filter_map(|p| p.chars().next())
            .collect()
    } else {
        name.chars().take(2).collect()
    };
    letters.to_uppercase()
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// "2 min", "3 h", "yesterday", "4 days".
pub fn ago(time: i64) -> String {
    let s = (now() - time).max(0);
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{} min", s / 60),
        3600..86_400 => format!("{} h", s / 3600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days", s / 86_400),
    }
}

/// "now", "5m", "6h", "2d", "3w": for dense lists.
pub fn ago_short(time: i64) -> String {
    let s = (now() - time).max(0);
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        86_400..1_209_600 => format!("{}d", s / 86_400),
        1_209_600..31_536_000 => format!("{}w", s / 604_800),
        _ => format!("{}y", s / 31_536_000),
    }
}

/// "6 December, 21:14", in local time.
pub fn date_time(time: i64) -> String {
    let (h, m) = gitublo_core::local_hour_minute(time);
    format!("{}, {h:02}:{m:02}", day_name(time))
}

/// "2 min ago", "yesterday".
pub fn ago_long(time: i64) -> String {
    match ago(time).as_str() {
        "now" => "just now".into(),
        "yesterday" => "yesterday".into(),
        other => format!("{other} ago"),
    }
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The day heading of a commit: "Today", "Yesterday", "5 December".
pub fn day_label(time: i64) -> String {
    let day = gitublo_core::local_day(time);
    let today = gitublo_core::local_day(now());
    if day == today {
        return "Today".into();
    }
    if day == today - 1 {
        return "Yesterday".into();
    }
    day_name(time)
}

/// "5 December", in local time.
pub fn day_name(time: i64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let day = gitublo_core::local_day(time);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let month = usize::try_from(m - 1)
        .ok()
        .and_then(|i| MONTHS.get(i))
        .unwrap_or(&"");
    format!("{d} {month}")
}

/// Shortens a path under the home folder to "~/…".
pub fn tilde(path: &std::path::Path) -> String {
    let home = crate::data::home();
    // `strip_prefix` compares whole folder names: "/home/an" is no prefix of "/home/anna".
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => {
            if rest.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display())
            }
        }
        _ => path.to_string_lossy().into_owned(),
    }
}

/// "12.4 MB", "830 KB".
pub fn format_size(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    if bytes >= MB {
        // Tenths of a MB, rounded, in integers: no float casts to lose precision.
        let tenths = bytes.saturating_mul(10).saturating_add(MB / 2) / MB;
        format!("{}.{} MB", tenths / 10, tenths % 10)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Changed files, untracked ones included, as the project screen lists them.
pub fn changed(s: &gitublo_core::ChangeSummary) -> u32 {
    s.files.saturating_add(s.untracked)
}

/// Whether the window shows Glass now: the setting is on and the window is
/// active. An inactive window is opaque, as Finder's is. macOS only: GTK has
/// no blur of what is behind a window.
pub fn glass(prefs: Signal<crate::data::Prefs>) -> bool {
    cfg!(target_os = "macos")
        && prefs.with(|p| p.glass)
        && nsh_core::element::desktop::window_state().is_none_or(|w| w.focused)
}

/// The blur of what is behind the window that Glass shows through.
pub fn glass_backdrop() -> MacOsBackdrop {
    let mut b = MacOsBackdrop::default();
    b.material = MacOsBackdropMaterial::UnderWindowBackground;
    b.blending = MacOsBackdropBlending::BehindWindow;
    b.state = MacOsBackdropState::Active;
    b
}
