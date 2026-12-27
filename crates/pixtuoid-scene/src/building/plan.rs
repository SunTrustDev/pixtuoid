//! Where everything of the building stands: its storeys, the rooms on each and
//! who sits where, in the picture's pixels.

use std::collections::BTreeMap;
use std::sync::Arc;

use pixtuoid_core::{AgentId, AgentSlot, SceneState};

use super::ink::{GLYPH_W, Rect};
use crate::display::text::cells;
use crate::display::zone_hue;
use crate::nameplate::Nameplate;
use crate::sprite::Rgb;

/// The slab a storey stands on.
pub(super) const SLAB_H: i32 = 3;
/// The band across a room's top, a line of the large face with a row over and
/// under it.
pub(super) const BAND_H: i32 = 18;
/// What the roof carries: its sign, its cups and its mast.
pub(super) const ROOF_H: i32 = 46;
/// The server room, its ceiling slab included.
pub(super) const BASEMENT_H: i32 = 36;
/// The tallest a storey gets: past it a room is mostly wall.
const STOREY_MAX_H: i32 = 70;
/// The pillar on the west that carries the floors' numbers, `F10` the widest.
pub(super) const PILLAR_W: i32 = 30;
/// The elevator shaft on the east, its walls included.
pub(super) const SHAFT_W: i32 = 32;
/// The sky kept on either side, where a monster hangs.
const OPEN_AIR_W: i32 = 48;
/// The narrowest the rooms' span gets: the roof sign needs it.
const SPAN_MIN: i32 = 288;
/// The steps the rooms' span grows in, so the building doesn't change its width
/// with every agent.
const SPAN_STEP: i32 = 48;
/// A room's walls, both sides together.
const ROOM_WALLS: i32 = 12;
/// How far a desk's part of the room starts before it, where its sitter's elbow
/// is.
const BAY_LEAD: i32 = 5;
/// What `+N` takes at a room's end.
pub(super) const MORE_W: i32 = 3 * GLYPH_W + 2;
/// Past this many cells a name is cut while its floor is short of room.
const NAME_LOOSE: i32 = 14;
/// A name is never cut under this many cells by a busy floor.
const NAME_TIGHT: i32 = 5;

/// How large the building's people are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Stature {
    /// The office's own art.
    Full,
    /// Half of it.
    Half,
}

impl Stature {
    /// The columns a desk and its sitter take.
    pub(super) fn step(self) -> i32 {
        match self {
            Self::Full => 40,
            Self::Half => 24,
        }
    }

    /// The most columns they are spread over where the floor has room.
    fn loose_step(self) -> i32 {
        match self {
            Self::Full => 54,
            Self::Half => 34,
        }
    }

    /// The rows a sitter needs, hat and raised hand included.
    fn rows(self) -> i32 {
        match self {
            Self::Full => 44,
            Self::Half => 22,
        }
    }
}

/// How a storey is laid out: how large its people are, and whether a room's
/// name hangs over them or beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fit {
    pub(super) stature: Stature,
    pub(super) name_over: bool,
}

/// Best first: a face is told apart further off than a tidy name.
const FITS: [Fit; 4] = [
    Fit {
        stature: Stature::Full,
        name_over: true,
    },
    Fit {
        stature: Stature::Full,
        name_over: false,
    },
    Fit {
        stature: Stature::Half,
        name_over: true,
    },
    TIGHTEST,
];

const TIGHTEST: Fit = Fit {
    stature: Stature::Half,
    name_over: false,
};

impl Fit {
    fn rows(self) -> i32 {
        SLAB_H + self.stature.rows() + if self.name_over { BAND_H } else { 0 }
    }

    /// How wide a room of `need` is with `shown` of its seats, `step` columns
    /// each, and a name of at most `name` cells.
    fn width(self, need: &Need, shown: i32, step: i32, name: i32) -> i32 {
        let more = if shown < need.seats { MORE_W } else { 0 };
        let people = shown * step + more;
        let name = need.name.min(name) * GLYPH_W + GLYPH_W;
        ROOM_WALLS
            + if self.name_over {
                name.max(people)
            } else {
                name + people
            }
    }
}

/// What a room asks for.
#[derive(Debug, Clone, Copy)]
struct Need {
    /// Its name's cells.
    name: i32,
    seats: i32,
}

/// What it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Given {
    w: i32,
    shown: i32,
    step: i32,
}

