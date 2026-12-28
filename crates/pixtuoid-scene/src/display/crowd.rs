//! Room for the names and words of people who stand together: a visitor by a
//! desk, or a meeting round its table, stands closer than two badges are wide.
//! Each of theirs moves to the nearest place that covers no name, face or sign,
//! a speaker's words and name as one, with a tail toward whoever speaks. At
//! desks close enough for two large badges to meet, they stand side by side.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::compose::{Office, run_box, run_rect};
use super::pen::{ArtRect, Pen};
use super::text::{Badge, LABEL_GAP, TextRun};
use super::{Layer, PieceKind, Span};
use crate::layout::{Bounds, CELL_ROWS, CHARACTER_SPRITE_H, CHARACTER_SPRITE_W, Point};
use crate::look::WorldText;
use crate::pose::Pose;
use crate::signals::{DENSITY, Stamp};
use crate::sim::SimFrame;
use crate::sprite::{Frame, Rgb};

/// How far a plate may move, and in what steps, in units: from over a head to
/// under the feet, and a long line's width aside.
const REACH_X: i32 = 32;
const STEP_X: usize = 4;
const REACH_UP: i32 = 20;
const REACH_DOWN: i32 = 36;
const STEP_Y: usize = 2;
/// What a unit between a plate and its figure costs against a unit off its
/// middle.
const APART: i64 = 3;
/// What hanging under somebody's feet costs: a name is looked for by the head.
const UNDER: i64 = 24;
/// The rows of a figure, from its hair down, that read as its face.
const FACE_H: u16 = CHARACTER_SPRITE_H - 1;
/// The rows its hair may rise over its sprite.
const HAIR_H: u16 = 2;
/// A tail's width where it leaves its plate, and its length, in art pixels.
const TAIL_BASE: u16 = 12;
const TAIL_LEN: u16 = 8;
/// The side of its steps: a large glyph's pixel.
const TAIL_STEP: u16 = crate::badge::LARGE_ZOOM;
/// The units a tail takes, kept free beside and under a figure who may speak.
const TAIL_UNITS: u16 = TAIL_LEN.div_ceil(DENSITY);
/// The furthest off, in art pixels, a tail still points at its figure and at
/// nobody else.
const TAIL_REACH: i32 = 24;

/// What the gathered say, set clear.
#[derive(Default)]
pub(super) struct Said {
    pub(super) lines: Vec<TextRun>,
    pub(super) tails: Vec<(Span, PieceKind)>,
}

