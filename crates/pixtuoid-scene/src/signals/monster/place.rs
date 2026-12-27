//! Where a monster stands: a spot by its zone's desks that no desk in use, no
//! sitter, no badge and no zone's name shares, found from the room and who holds
//! which desk alone, so it keeps its place while those do.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};

use super::Boss;
use super::art::{BAR_SIZE, Growth};
use crate::display::compose::run_box;
use crate::display::pen::Pen;
use crate::display::{Badge, desk_span, zones};
use crate::layout::{
    Bounds, CHARACTER_SPRITE_H, CHARACTER_SPRITE_W, DESK_SURFACE_ROWS, Depth, FixtureKind, Point,
    Size,
};
use crate::signals::{DENSITY, View};

/// Where one stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    /// Its middle column, and the row past its feet.
    pub(super) foot: Point,
    /// It peeks out of the floor, for want of room to stand.
    pub(super) burrowed: bool,
    /// Its bar's top-left.
    pub(super) bar: Point,
}

/// How far from its zone one may stand, in units: from under the middle desks
/// to the corridor's foot.
const REACH: u16 = 30;
/// The rows of floor a standing one needs, and one in a burrow.
const TREAD: (u16, u16) = (2, 3);
/// Units of air between it and its bar.
const BAR_GAP: u16 = 1;
/// How far one's art is over the foot of its burrow, in art pixels.
pub(super) const LIFT: u16 = 2;
/// The most rows a hairstyle rises over its wearer's sprite.
const HAIR: u16 = 3;

/// What a unit away from its zone costs a spot, beside a unit of furniture
/// hidden.
const AWAY_COST: u32 = 6;
/// What hiding a free desk's seat costs: whoever takes it drives the monster off.
const SEAT_COST: u32 = 150;
/// What standing on the corridor costs, where everybody walks.
const CORRIDOR_COST: u32 = 200;

/// How many rooms' answers are kept: a building's floors.
const KEPT: usize = 8;

thread_local! {
    static FOUND: RefCell<Vec<(u64, Vec<Option<Place>>)>> = RefCell::default();
}

/// Each of `bosses`' place, `None` where the room has none.
pub(super) fn places(view: &View<'_>, pen: Pen, bosses: &[Boss<'_>]) -> Vec<Option<Place>> {
    let key = fingerprint(view, bosses);
    FOUND.with_borrow_mut(|found| {
        if let Some((_, places)) = found.iter().find(|(k, _)| *k == key) {
            return places.clone();
        }
        let mut room = Room::of(view, pen);
        let places: Vec<Option<Place>> = bosses.iter().map(|boss| room.take(view, boss)).collect();
        if found.len() == KEPT {
            found.remove(0);
        }
        found.push((key, places.clone()));
        places
    })
}

/// All [`Room::of`] and [`Room::take`] read.
fn fingerprint(view: &View<'_>, bosses: &[Boss<'_>]) -> u64 {
    let layout = view.office.layout;
    let mut h = crate::display::fingerprint_hasher();
    (layout.buf_w, layout.buf_h, layout.inner, layout.corridor).hash(&mut h);
    (&layout.home_desks, &layout.wall_pieces).hash(&mut h);
    for f in layout.fixtures() {
        f.visual.hash(&mut h);
    }
    for zone in &view.frame.zones {
        (&zone.project, zone.hue, &zone.pods).hash(&mut h);
    }
    for agent in &view.frame.agents {
        let desk = agent.desk.map(|d| d.index.0);
        (desk, agent.parent_id.is_none(), &*agent.label).hash(&mut h);
    }
    for boss in bosses {
        (&boss.zone.project, boss.growth).hash(&mut h);
    }
    h.finish()
}

/// A standing thing: its box, and the row it sorts on.
struct Thing {
    at: Bounds,
    row: u16,
}

struct Room {
    /// What it may never share a unit with.
    kept_clear: Vec<Bounds>,
    things: Vec<Thing>,
    free_seats: Vec<Bounds>,
}

/// Where its bar hangs, the likeliest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Over,
    Under,
    West,
    East,
}

/// How one shows itself.
#[derive(Clone, Copy)]
struct Form {
    growth: Growth,
    burrowed: bool,
    side: Side,
}

impl Form {
    fn tread(self) -> u16 {
        if self.burrowed { TREAD.1 } else { TREAD.0 }
    }

