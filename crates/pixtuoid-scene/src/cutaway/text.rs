//! Text painted on the art grid, one glyph pixel per art pixel, never
//! anti-aliased: the [`face`](crate::display::face)'s glyphs in the cells
//! [`display::text`](crate::display::text) lays them out by, and a symbol as
//! its icon ([`paint_icon`]). [`grid`](super::grid) paints screen text in them
//! too.

use crate::sprite::{Rgb, RgbBuffer};

use crate::display::face::{LEFTMOST_PIXEL, Rows, glyph, large_icon, large_letter};
use crate::display::pen::{ArtPx, ArtRect, Pen};
use crate::display::text::{ACCENT_ROWS, CAP_H, cells, clusters, columns};

/// What `cluster`'s `n` cells show, each glyph with the cells it takes. When
/// its characters' own cells add up to `n`, each draws in its own: a letter
/// under a combining accent, or a letter and a halfwidth sound mark. Otherwise,
/// as with a VS16 heart or a ZWJ sequence, it is one box `n` cells wide.
pub(crate) fn glyphs(cluster: &str, n: u16) -> impl Iterator<Item = (Rows, u16)> + '_ {
    let own = |c: char| cells(c.encode_utf8(&mut [0; 4]));
    let fits = cluster.chars().map(own).sum::<u16>() == n;
    let each = cluster
        .chars()
        .filter(move |_| fits)
        .map(move |c| (c, own(c)))
        .filter(|&(_, k)| k > 0)
        .map(move |(c, k)| (glyph(c).unwrap_or_else(|| tofu(k)), k));
    each.chain((!fits).then(|| (tofu(n), n)))
}

/// What a character neither font draws is: a solid box `n` cells wide and a
/// capital high, so a run never collapses.
fn tofu(n: u16) -> Rows {
    let ink = !u8::MAX
        .checked_shr(u32::from(columns(n).0.saturating_sub(1)))
        .unwrap_or(0);
    let mut rows = Rows::default();
    let capitals = rows.iter_mut().skip(usize::from(ACCENT_ROWS));
    for row in capitals.take(usize::from(CAP_H)) {
        *row = ink;
    }
    rows
}

/// Paint `text` in `ink` from its top-left `(x, y)`, clipped to the buffer.
pub(crate) fn paint(
    pen: Pen,
    buf: &mut RgbBuffer,
    (x, y): (ArtPx, ArtPx),
    (text, zoom): (&str, u16),
    ink: Rgb,
) {
    let mut left = x.0;
    let drawn = clusters(text).flat_map(|(cluster, n)| {
        let mut chars = cluster.chars();
        let lone = chars.next().filter(|_| chars.next().is_none());
        let large = lone
            .filter(|_| zoom == crate::badge::LARGE_ZOOM)
            .and_then(large_letter);
        glyphs(cluster, n).map(move |(rows, n)| (large, rows, n))
    });
    for (large, rows, n) in drawn {
        let (rows, side) = match &large {
            Some(rows) => (&rows[..], 1),
            None => (&rows[..], zoom),
        };
        paint_rows(pen, buf, (ArtPx(left), y), (rows, side), ink);
        left = left.saturating_add(columns(n).0 * zoom);
    }
}

/// The rows of ink `rows` from `(x, y)`, each pixel `side` art pixels a side.
fn paint_rows(
    pen: Pen,
    buf: &mut RgbBuffer,
    (x, y): (ArtPx, ArtPx),
    (rows, side): (&[u8], u16),
    ink: Rgb,
) {
    for (dy, bits) in (0u16..).zip(rows) {
        for dx in (0..u8::BITS as u16).filter(|dx| bits & (LEFTMOST_PIXEL >> dx) != 0) {
            let at = ArtRect {
                x: ArtPx(x.0.saturating_add(dx * side)),
                y: ArtPx(y.0.saturating_add(dy * side)),
                w: ArtPx(side),
                h: ArtPx(side),
            };
            pen.fill(buf, at, ink);
        }
    }
}

