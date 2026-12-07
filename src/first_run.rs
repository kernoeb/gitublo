//! The window until the user adds a folder or a repository: an empty
//! window, under the add sheet that `add_sheet::overlay` keeps open.

use nsh_core::prelude::*;

use crate::style::{CHROME, c, hairline};

pub fn first_run() -> View {
    view().flex_1().child(
        view()
            .h(px(44.0))
            .flex_none()
            .bg(c(CHROME))
            .border_b_1()
            .border_color(hairline())
            .window_drag(true),
    )
}
