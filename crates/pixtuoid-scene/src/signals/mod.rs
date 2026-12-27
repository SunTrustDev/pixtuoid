//! What the office shows of its [`Signals`](pixtuoid_core::signals::Signals): each family a module of its
//! own, drawn in the cutaway alone as [`Stamp`]s beside the pieces the sim
//! places.

use std::sync::Arc;
use std::time::SystemTime;

use crate::anim::Timing;
use crate::display::compose::Office;
use crate::display::pen::{ArtPx, Pen};
use crate::display::{Layer, PieceKind, Span};
use crate::sim::SimFrame;
use crate::sprite::{Frame, Rgb, RgbBuffer};

pub(crate) mod flights;
pub(crate) mod marks;
pub(crate) mod monster;
pub(crate) mod rooms;

/// Art pixels to a layout unit: what every stamp's art is drawn at.
pub(crate) const DENSITY: u16 = 4;

/// What a family draws from.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) frame: &'a SimFrame,
    pub(crate) office: Office<'a>,
    /// Loops read its beat, which a reader of reduced motion holds still; what
    /// began at a signal's time reads its clock.
    pub(crate) timing: Timing,
}

/// Queue every family's pieces, which the depth sort then orders with the
/// office's own.
pub(crate) fn push(view: &View<'_>, order: &mut Vec<(Span, PieceKind)>) {
    marks::push(view, order);
    flights::push(view, order);
    rooms::push(view, order);
    monster::push(view, order);
}

/// Whether a family moves between the office's beats at `now`, which keeps the
/// frames coming.
pub(crate) fn moves(frame: &SimFrame, now: SystemTime) -> bool {
    marks::moves(frame, now)
        || flights::moves(frame, now)
        || rooms::moves(frame, now)
        || monster::moves(frame, now)
}

/// `now` as the signals' times are.
pub(crate) fn epoch_ms(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One piece of art, laid at an art pixel.
#[derive(Debug, Clone)]
pub(crate) struct Stamp {
    art: Arc<Frame>,
    at: (u16, u16),
    glows: bool,
}

impl std::hash::Hash for Stamp {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (self.at, self.glows, self.art.width()).hash(h);
        self.art.as_slice().hash(h);
    }
}

impl Stamp {
    /// `art` with its top-left at art pixel `at`, sorted on row `depth` in
    /// `layer`, as a piece to queue; what lies off the top or the left is cut.
    /// `None` when nothing is left.
    pub(crate) fn piece(
        art: &Arc<Frame>,
        at: (i32, i32),
        (depth, layer): (u16, Layer),
        glows: bool,
    ) -> Option<(Span, PieceKind)> {
        let cut = |v: i32| u16::try_from((-v).max(0)).ok();
        let (cx, cy) = (cut(at.0)?, cut(at.1)?);
        let (w, h) = (
            art.width().checked_sub(cx).filter(|w| *w > 0)?,
            art.height().checked_sub(cy).filter(|h| *h > 0)?,
        );
        let art = if (cx, cy) == (0, 0) {
            Arc::clone(art)
        } else {
            let row = usize::from(art.width());
            let pixels = (art.as_slice().chunks_exact(row).skip(usize::from(cy)))
                .flat_map(|r| r[usize::from(cx)..].iter().copied())
                .collect();
            Arc::new(Frame::from_pixels(w, h, pixels))
        };
        let (x, y) = (
            u16::try_from(at.0.max(0)).ok()?,
            u16::try_from(at.1.max(0)).ok()?,
        );
        let span = Span {
            x0: x / DENSITY,
            x1: x.checked_add(w - 1)? / DENSITY,
            y0: y / DENSITY,
            y1: y.checked_add(h - 1)? / DENSITY,
            depth,
            layer,
        };
        let stamp = Self {
            art,
            at: (x, y),
            glows,
        };
        Some((span, PieceKind::Stamp(stamp)))
    }

    /// Whether it gives its own light rather than taking the room's.
    pub(crate) fn glows(&self) -> bool {
        self.glows
    }

    /// Paint it; nothing on a grid its art isn't drawn for.
    pub(crate) fn paint(&self, pen: Pen, buf: &mut RgbBuffer) {
        if pen.density().get() != DENSITY {
            return;
        }
        let k = pen.buffer(ArtPx(1)).0;
        let (Some(scale), at) = (
            std::num::NonZeroU16::new(k),
            (
                pen.buffer(ArtPx(self.at.0)).0,
                pen.buffer(ArtPx(self.at.1)).0,
            ),
        ) else {
            return;
        };
        crate::sprite::blit::blit_frame_scaled(&self.art, at.0, at.1, scale, buf);
    }
}

/// Art drawn in `rows`, a character a pixel in `inks`; any other is clear.
/// Short rows are clear to the longest's width.
pub(crate) fn art(rows: &[&str], inks: &[(char, u32)]) -> Arc<Frame> {
    let w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let pixels = (rows.iter())
        .flat_map(|row| {
            let mut row = row.chars();
            (0..w).map(move |_| row.next())
        })
        .map(|c| {
            let c = c?;
            (inks.iter().find(|(key, _)| *key == c)).map(|&(_, hex)| Rgb::from_u32(hex))
        })
        .collect();
    let size = |n: usize| u16::try_from(n).unwrap_or(0);
    Arc::new(Frame::from_pixels(size(w), size(rows.len()), pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INKS: &[(char, u32)] = &[('a', 0x00ff_0000), ('b', 0x0000_ff00)];

    #[test]
    fn a_stamp_off_the_corner_keeps_what_shows() {
        let art = art(&["ab", "ba"], INKS);
        let row = (9, Layer::Over);
        let (span, _) = Stamp::piece(&art, (-1, 7), row, false).expect("a column shows");
        assert_eq!((span.x0, span.x1, span.y0, span.y1), (0, 0, 1, 2));
        assert!(Stamp::piece(&art, (-2, 0), row, false).is_none(), "all cut");
    }

    #[test]
    fn a_short_row_is_clear_to_the_width() {
        let art = art(&["a", "ab"], INKS);
        assert_eq!((art.width(), art.height()), (2, 2));
        assert_eq!(art.as_slice()[1], None);
    }
}