    /// Its body with its foot at `foot`, and its bar kept inside `inner`; `None`
    /// where the body leaves it.
    fn at(self, foot: Point, inner: Bounds) -> Option<(Bounds, Bounds)> {
        let units = |px: u16| px.div_ceil(DENSITY);
        let (w, h) = self.growth.size();
        let h = if self.burrowed {
            self.growth.out_of_burrow() + LIFT
        } else {
            h
        };
        let body = Bounds {
            x: foot.x.checked_sub(units(w) / 2)?,
            y: foot.y.checked_sub(units(h))?,
            width: units(w),
            height: units(h),
        };
        let (width, height) = (units(BAR_SIZE.0), units(BAR_SIZE.1));
        let last = inner.right().checked_sub(width)?;
        let middle = foot.x.saturating_sub(width / 2).clamp(inner.x, last);
        let (x, y) = match self.side {
            Side::Over => (middle, body.y.checked_sub(BAR_GAP + height)?),
            Side::Under => (middle, foot.y + BAR_GAP),
            Side::West => (
                body.x.checked_sub(BAR_GAP + width)?,
                foot.y.checked_sub(height)?,
            ),
            Side::East => (body.right() + BAR_GAP, foot.y.checked_sub(height)?),
        };
        let bar = Bounds {
            x,
            y,
            width,
            height,
        };
        let inside = |b: Bounds| {
            b.x >= inner.x && b.right() <= inner.right() && b.bottom() <= inner.bottom()
        };
        (inside(body) && inside(bar)).then_some((body, bar))
    }
}

/// Where whoever holds a desk sits, their hair included.
fn seat(desk: crate::layout::HomeDesk, inner: Bounds) -> Bounds {
    let at = crate::sim::seated_top_left(desk.at, CHARACTER_SPRITE_W, desk.facing, inner);
    Bounds {
        x: at.x,
        y: at.y.saturating_sub(HAIR),
        width: CHARACTER_SPRITE_W,
        height: CHARACTER_SPRITE_H + HAIR,
    }
}

impl Room {
    fn of(view: &View<'_>, pen: Pen) -> Self {
        let (frame, office) = (view.frame, view.office);
        let layout = office.layout;
        let held =
            |i: usize| (frame.agents.iter()).any(|a| a.desk.is_some_and(|desk| desk.index.0 == i));
        let mut kept_clear: Vec<Bounds> = (layout.wall_pieces.iter())
            .map(|piece| {
                let (at, Size { w, h }) = piece.visual();
                Bounds {
                    x: at.x,
                    y: at.y,
                    width: w,
                    height: h,
                }
            })
            .collect();
        // Another room is no project's.
        kept_clear.extend(layout.meeting_rooms.iter().map(|room| room.bounds));
        kept_clear.extend(layout.pantry.map(|pantry| pantry.bounds));
        let tabs = zones::large_names(&frame.zones, &frame.agents, layout, office.theme);
        kept_clear.extend(tabs.iter().map(|run| run_box(run, pen)));

        let namesakes = crate::nameplate::Namesakes::of(&frame.agents);
        for agent in &frame.agents {
            let Some(desk) = layout.home_desk_of(agent) else {
                continue;
            };
            let sitter = seat(desk, layout.inner);
            kept_clear.push(sitter);
            let art = crate::pack::Desk::facing(desk.facing);
            let ceiling = desk_span(office.pack, art, desk.at, office.scale).y0;
            // Bare-headed and in the tallest hair.
            for rise in [0, HAIR] {
                let top = Point {
                    x: sitter.x,
                    y: sitter.y + HAIR - rise,
                };
                let size = Size {
                    w: sitter.width,
                    h: sitter.height,
                };
                let anchor = crate::sim::anchors::badge_anchor(top, size, Some(ceiling));
                let badge = Badge::new(
                    (anchor, layout.text_area()),
                    agent,
                    &namesakes,
                    office.theme,
                )
                .enlarged(agent, office.theme);
                kept_clear.push(run_box(&badge.run(), pen));
            }
        }

        let mut things = Vec::new();
        for f in layout.fixtures() {
            let Depth::Sorted { row, .. } = f.depth else {
                continue;
            };
            match f.kind {
                // Flat on the floor.
                FixtureKind::MeetingRug { .. } | FixtureKind::LoungeRug => {}
                FixtureKind::DeskChair(i) if held(i.0) => kept_clear.push(f.visual),
                // One before it may hide its legs, never what is on it.
                FixtureKind::Desk(i) if held(i.0) => {
                    kept_clear.push(Bounds {
                        height: DESK_SURFACE_ROWS,
                        ..f.visual
                    });
                    things.push(Thing { at: f.visual, row });
                }
                FixtureKind::Door => kept_clear.push(f.visual),
                _ => things.push(Thing { at: f.visual, row }),
            }
        }
        let free_seats = (layout.home_desks.iter().enumerate())
            .filter(|&(i, _)| !held(i))
            .map(|(_, &desk)| seat(desk, layout.inner))
            .collect();
        Self {
            kept_clear,
            things,
            free_seats,
        }
    }