/// `icon`'s art from `pack` in the cell whose top-left is `(x, y)`, its
/// [`ICON_INK_KEY`](crate::pack::ICON_INK_KEY) pixels in `ink`.
pub(crate) fn paint_icon(
    pen: Pen,
    buf: &mut RgbBuffer,
    (x, y): (ArtPx, ArtPx),
    (pack, icon, zoom): (&crate::pack::OfficeArt, crate::display::Icon, u16),
    ink: Rgb,
) {
    if let Some(rows) = large_icon(icon).filter(|_| zoom == crate::badge::LARGE_ZOOM) {
        paint_rows(pen, buf, (x, y), (&rows, 1), ink);
        return;
    }
    let frame = pack
        .icon(icon)
        .recolorable_at(0)
        .recolored(&[(crate::pack::ICON_INK_KEY, Some(ink))]);
    for dy in 0..frame.height() {
        for dx in 0..frame.width() {
            if let Some(&Some(rgb)) = frame.get(dx, dy) {
                let at = ArtRect {
                    x: ArtPx(x.0.saturating_add(dx * zoom)),
                    y: ArtPx(y.0.saturating_add(dy * zoom)),
                    w: ArtPx(zoom),
                    h: ArtPx(zoom),
                };
                pen.fill(buf, at, rgb);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::display::face::{RULE_COL, RULE_ROW, ruled};
    use crate::display::pen::test_density;
    use crate::display::text::{ADVANCE, LINE_H, advance, width};

    /// Lines join their neighbours: a rule runs through every column of its
    /// cell, a stem down every row, so a frame drawn of them is unbroken.
    #[test]
    fn box_drawing_lines_join_across_cells() {
        let across = ink("\u{2500}\u{2500}");
        for x in 0..columns(2).0 {
            assert!(across.contains(&(x, RULE_ROW)), "a gap at {x}");
        }
        let down = ink("\u{2502}");
        for y in 0..LINE_H {
            assert!(down.contains(&(RULE_COL, y)), "a gap at {y}");
        }
        let corner = ink("\u{2514}");
        assert!(corner.contains(&(RULE_COL, 0)) && corner.contains(&(ADVANCE - 1, RULE_ROW)));
        assert!(
            !corner.contains(&(0, RULE_ROW)),
            "a └ reaches no further left"
        );
    }

    /// No glyph inks past the width a run is measured by: a rule that joins
    /// its neighbour reaches its cell's gap, and the width counts it.
    #[test]
    fn no_glyph_inks_past_its_width() {
        for c in '\u{2500}'..='\u{259f}' {
            let filled = crate::display::text::fills_cell(c);
            assert_eq!(
                filled,
                ruled(c).is_some(),
                "{c:?}: measured as filling its cell"
            );
        }
        let ruled_chars = ('\u{2500}'..='\u{259f}').filter(|&c| ruled(c).is_some());
        let by_hand = "\u{2018}\u{201c}\u{2014}\u{2022}\u{2026}\u{3a3}\u{d8}\u{e6}\u{f8}".chars();
        for c in ruled_chars.chain(['I', '\u{25cf}']).chain(by_hand) {
            let text = c.to_string();
            let reach = ink(&text).iter().map(|&(x, _)| x + 1).max().unwrap_or(0);
            assert!(reach <= width(&text).0, "{c:?} inks to {reach}");
        }
        assert_eq!(
            width("\u{2500}\u{2500}"),
            columns(2),
            "a rule ends at its cell's edge"
        );
    }

    /// Block elements fill their share of the whole cell: a full block every
    /// pixel, the eighths one row more each from the bottom up.
    #[test]
    fn block_elements_fill_their_share_of_the_cell() {
        let all: std::collections::BTreeSet<(u16, u16)> = (0..ADVANCE)
            .flat_map(|x| (0..LINE_H).map(move |y| (x, y)))
            .collect();
        assert_eq!(ink("\u{2588}"), all);
        for (eighths, c) in (1..=8u16).zip('\u{2581}'..='\u{2588}') {
            let rows: std::collections::BTreeSet<u16> = ink(c.encode_utf8(&mut [0; 4]))
                .into_iter()
                .map(|(_, y)| y)
                .collect();
            assert_eq!(rows, (LINE_H - eighths..LINE_H).collect(), "{c:?}");
        }
        assert_eq!(ink("\u{2580}").len() + ink("\u{2584}").len(), all.len());
        assert_eq!(ink("\u{258c}").len() + ink("\u{2590}").len(), all.len());
    }

    /// One glyph pixel is one art pixel, whatever the scale: `k` buffer
    /// pixels square, all ink.
    #[test]
    fn a_glyph_pixel_is_one_art_pixel() {
        let bg = Rgb { r: 0, g: 0, b: 0 };
        let fg = Rgb { r: 9, g: 9, b: 9 };
        let unit = ink("H");
        for (s, d) in [(4u16, 4u16), (8, 4)] {
            let pen = Pen::new(
                crate::render_scale::RenderScale::new(s).expect("s"),
                test_density(d),
            )
            .expect("d divides s");
            let k = s / d;
            let side = 1 + LINE_H;
            let mut buf = RgbBuffer::filled(side * k, side * k, bg);
            paint(pen, &mut buf, (ArtPx(1), ArtPx(1)), ("H", 1), fg);
            for y in 0..side * k {
                for x in 0..side * k {
                    let art = (x / k).checked_sub(1).zip((y / k).checked_sub(1));
                    let want = if art.is_some_and(|p| unit.contains(&p)) {
                        fg
                    } else {
                        bg
                    };
                    assert_eq!(buf.get(x, y), want, "scale {s} at ({x}, {y})");
                }
            }
        }
    }

    /// Where `text` painted from the origin leaves ink, as `(x, y)` art pixels.
    fn ink(text: &str) -> std::collections::BTreeSet<(u16, u16)> {
        let (bg, fg) = (Rgb { r: 0, g: 0, b: 0 }, Rgb { r: 9, g: 9, b: 9 });
        let w = advance(text).0.max(1);
        let mut buf = RgbBuffer::filled(w, LINE_H, bg);
        paint(Pen::UNIT, &mut buf, (ArtPx(0), ArtPx(0)), (text, 1), fg);
        (0..w)
            .flat_map(|x| (0..LINE_H).map(move |y| (x, y)))
            .filter(|&(x, y)| buf.get(x, y) == fg)
            .collect()
    }

    /// Project names in CJK and accented Latin draw real glyphs,
    /// each as wide as its [`cells`](crate::display::text::cells).
    #[cfg(feature = "pixel-font")]
    #[test]
    fn names_beyond_ascii_draw_glyphs_as_wide_as_their_cells() {
        for (name, n) in [
            ("日本語", 6),
            ("项目", 4),
            ("café-api", 8),
            ("ñandú", 5),
            ("한글", 4),
        ] {
            assert_eq!(cells(name), n, "{name}");
            for c in name.chars() {
                assert!(glyph(c).is_some(), "{c:?} of {name} is tofu");
            }
        }
        let wide = ink("日");
        assert!(
            wide.iter()
                .any(|&(x, _)| x >= crate::display::text::ADVANCE),
            "a CJK glyph spans its second cell: {wide:?}"
        );
        assert_eq!(advance("日I"), columns(3));
        let after = ink("日I");
        let top = ink("I").iter().map(|&(_, y)| y).min().expect("an I draws");
        assert!(
            after.contains(&(columns(2).0, top)),
            "the I's top bar opens its third cell"
        );
    }

    /// A grapheme cluster paints inside the cells it takes, and the run after
    /// it starts there: a VS16 heart and a ZWJ sequence each take two.
    #[test]
    fn a_cluster_paints_inside_its_own_cells() {
        for cluster in ["\u{2764}\u{fe0f}", "\u{1f469}\u{200d}\u{1f4bb}"] {
            assert_eq!(cells(cluster), 2, "{cluster:?}");
            let alone = ink(cluster);
            assert!(
                !alone.is_empty() && alone.iter().all(|&(x, _)| x < columns(2).0),
                "{cluster:?} inks {alone:?}"
            );
            let after: std::collections::BTreeSet<_> = ink(&format!("{cluster}I"))
                .into_iter()
                .filter(|&(x, _)| x >= columns(2).0)
                .map(|(x, y)| (x - columns(2).0, y))
                .collect();
            assert_eq!(after, ink("I"), "{cluster:?}: the I opens the third cell");
        }
    }

    /// A halfwidth sound mark takes a cell of its own
    /// (`display::text::HALFWIDTH_SOUND_MARKS`), so `ｶﾞ` draws the `ｶ` in its first
    /// cell and the mark in its second, as each draws alone.
    #[test]
    fn a_halfwidth_sound_mark_draws_in_its_own_cell() {
        for (base, mark) in [('\u{ff76}', '\u{ff9e}'), ('\u{ff8a}', '\u{ff9f}')] {
            let cluster = format!("{base}{mark}");
            assert_eq!(cells(&cluster), 2, "{cluster:?}");
            let want: std::collections::BTreeSet<_> = ink(&base.to_string())
                .into_iter()
                .chain(
                    ink(&mark.to_string())
                        .into_iter()
                        .map(|(x, y)| (x + columns(1).0, y)),
                )
                .collect();
            assert_eq!(ink(&cluster), want, "{cluster:?}");
        }
    }

    /// A character the face lacks is a solid box,
    /// capital-high and its cells wide, so a run never collapses.
    #[test]
    fn a_character_no_font_draws_is_a_box_its_cells_wide() {
        // Thai, and CJK Extension A: not in Fusion Pixel's subset.
        for (c, n) in [('\u{0e01}', 1), ('\u{3400}', 2)] {
            assert_eq!(glyph(c), None, "{c:?}");
            assert_eq!(cells(c.encode_utf8(&mut [0; 4])), n, "{c:?}");
            let text = c.to_string();
            let want: std::collections::BTreeSet<_> = (0..width(&text).0)
                .flat_map(|x| (ACCENT_ROWS..ACCENT_ROWS + CAP_H).map(move |y| (x, y)))
                .collect();
            assert_eq!(ink(&text), want, "{c:?}");
        }
    }

    /// A repaint keeps to a line's rectangle, so ink past it would be left out.
    #[test]
    fn a_large_line_keeps_its_last_letter_inside_its_rectangle() {
        let (paper, ink) = (Rgb::from_u32(0), Rgb::from_u32(0xff_ffff));
        let zoom = crate::badge::LARGE_ZOOM;
        for text in ["ago", "progetto", "Finish", "m", "W"] {
            let mut buf = RgbBuffer::filled(200, 20, paper);
            paint(Pen::UNIT, &mut buf, (ArtPx(0), ArtPx(0)), (text, zoom), ink);
            let last = (0..200u16).rfind(|&x| (0..20).any(|y| buf.get(x, y) == ink));
            let wide = crate::display::compose::inked(text, zoom);
            assert!(last.is_some_and(|x| x < wide), "{text}: {last:?} of {wide}");
        }
    }
}
