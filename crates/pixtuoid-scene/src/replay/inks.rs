//! The theme's colours a replay's timeline and card are drawn in, resolved here
//! so the painter reads no theme.

use crate::sprite::Rgb;
use crate::theme::Theme;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Inks {
    pub(crate) plate: Rgb,
    pub(crate) title: Rgb,
    pub(crate) text: Rgb,
    pub(crate) faint: Rgb,
    pub(crate) work: Rgb,
    pub(crate) user: Rgb,
    pub(crate) nothing: Rgb,
    pub(crate) nobody: Rgb,
    pub(crate) release: Rgb,
}

impl Inks {
    pub(crate) fn of(theme: &Theme) -> Self {
        let ui = &theme.ui;
        Self {
            plate: ui.tooltip_bg,
            title: ui.tooltip_title,
            text: ui.tooltip_text,
            faint: ui.tooltip_dim,
            work: ui.label_running,
            user: ui.label_requires_action,
            nothing: ui.label_idle,
            nobody: ui.tooltip_bg.ramp(1),
            release: ui.neon_star,
        }
    }
}