    /// The best place left for `boss`, which is its own from here on. A place it
    /// could grow up in comes first, so it grows where it is.
    fn take(&mut self, view: &View<'_>, boss: &Boss<'_>) -> Option<Place> {
        let layout = view.office.layout;
        let zone: Vec<Bounds> =
            zones::coverings(std::slice::from_ref(boss.zone), &view.frame.agents, layout)
                .into_iter()
                .map(|(at, _)| at)
                .collect();
        let forms = [false, true].into_iter().flat_map(|burrowed| {
            [Side::Over, Side::Under, Side::West, Side::East].map(|side| Form {
                growth: boss.growth,
                burrowed,
                side,
            })
        });
        let (form, foot) = forms
            .flat_map(|form| [(form, true), (form, false)])
            .find_map(|(form, grows)| Some((form, self.best(view, &zone, (form, grows))?)))?;
        let (body, bar) = form.at(foot, layout.inner)?;
        self.kept_clear.extend([body, bar]);
        Some(Place {
            foot,
            burrowed: form.burrowed,
            bar: Point { x: bar.x, y: bar.y },
        })
    }

    /// The cheapest foot for `form`, where the largest fits too if it `grows`.
    fn best(&self, view: &View<'_>, zone: &[Bounds], (form, grows): (Form, bool)) -> Option<Point> {
        let inner = view.office.layout.inner;
        let grown = Form {
            growth: Growth::Large,
            ..form
        };
        (inner.y..=inner.bottom())
            .flat_map(|y| (inner.x..inner.right()).map(move |x| Point { x, y }))
            .filter_map(|foot| {
                let cost = self.cost(view, zone, form, foot)?;
                // The grown one's own cost, so it stays the cheapest place as it grows.
                let cost = if grows {
                    self.cost(view, zone, grown, foot)?
                } else {
                    cost
                };
                Some((cost, foot))
            })
            .min_by_key(|&(cost, _)| cost)
            .map(|(_, foot)| foot)
    }

    /// What showing `form` at `foot` costs; `None` where it can't.
    fn cost(&self, view: &View<'_>, zone: &[Bounds], form: Form, foot: Point) -> Option<u32> {
        let layout = view.office.layout;
        let away = zone.iter().map(|part| distance(foot, *part)).min()?;
        if away > REACH {
            return None;
        }
        let (body, bar) = form.at(foot, layout.inner)?;
        let tread = Bounds {
            y: foot.y - form.tread(),
            height: form.tread(),
            ..body
        };
        let meets = |at: Bounds| at.overlaps(body) || at.overlaps(bar);
        // No route turns on the corridor's last rows, floor as they are.
        let open = |p: Point| layout.is_walkable(p.x, p.y) || layout.corridor.contains(p);
        let floor = || {
            (tread.y..tread.bottom())
                .all(|y| (tread.x..tread.right()).all(|x| open(Point { x, y })))
        };
        if bar.y.min(body.y) < layout.wall_band_h()
            || self.kept_clear.iter().any(|kept| meets(*kept))
            || !floor()
        {
            return None;
        }
        let mut cost = u32::from(away) * AWAY_COST;
        for thing in self.things.iter().filter(|thing| meets(thing.at)) {
            // Behind that, it would be hidden itself.
            if thing.row >= foot.y || thing.at.overlaps(tread) {
                return None;
            }
            cost += shared(thing.at, body) + shared(thing.at, bar);
        }
        for _ in self.free_seats.iter().filter(|seat| meets(**seat)) {
            cost += SEAT_COST;
        }
        if layout.corridor.overlaps(tread) {
            cost += CORRIDOR_COST;
        }
        Some(cost)
    }
}

/// Steps from `p` to the nearest unit of `b`.
fn distance(p: Point, b: Bounds) -> u16 {
    let off = |v: u16, from: u16, to: u16| from.saturating_sub(v) + v.saturating_sub(to);
    off(p.x, b.x, b.right()) + off(p.y, b.y, b.bottom())
}

/// The units `a` and `b` share.
fn shared(a: Bounds, b: Bounds) -> u32 {
    let along =
        |a0: u16, a1: u16, b0: u16, b1: u16| u32::from(a1.min(b1).saturating_sub(a0.max(b0)));
    along(a.x, a.right(), b.x, b.right()) * along(a.y, a.bottom(), b.y, b.bottom())
}