/// Move the `badges` of `frame`'s gathered clear, one a character in order, and
/// set what they say with them.
pub(super) fn part(
    frame: &SimFrame,
    office: Office<'_>,
    text: WorldText,
    badges: &mut [Badge],
) -> Said {
    let mut said = Said::default();
    let pen = Pen::for_pack(office.scale, office.pack);
    if text == WorldText::BakedLarge {
        line_up(frame, Crowd::of(office, text), pen, badges);
    }
    if frame.gathered.is_empty() {
        return said;
    }
    let mut crowd = Crowd::of(office, text);
    if text == WorldText::BakedLarge {
        let names =
            super::zones::large_names(&frame.zones, &frame.agents, office.layout, office.theme);
        crowd
            .taken
            .extend(names.iter().map(|run| run_box(run, pen)));
    }
    let mut speakers = Vec::new();
    let mut listeners = Vec::new();
    for (c, badge) in frame.characters.iter().zip(badges) {
        // Walkers pass; making way for them would set everybody's name moving.
        let pose = frame.poses.get(&badge.agent).copied().flatten();
        if matches!(pose, Some(Pose::Walking { .. } | Pose::Held { .. })) {
            continue;
        }
        // Measured without the breath, or a name would hop with it.
        let breath = c.label_anchor.y.saturating_sub(c.top_left.y);
        let top = (c.top_left.y + breath).saturating_sub(HAIR_H);
        let gathered = frame.gathered.contains(&badge.agent);
        let figure = if gathered {
            Bounds {
                x: c.top_left.x.saturating_sub(TAIL_UNITS),
                y: top,
                width: CHARACTER_SPRITE_W + 2 * TAIL_UNITS,
                height: HAIR_H + CHARACTER_SPRITE_H + TAIL_UNITS,
            }
        } else {
            Bounds {
                x: c.top_left.x,
                y: top,
                width: CHARACTER_SPRITE_W,
                height: FACE_H,
            }
        };
        crowd.taken.push(figure);
        let mut still = badge.clone();
        still.at.y += breath;
        let plate = run_box(&still.run(), pen);
        if !gathered {
            crowd.taken.push(plate);
            continue;
        }
        let bubble = (frame.chitchat_bubbles.iter()).find(|b| b.speaker == badge.agent);
        let lines: Vec<TextRun> = bubble
            .map(|bubble| TextRun::bubble(bubble, &still, office.theme).collect())
            .unwrap_or_default();
        if lines.is_empty() {
            listeners.push((badge, plate, breath, figure));
        } else {
            speakers.push((badge, plate, breath, lines, figure));
        }
    }
    // The widest first: what a name leaves is seldom room for words.
    for (badge, plate, breath, mut lines, figure) in speakers {
        let (covered, block) = crowd.nearest(block(plate, &lines, pen), figure);
        // Words may go unread; a name, a face or a sign they hide may not.
        if covered > 0 {
            listeners.push((badge, plate, breath, figure));
            continue;
        }
        crowd.taken.push(block);
        badge.at = hung_from(block);
        let step = badge.zoom * CELL_ROWS;
        for (up, line) in (0..).zip(lines.iter_mut().rev()) {
            line.at = Point {
                x: badge.at.x,
                y: badge.at.y.saturating_sub(plate.height + step * up),
            };
        }
        if let (Some(top), Some(plate)) = (lines.first(), badge_ground(badge)) {
            let ends = (run_rect(top, pen), run_rect(&badge.run(), pen));
            said.tails.extend(tail(ends, figure, plate));
        }
        said.lines.append(&mut lines);
    }
    for (badge, plate, breath, figure) in listeners {
        let (_, clear) = crowd.nearest(plate, figure);
        crowd.taken.push(clear);
        if clear != plate {
            badge.at = hung_from(clear);
            badge.at.y = badge.at.y.saturating_sub(breath);
        }
    }
    said
}

/// The box of `c`'s face, without its breath, or a name would hop with it.
fn face(c: &crate::sim::CharacterPlacement) -> Bounds {
    Bounds {
        x: c.top_left.x,
        y: (c.top_left.y + breath(c)).saturating_sub(HAIR_H),
        width: CHARACTER_SPRITE_W,
        height: FACE_H,
    }
}

fn breath(c: &crate::sim::CharacterPlacement) -> u16 {
    c.label_anchor.y.saturating_sub(c.top_left.y)
}

/// Set the `badges` of each row of desks side by side where they would cover one
/// another, each still over its own head; one there is no room for hangs
/// wherever it covers nothing.
fn line_up(frame: &SimFrame, mut crowd: Crowd, pen: Pen, badges: &mut [Badge]) {
    let mut rows: BTreeMap<u16, Vec<(Bounds, Bounds, &mut Badge)>> = BTreeMap::new();
    for (c, badge) in frame.characters.iter().zip(badges) {
        let pose = frame.poses.get(&badge.agent).copied().flatten();
        if matches!(pose, Some(Pose::Walking { .. } | Pose::Held { .. })) {
            continue;
        }
        let Some(desk) = c
            .seat_desk
            .filter(|_| !frame.gathered.contains(&badge.agent))
        else {
            crowd.taken.push(face(c));
            continue;
        };
        let mut still = badge.clone();
        still.at.y += breath(c);
        let plate = run_box(&still.run(), pen);
        rows.entry(desk.at.y)
            .or_default()
            .push((plate, face(c), badge));
    }
    let mut left = Vec::new();
    for mut row in rows.into_values() {
        row.sort_by_key(|(plate, ..)| plate.x + plate.width / 2);
        while !row.is_empty() {
            let plates: Vec<Bounds> = row.iter().map(|(plate, ..)| *plate).collect();
            let without = |i: usize| {
                let mut rest = plates.clone();
                rest.remove(i);
                strain(&rest, crowd.within)
            };
            if strain(&plates, crowd.within) == 0 {
                break;
            }
            let least = (0..plates.len()).min_by_key(|&i| without(i));
            left.extend(least.map(|i| row.remove(i)));
        }
        let plates: Vec<Bounds> = row.iter().map(|(plate, ..)| *plate).collect();
        for ((plate, figure, badge), x) in row.into_iter().zip(beside(&plates, crowd.within)) {
            let to = Bounds { x, ..plate };
            if crowd.covered(to) > 0 {
                left.push((plate, figure, badge));
                continue;
            }
            crowd.taken.extend([to, figure]);
            shift(badge, plate, to);
        }
    }
    crowd
        .taken
        .extend(left.iter().map(|(_, figure, _)| *figure));
    for (plate, figure, badge) in left {
        let (_, to) = crowd.nearest(plate, figure);
        crowd.taken.push(to);
        shift(badge, plate, to);
    }
}

