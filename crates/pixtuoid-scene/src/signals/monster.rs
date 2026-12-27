//! The bug that keeps coming back, as a monster in its project's zone.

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