/// `needs` side by side in `span` columns: the names are cut first, then the
/// seats of the fullest room, one at a time. Whether every seat fits.
fn share(fit: Fit, needs: &[Need], span: i32) -> (Vec<Given>, bool) {
    let mut shown: Vec<i32> = needs.iter().map(|n| n.seats).collect();
    let step = fit.stature.step();
    let total = |shown: &[i32], step: i32, name: i32| -> i32 {
        (needs.iter().zip(shown))
            .map(|(need, &shown)| fit.width(need, shown, step, name))
            .sum()
    };
    let name = (NAME_TIGHT..=NAME_LOOSE)
        .rev()
        .find(|&name| total(&shown, step, name) <= span);
    let whole = name.is_some();
    let name = name.unwrap_or(NAME_TIGHT);
    while total(&shown, step, name) > span {
        let Some(fullest) = shown.iter_mut().max().filter(|n| **n > 0) else {
            break;
        };
        *fullest -= 1;
    }
    let step = (step..=fit.stature.loose_step())
        .rev()
        .find(|&step| total(&shown, step, name) <= span)
        .unwrap_or(step);
    let mut left = span;
    let given = (needs.iter().zip(shown))
        .map(|(need, shown)| {
            let w = fit.width(need, shown, step, name).min(left);
            left -= w;
            Given { w, shown, step }
        })
        .collect();
    (given, whole)
}

/// Who sits on which seat of which room, kept from frame to frame: a seat left
/// stays empty until somebody new takes it, so nobody shifts when another goes.
#[derive(Debug, Default)]
pub(super) struct Seating {
    rooms: Vec<Seated>,
}

#[derive(Debug)]
struct Seated {
    floor: usize,
    project: Option<Arc<str>>,
    seats: Vec<Option<AgentId>>,
}

impl Seating {
    fn update(&mut self, scene: &SceneState) {
        let mut waiting: BTreeMap<_, _> = present(scene)
            .filter_map(|agent| {
                let desk = agent.desk?;
                let at = (desk.floor, desk.index.0, agent.agent_id);
                Some((at, scene.project_of(agent)))
            })
            .collect();
        let home: BTreeMap<AgentId, (usize, Option<Arc<str>>)> = (waiting.iter())
            .map(|(&(floor, _, id), project)| (id, (floor, project.clone())))
            .collect();
        for room in &mut self.rooms {
            for seat in &mut room.seats {
                let here = seat.is_some_and(|id| {
                    (home.get(&id))
                        .is_some_and(|(floor, of)| *floor == room.floor && *of == room.project)
                });
                if !here {
                    *seat = None;
                }
            }
        }
        let sits: std::collections::BTreeSet<AgentId> = (self.rooms.iter())
            .flat_map(|room| room.seats.iter().flatten().copied())
            .collect();
        waiting.retain(|(_, _, id), _| !sits.contains(id));
        for ((floor, _, id), project) in waiting {
            let at = (self.rooms.iter())
                .position(|room| room.floor == floor && room.project == project)
                .unwrap_or_else(|| {
                    self.rooms.push(Seated {
                        floor,
                        project,
                        seats: Vec::new(),
                    });
                    self.rooms.len() - 1
                });
            let seats = &mut self.rooms[at].seats;
            match seats.iter_mut().find(|seat| seat.is_none()) {
                Some(seat) => *seat = Some(id),
                None => seats.push(Some(id)),
            }
        }
        for room in &mut self.rooms {
            let used = room.seats.iter().rposition(Option::is_some);
            room.seats.truncate(used.map_or(0, |last| last + 1));
        }
        self.rooms.retain(|room| !room.seats.is_empty());
    }

    fn close_ranks(&mut self, floor: usize) {
        for room in self.rooms.iter_mut().filter(|room| room.floor == floor) {
            room.seats.retain(Option::is_some);
        }
    }

    fn on(&self, floor: usize) -> impl Iterator<Item = &Seated> {
        self.rooms.iter().filter(move |room| room.floor == floor)
    }
}

/// Everyone in the building: whoever is on the way out has left it.
pub(super) fn present(scene: &SceneState) -> impl Iterator<Item = &AgentSlot> {
    (scene.agents.values()).filter(|agent| agent.exiting_at.is_none())
}

/// The floors with anyone on them, lowest first.
pub(super) fn filled(scene: &SceneState) -> std::collections::BTreeSet<usize> {
    present(scene)
        .filter_map(|agent| Some(agent.desk?.floor))
        .collect()
}