/// Move `badge` as its plate moves `from` one place `to` another.
fn shift(badge: &mut Badge, from: Bounds, to: Bounds) {
    badge.at.x = (badge.at.x + to.x).saturating_sub(from.x);
    badge.at.y = (badge.at.y + to.y).saturating_sub(from.y);
}

/// The columns `plates`, from west to east, take side by side: each where it
/// hangs, or where they would meet, off it by as much as its neighbours.
fn beside(plates: &[Bounds], within: Bounds) -> Vec<u16> {
    /// Plates that touch: how many, their widths, and the sum of where each
    /// would have the first start.
    struct Run {
        plates: usize,
        width: i32,
        wishes: i32,
    }
    let (west, east) = (i32::from(within.x), i32::from(within.right()));
    let start = |run: &Run| {
        let mean = run.wishes / i32::try_from(run.plates).unwrap_or(1);
        mean.min(east - run.width).max(west)
    };
    let mut runs: Vec<Run> = Vec::new();
    for plate in plates {
        let mut run = Run {
            plates: 1,
            width: i32::from(plate.width),
            wishes: i32::from(plate.x),
        };
        while let Some(last) = runs.pop_if(|last| start(last) + last.width > start(&run)) {
            let shifted = last.width * i32::try_from(run.plates).unwrap_or(1);
            run = Run {
                plates: last.plates + run.plates,
                width: last.width + run.width,
                wishes: last.wishes + run.wishes - shifted,
            };
        }
        runs.push(run);
    }
    let mut widths = plates.iter().map(|plate| plate.width);
    (runs.iter())
        .flat_map(|run| {
            let mut x = u16::try_from(start(run)).unwrap_or(0);
            let own: Vec<u16> = widths.by_ref().take(run.plates).collect();
            own.into_iter().map(move |width| {
                let at = x;
                x += width;
                at
            })
        })
        .collect()
}

/// How far, in units, `plates` set [`beside`] each other are from all hanging
/// over their own heads inside `within`.
fn strain(plates: &[Bounds], within: Bounds) -> u32 {
    let widths: u32 = plates.iter().map(|plate| u32::from(plate.width)).sum();
    let over = widths.saturating_sub(u32::from(within.width));
    let off = (plates.iter().zip(beside(plates, within)))
        .map(|(plate, x)| {
            let half_head = CHARACTER_SPRITE_W / 2;
            let slack = (plate.width / 2).saturating_sub(half_head);
            u32::from(x.abs_diff(plate.x).saturating_sub(slack))
        })
        .max();
    over * u32::from(within.width) + off.unwrap_or(0)
}

/// `badge`'s plate, where it is a large one: a tail is drawn on its grid.
fn badge_ground(badge: &Badge) -> Option<Rgb> {
    (badge.zoom == crate::badge::LARGE_ZOOM).then_some(badge.plate)
}

/// What `lines` over the name on `plate` take together.
fn block(plate: Bounds, lines: &[TextRun], pen: Pen) -> Bounds {
    let boxes = || lines.iter().map(|run| run_box(run, pen));
    let width = boxes().map(|b| b.width).max().unwrap_or(0).max(plate.width);
    let line_h = boxes().map(|b| b.height).max().unwrap_or(0);
    let steps = lines.iter().skip(1).map(|run| run.zoom * CELL_ROWS);
    let words_h = line_h + steps.sum::<u16>();
    Bounds {
        x: (plate.x + plate.width / 2).saturating_sub(width / 2),
        y: plate.y.saturating_sub(words_h),
        width,
        height: words_h + plate.height,
    }
}

/// The anchor an [`Align::Over`](super::Align::Over) run hangs from to stand
/// at the bottom of `plate`.
fn hung_from(plate: Bounds) -> Point {
    Point {
        x: plate.x + plate.width / 2,
        y: plate.bottom() + LABEL_GAP,
    }
}

