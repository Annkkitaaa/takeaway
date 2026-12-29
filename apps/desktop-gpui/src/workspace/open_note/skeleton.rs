use gpui::{div, prelude::*};

use crate::ui::theme::{Theme, radius};

/// The loading bars, without the pulse.
pub(super) fn loading_skeleton(colors: Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .px_4()
        .py_5()
        .child(
            div()
                .h_5()
                .w(gpui::relative(0.6))
                .rounded(radius::SM)
                .bg(colors.muted),
        )
        .child(
            div()
                .h_4()
                .w(gpui::relative(0.8))
                .rounded(radius::SM)
                .bg(colors.muted.opacity(0.8)),
        )
        .child(
            div()
                .h_4()
                .w(gpui::relative(2. / 3.))
                .rounded(radius::SM)
                .bg(colors.muted.opacity(0.7)),
        )
}
