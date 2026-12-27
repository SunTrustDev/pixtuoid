//! The building's brush: shapes, art and text laid at any pixel, what falls off
//! the picture cut.

use crate::badge::LARGE_ZOOM;
use crate::display::pen::{ArtPx, Pen};
use crate::display::text::{ADVANCE, cells};
use crate::sprite::{Frame, Pixel, Rgb, RgbBuffer};

/// A cell of the large face.
pub(super) const GLYPH_W: i32 = (ADVANCE * LARGE_ZOOM) as i32;
/// A line of it.
pub(super) const LINE_H: i32 = 16;
/// The line round everything drawn here, the office's own.
pub(super) const LINE: Rgb = Rgb::from_u32(0x1a_1a2e);

/// A box of the picture, which may reach off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rect {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
}

impl Rect {
    pub(super) fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub(super) fn right(self) -> i32 {
        self.x + self.w
    }

    pub(super) fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub(super) fn holds(self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    /// It less `by` on every side.
    pub(super) fn inset(self, by: i32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }
}

pub(super) fn dot(buf: &mut RgbBuffer, x: i32, y: i32, ink: Rgb) {
    if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
        buf.put_checked(x, y, ink);
    }
}

pub(super) fn fill(buf: &mut RgbBuffer, r: Rect, ink: Rgb) {
    let cut = |v: i32, to: u16| u16::try_from(v.clamp(0, i32::from(to))).unwrap_or(0);
    let (w, h) = (buf.width(), buf.height());
    for y in cut(r.y, h)..cut(r.bottom(), h) {
        for x in cut(r.x, w)..cut(r.right(), w) {
            buf.put(x, y, ink);
        }
    }
}

/// A ring `thick` wide just inside `r`.
pub(super) fn ring(buf: &mut RgbBuffer, r: Rect, thick: i32, ink: Rgb) {
    fill(buf, Rect { h: thick, ..r }, ink);
    let foot = Rect {
        y: r.bottom() - thick,
        h: thick,
        ..r
    };
    fill(buf, foot, ink);
    fill(buf, Rect { w: thick, ..r }, ink);
    let east = Rect {
        x: r.right() - thick,
        w: thick,
        ..r
    };
    fill(buf, east, ink);
}

/// `r` in `ink`, outlined.
pub(super) fn boxed(buf: &mut RgbBuffer, r: Rect, ink: Rgb) {
    fill(buf, r, LINE);
    fill(buf, r.inset(1), ink);
}

pub(super) fn stamp(buf: &mut RgbBuffer, art: &Frame, (x, y): (i32, i32)) {
    let row = usize::from(art.width()).max(1);
    for (dy, pixels) in (0..).zip(art.as_slice().chunks_exact(row)) {
        for (dx, pixel) in (0..).zip(pixels) {
            if let Some(ink) = pixel {
                dot(buf, x + dx, y + dy, *ink);
            }
        }
    }
}

/// The columns `text` takes.
pub(super) fn text_w(text: &str) -> i32 {
    i32::from(cells(text)) * GLYPH_W
}

pub(super) fn write(buf: &mut RgbBuffer, (x, y): (i32, i32), text: &str, ink: Rgb) {
    if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
        let at = (ArtPx(x), ArtPx(y));
        crate::cutaway::text::paint(Pen::UNIT, buf, at, (text, LARGE_ZOOM), ink);
    }
}

/// A frame `w` by `h` with each pixel `of` its column and row.
pub(super) fn drawn((w, h): (i32, i32), of: impl Fn(i32, i32) -> Pixel) -> Frame {
    let size = |v: i32| u16::try_from(v.max(0)).unwrap_or(0);
    let (w, h) = (size(w), size(h));
    let pixels = (0..i32::from(h))
        .flat_map(|y| (0..i32::from(w)).map(move |x| (x, y)))
        .map(|(x, y)| of(x, y))
        .collect();
    Frame::from_pixels(w, h, pixels)
}

/// `art` with a `line` round it, a pixel larger on every side.
pub(super) fn outlined(art: &Frame, line: Rgb) -> Frame {
    let (w, h) = (i32::from(art.width()), i32::from(art.height()));
    let at = |x: i32, y: i32| -> Pixel {
        let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
        art.get(x, y).copied().flatten()
    };
    let around = (-1..=h).flat_map(|y| (-1..=w).map(move |x| (x, y)));
    let edge: std::collections::HashSet<(i32, i32)> =
        crate::character::outline(around, |x, y| at(x, y).is_some()).collect();
    drawn((w + 2, h + 2), |x, y| {
        at(x - 1, y - 1).or_else(|| edge.contains(&(x - 1, y - 1)).then_some(line))
    })
}

/// `art` less its clear rows at the top and the foot.
pub(super) fn trimmed(art: &Frame) -> Frame {
    let row = usize::from(art.width()).max(1);
    let rows: Vec<&[Pixel]> = art.as_slice().chunks_exact(row).collect();
    let inked = |row: &&[Pixel]| row.iter().any(Option::is_some);
    let (Some(top), Some(foot)) = (rows.iter().position(inked), rows.iter().rposition(inked))
    else {
        return Frame::default();
    };
    let pixels = rows[top..=foot].concat();
    let h = u16::try_from(foot - top + 1).unwrap_or(0);
    Frame::from_pixels(art.width(), h, pixels)
}

/// `rgb` with `share` of its colour gone.
pub(super) fn greyed(rgb: Rgb, share: f32) -> Rgb {
    let level = u8::try_from((u16::from(rgb.r) + 2 * u16::from(rgb.g) + u16::from(rgb.b)) / 4)
        .unwrap_or(u8::MAX);
    let grey = Rgb {
        r: level,
        g: level,
        b: level,
    };
    rgb.mix(grey, share)
}