/// The tail from the words `top` and the name `bottom` under them to `figure`,
/// in `ink`; none where it would end short of them, by somebody else.
fn tail((top, bottom): (ArtRect, ArtRect), figure: Bounds, ink: Rgb) -> Option<(Span, PieceKind)> {
    let art = |units: u16| i32::from(units * DENSITY);
    let (base, len) = (i32::from(TAIL_BASE), i32::from(TAIL_LEN));
    let near = |gap: i32| (0..=TAIL_REACH).contains(&gap);
    // Where on a plate's side a tail toward `middle` leaves it.
    let along = |middle: i32, start: u16, size: u16| {
        let (start, wish) = (i32::from(start), middle - base / 2);
        let at = wish.clamp(start, (start + i32::from(size) - base).max(start));
        near((at - wish).abs()).then_some(at)
    };
    let (words_y, name_y) = (i32::from(top.y.0), i32::from(bottom.y.0 + bottom.h.0));
    let (left, right) = (i32::from(top.x.0), i32::from(top.x.0 + top.w.0));
    let across = art(figure.x) + art(figure.width) / 2;
    let (toward, at) = if near(art(figure.y) - name_y) {
        (
            Toward::Down,
            (along(across, bottom.x.0, bottom.w.0)?, name_y),
        )
    } else if near(words_y - art(figure.bottom())) {
        (
            Toward::Up,
            (along(across, top.x.0, top.w.0)?, words_y - len),
        )
    } else {
        let level = along(art(figure.y) + art(FACE_H) / 2, top.y.0, top.h.0)?;
        if near(left - art(figure.right())) {
            (Toward::Left, (left - len, level))
        } else if near(art(figure.x) - right) {
            (Toward::Right, (right, level))
        } else {
            return None;
        }
    };
    Stamp::piece(&tail_art(toward, ink), at, (u16::MAX, Layer::Over), true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toward {
    Up,
    Down,
    Left,
    Right,
}

/// A stepped triangle that narrows `toward` its tip.
fn tail_art(toward: Toward, ink: Rgb) -> Arc<Frame> {
    let upright = matches!(toward, Toward::Up | Toward::Down);
    let (w, h) = if upright {
        (TAIL_BASE, TAIL_LEN)
    } else {
        (TAIL_LEN, TAIL_BASE)
    };
    let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
    let pixels = pixels.map(|(x, y)| {
        let (across, out) = match toward {
            Toward::Down => (x, y),
            Toward::Up => (x, TAIL_LEN - 1 - y),
            Toward::Right => (y, x),
            Toward::Left => (y, TAIL_LEN - 1 - x),
        };
        let inset =
            (out / TAIL_STEP * TAIL_STEP) * TAIL_BASE / (2 * TAIL_LEN) / TAIL_STEP * TAIL_STEP;
        (inset..TAIL_BASE - inset).contains(&across).then_some(ink)
    });
    Arc::new(Frame::from_pixels(w, h, pixels.collect()))
}

/// What stands in the way.
struct Crowd {
    taken: Vec<Bounds>,
    within: Bounds,
}

impl Crowd {
    /// The signs every floor hangs: the board, and the elevator's number.
    fn of(office: Office<'_>, text: WorldText) -> Self {
        let layout = office.layout;
        let (board, _) = layout.board_panel_for(text);
        let door = Bounds {
            x: layout.door.x,
            y: layout.door.y,
            width: crate::layout::ELEVATOR_W,
            height: crate::layout::ELEVATOR_H,
        };
        Self {
            taken: vec![board, door],
            within: Bounds {
                x: 0,
                y: 0,
                width: layout.buf_w,
                height: layout.buf_h,
            },
        }
    }

    /// How many units of what is taken `to` covers.
    fn covered(&self, to: Bounds) -> i64 {
        (self.taken.iter())
            .map(|&t| {
                let w = to.right().min(t.right()).saturating_sub(to.x.max(t.x));
                let h = to.bottom().min(t.bottom()).saturating_sub(to.y.max(t.y));
                i64::from(w) * i64::from(h)
            })
            .sum()
    }

    /// The place for `plate` that covers least and, of those, is nearest its
    /// `figure`, with the units it covers; where it hangs if that is clear.
    fn nearest(&self, plate: Bounds, figure: Bounds) -> (i64, Bounds) {
        let within = self.within;
        let place = |dx: i32, dy: i32| {
            let x = u16::try_from(i32::from(plate.x) + dx).ok()?;
            let y = u16::try_from(i32::from(plate.y) + dy).ok()?;
            let to = Bounds { x, y, ..plate };
            (x >= within.x
                && y >= within.y
                && to.right() <= within.right()
                && to.bottom() <= within.bottom())
            .then_some(to)
        };
        let covered = |to: Bounds| self.covered(to);
        // From edge to edge.
        let away = |to: Bounds| {
            let gap = |a: (u16, u16), b: (u16, u16)| {
                (b.0.saturating_sub(a.1)).max(a.0.saturating_sub(b.1))
            };
            let apart = gap((to.x, to.right()), (figure.x, figure.right()))
                + gap((to.y, to.bottom()), (figure.y, figure.bottom()));
            let middle = |b: Bounds| i64::from(b.x) + i64::from(b.width) / 2;
            let under = if to.y >= figure.bottom() { UNDER } else { 0 };
            i64::from(apart) * APART + (middle(to) - middle(figure)).abs() + under
        };
        if place(0, 0).is_some_and(|to| covered(to) == 0) {
            return (0, plate);
        }
        (-REACH_UP..=REACH_DOWN)
            .step_by(STEP_Y)
            .flat_map(|dy| (-REACH_X..=REACH_X).step_by(STEP_X).map(move |dx| (dx, dy)))
            .filter_map(|(dx, dy)| {
                let to = place(dx, dy)?;
                Some((covered(to), to))
            })
            .min_by_key(|&(covered, to)| (covered, away(to)))
            .unwrap_or_else(|| (covered(plate), plate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crowd() -> Crowd {
        Crowd {
            taken: Vec::new(),
            within: Bounds {
                x: 0,
                y: 0,
                width: 160,
                height: 90,
            },
        }
    }

    const PLATE: Bounds = Bounds {
        x: 60,
        y: 30,
        width: 20,
        height: 5,
    };
    /// Whom [`PLATE`] hangs over.
    const FIGURE: Bounds = Bounds {
        x: 66,
        y: 37,
        width: 8,
        height: 12,
    };

    #[test]
    fn names_side_by_side_part_and_a_clear_one_stays() {
        let mut crowd = crowd();
        for _ in 0..3 {
            let (covered, at) = crowd.nearest(PLATE, FIGURE);
            assert_eq!(covered, 0, "{at:?} covers {:?}", crowd.taken);
            crowd.taken.push(at);
        }
        assert_eq!(crowd.taken[0], PLATE);
    }

    /// A sliver of a face covered is no price for a nearer place, and where all
    /// is covered the caller hears so.
    #[test]
    fn a_clear_place_further_off_beats_a_nearer_one_that_covers() {
        let mut crowd = crowd();
        let wall = |x: u16, width: u16| Bounds {
            x,
            y: 0,
            width,
            height: 90,
        };
        crowd.taken = vec![wall(0, 84), wall(104, 56)];
        let (covered, at) = crowd.nearest(PLATE, FIGURE);
        assert_eq!((covered, at.x), (0, 84));
        crowd.taken.push(wall(84, 20));
        assert!(crowd.nearest(PLATE, FIGURE).0 > 0);
    }

    #[test]
    fn words_by_the_edge_stay_on_the_screen() {
        let wide = Bounds {
            x: 140,
            width: 36,
            ..PLATE
        };
        assert!(crowd().nearest(wide, FIGURE).1.right() <= 160);
    }

    /// A tail that ends by somebody else says they speak.
    #[test]
    fn a_tail_reaches_its_figure_or_is_not_drawn() {
        use crate::display::pen::ArtPx;
        let ink = Rgb { r: 1, g: 2, b: 3 };
        let at = |x: u16, y: u16| {
            let plate = ArtRect {
                x: ArtPx(x * DENSITY),
                y: ArtPx(y * DENSITY),
                w: ArtPx(PLATE.width * DENSITY),
                h: ArtPx(PLATE.height * DENSITY),
            };
            tail((plate, plate), FIGURE, ink).map(|(span, _)| (span.x0, span.y0))
        };
        assert_eq!(at(60, 30), Some((68, 35)), "over the head");
        assert_eq!(at(60, 51), Some((68, 49)), "under the feet");
        assert_eq!(at(78, 40), Some((76, 41)), "beside it");
        assert_eq!(at(60, 10), None, "far over it");
        assert_eq!(at(100, 30), None, "far aside");
    }
}