/// One picture's building.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Plan {
    /// The picture's size.
    pub(super) size: (i32, i32),
    pub(super) fit: Fit,
    /// The building from its roof to the street.
    pub(super) tower: Rect,
    /// Highest first.
    pub(super) storeys: Vec<Storey>,
    /// How many have no desk yet.
    pub(super) deskless: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Storey {
    /// The office's number for it, from 0.
    pub(super) floor: usize,
    /// All of it across the tower, its slab included.
    pub(super) at: Rect,
    pub(super) rooms: Vec<Room>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Room {
    pub(super) project: Option<Arc<str>>,
    /// Its name, cut to what the room has.
    pub(super) name: String,
    pub(super) hue: Rgb,
    /// Inside its storey, over the slab.
    pub(super) at: Rect,
    /// Where its people start, and the columns between them.
    pub(super) desks: (i32, i32),
    /// Who sits at each desk shown, `None` at one just left.
    pub(super) seats: Vec<Option<AgentId>>,
    /// Who else is in it: the `+N`.
    pub(super) more: Vec<AgentId>,
}

impl Room {
    /// The west edge of desk `nth`.
    pub(super) fn desk_x(&self, nth: usize) -> i32 {
        self.desks.0 + i32::try_from(nth).unwrap_or(0) * self.desks.1
    }

    /// Each agent sitting where it can be seen, and its desk's west edge.
    pub(super) fn sitters(&self) -> impl Iterator<Item = (AgentId, i32)> + '_ {
        (self.seats.iter().enumerate()).filter_map(|(nth, seat)| Some(((*seat)?, self.desk_x(nth))))
    }

    /// The part of it that is the desk's at `x`: from the ceiling, or its
    /// name's band, to the floor.
    pub(super) fn bay(&self, x: i32, fit: Fit) -> Rect {
        let inside = self.at.inset(1);
        let top = inside.y + if fit.name_over { BAND_H + 1 } else { 0 };
        let left = (x - BAY_LEAD).max(inside.x);
        let right = (x - BAY_LEAD + self.desks.1).min(inside.right());
        Rect::new(left, top, right - left, inside.bottom() - top)
    }

    #[cfg(test)]
    pub(super) fn everyone(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.seats.iter().flatten().chain(&self.more).copied()
    }
}

/// The colour of whoever works on no project a zone holds.
const NO_ZONE_HUE: Rgb = Rgb::from_u32(0x8a_90a4);

impl Plan {
    /// The building `scene` fills in a picture `px` big. `span` is the rooms'
    /// width in the last one, which this one keeps while it does.
    pub(super) fn of(
        scene: &SceneState,
        seating: &mut Seating,
        span: &mut i32,
        px: (u16, u16),
    ) -> Self {
        seating.update(scene);
        let size = (i32::from(px.0), i32::from(px.1));
        let floors: Vec<usize> = filled(scene).into_iter().rev().collect();
        let count = i32::try_from(floors.len()).unwrap_or(0).max(1);
        let street = (size.1 - BASEMENT_H).max(0);
        let storey_h = ((street - ROOF_H) / count).clamp(1, STOREY_MAX_H);

        let widest = (size.0 - 2 * OPEN_AIR_W - PILLAR_W - SHAFT_W).max(1);
        let needs = |seating: &Seating, floor: usize| -> Vec<Need> {
            (seating.on(floor))
                .map(|room| Need {
                    name: i32::from(cells(name_of(room.project.as_ref()))),
                    seats: i32::try_from(room.seats.len()).unwrap_or(i32::MAX),
                })
                .collect()
        };
        let low_enough = || FITS.into_iter().filter(|fit| fit.rows() <= storey_h);
        let on_each = |fit: Fit| floors.iter().map(move |&floor| (fit, floor));
        let whole = low_enough().find(|&fit| {
            on_each(fit).all(|(fit, floor)| share(fit, &needs(seating, floor), widest).1)
        });
        // None shows everybody: the one that shows most, the better on a tie.
        let fullest = || {
            low_enough().rev().max_by_key(|&fit| -> i32 {
                on_each(fit)
                    .flat_map(|(fit, floor)| share(fit, &needs(seating, floor), widest).0)
                    .map(|given| given.shown)
                    .sum()
            })
        };
        let fit = whole.or_else(fullest).unwrap_or(TIGHTEST);
        for &floor in &floors {
            if !share(fit, &needs(seating, floor), widest).1 {
                seating.close_ranks(floor);
            }
        }
        let wanted = (floors.iter())
            .map(|&floor| -> i32 {
                (needs(seating, floor).iter())
                    .map(|need| fit.width(need, need.seats, fit.stature.loose_step(), NAME_LOOSE))
                    .sum()
            })
            .max()
            .unwrap_or(0);
        let steps = ((wanted - SPAN_MIN).max(0) + SPAN_STEP - 1) / SPAN_STEP;
        let stepped = (SPAN_MIN + steps * SPAN_STEP).min(widest);
        // A step's grace, or one agent coming and going would pump the walls.
        if !(stepped..=stepped + SPAN_STEP).contains(span) || *span > widest {
            *span = stepped;
        }

        let tower_w = *span + PILLAR_W + SHAFT_W;
        let tower = Rect {
            x: (size.0 - tower_w) / 2,
            y: street - storey_h * count,
            w: tower_w,
            h: storey_h * count,
        };
        // Nobody in: the ground floor stands empty.
        let shown = if floors.is_empty() { vec![0] } else { floors };
        let storeys = (0..)
            .zip(shown)
            .map(|(nth, floor)| {
                let at = Rect {
                    y: tower.y + nth * storey_h,
                    h: storey_h,
                    ..tower
                };
                Storey {
                    floor,
                    at,
                    rooms: rooms(scene, seating, &needs(seating, floor), (floor, fit), at),
                }
            })
            .collect();
        Self {
            size,
            fit,
            tower,
            storeys,
            deskless: present(scene).filter(|agent| agent.desk.is_none()).count(),
        }
    }

