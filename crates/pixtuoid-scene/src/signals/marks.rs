//! What rides on one agent or lights the whole room: cobwebs, a raised hand,
//! sweat, a smoking screen, alarm lights.

use std::time::SystemTime;

use super::View;
use crate::display::{PieceKind, Span};
use crate::sim::SimFrame;

/// Queue this family's pieces.
pub(crate) fn push(_view: &View<'_>, _order: &mut Vec<(Span, PieceKind)>) {}

/// Whether it moves between beats at `now`.
pub(crate) fn moves(_frame: &SimFrame, _now: SystemTime) -> bool {
    false
}