    /// The storey at row `y`, column `x`.
    pub(super) fn floor_at(&self, x: i32, y: i32) -> Option<usize> {
        (self.storeys.iter())
            .find(|storey| storey.at.holds(x, y))
            .map(|storey| storey.floor)
    }

    pub(super) fn storey(&self, floor: usize) -> Option<&Storey> {
        self.storeys.iter().find(|storey| storey.floor == floor)
    }

    /// The street's row.
    pub(super) fn street(&self) -> i32 {
        self.tower.y + self.tower.h
    }
}

fn rooms(
    scene: &SceneState,
    seating: &Seating,
    needs: &[Need],
    (floor, fit): (usize, Fit),
    at: Rect,
) -> Vec<Room> {
    let (given, _) = share(fit, needs, at.w - PILLAR_W - SHAFT_W);
    let mut x = at.x + PILLAR_W;
    (seating.on(floor).zip(given))
        .map(|(room, given)| {
            let shown = usize::try_from(given.shown).unwrap_or(0);
            let inside = Rect {
                x,
                y: at.y,
                w: given.w,
                h: at.h - SLAB_H,
            };
            x += given.w;
            let (seats, more) = room.seats.split_at(shown.min(room.seats.len()));
            let more: Vec<AgentId> = more.iter().flatten().copied().collect();
            let people = given.shown * given.step + if more.is_empty() { 0 } else { MORE_W };
            let slack = given.w - ROOM_WALLS - people;
            let name_w = if fit.name_over {
                given.w - ROOM_WALLS
            } else {
                slack
            };
            let name_cells = (name_w - GLYPH_W).max(0) / GLYPH_W;
            let name = Nameplate::bare(name_of(room.project.as_ref()));
            let desks_x = inside.x + ROOM_WALLS / 2 + if fit.name_over { slack / 2 } else { slack };
            Room {
                project: room.project.clone(),
                name: (name.fit(u16::try_from(name_cells).unwrap_or(0)))
                    .trim_end()
                    .to_owned(),
                hue: hue_of(scene, room.project.as_deref()),
                at: inside,
                desks: (desks_x, given.step),
                seats: seats.to_vec(),
                more,
            }
        })
        .collect()
}

pub(super) fn name_of(project: Option<&Arc<str>>) -> &str {
    project.map_or("Agents", |name| name)
}

/// The colour of `project`'s zone.
pub(super) fn hue_of(scene: &SceneState, project: Option<&str>) -> Rgb {
    (scene.zones().iter())
        .find(|zone| Some(&*zone.project) == project)
        .map_or(NO_ZONE_HUE, |zone| zone_hue(zone.hue))
}
