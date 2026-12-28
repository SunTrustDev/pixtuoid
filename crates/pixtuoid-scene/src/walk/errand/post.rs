//! Posts: what each thing in the office is for. Somebody stands or sits by one
//! because of what they are really doing, so where they are says it: at the
//! racks for a build, in the kitchen for a colleague's word, on a sofa with
//! nothing left to do, at the door for the user. A plan is written at the
//! whiteboard, a search starts at the bookshelf, and what shipped goes on its
//! shelf.

use std::time::{Duration, SystemTime};

use pixtuoid_core::AgentId;
use pixtuoid_core::signals::{DeedKind, WaitKind};
use pixtuoid_core::state::{ActivityState, AgentSlot};

use super::{Floor, Walks, Why, apart2, claims, taken_seats};
use crate::anim::{elapsed_ms, epoch_ms};
use crate::layout::{
    Bounds, CHARACTER_SPRITE_H, CHARACTER_SPRITE_W, FixtureKind, HomeDesk, PodDecor, Point,
    SceneLayout, WALKING_Y_OFF, WallDecor, WaypointKind, desk_walk_anchor_facing,
};
use crate::pose::waypoint_target;
use crate::turn::Turn;
use crate::walk::{Planner, WanderKind, WanderTarget};

/// How long a wait lasts before it is worth a walk, and how long somebody has
/// nothing to do before they sit down.
const WAIT_WORTH_MS: u64 = 15_000;
const REST_WORTH_MS: u64 = 60_000;
/// How old a deed may be for its doer to still set off about it, and how long
/// they stay there.
const DEED_FRESH_MS: u64 = 10_000;
const DEED_STAY: Duration = Duration::from_secs(8);
/// How long somebody back at their desk stays before the next post.
const HOME_MS: u64 = 4_000;
/// How far from a thing its user may stand.
const BESIDE: u16 = 14;

/// A place with a meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Post {
    /// The server racks: it waits for a build, a test, any job of its own.
    Racks,
    /// The kitchen: it waits for another agent.
    Kitchen,
    /// A sofa: nothing is left for it to do.
    Sofa,
    /// By the elevator: it waits for the user.
    Door,
    /// The whiteboard: it wrote its plan.
    Board,
    /// The bookshelf: it searches the web.
    Books,
    /// The trophies: it shipped something.
    Shelf,
}

impl Post {
    /// How long one stays, there since `since`; `None` for as long as the reason
    /// lasts.
    pub(super) fn leaves_at(self, since: SystemTime) -> Option<SystemTime> {
        matches!(self, Self::Board | Self::Books | Self::Shelf).then(|| since + DEED_STAY)
    }

    /// The post `slot` belongs at now, and whether it is worth setting off for.
    pub(super) fn of(floor: Floor<'_>, slot: &AgentSlot) -> Option<(Self, bool)> {
        let ms = epoch_ms(floor.now);
        let own = floor.signals().agents.get(&slot.agent_id);
        if let Some(turn) = Turn::of(slot, own) {
            return turn.due(ms).then_some((Self::Door, true));
        }
        let same_for = elapsed_ms(floor.now, slot.state_started_at);
        if let Some(wait) = own.and_then(|own| own.wait.as_ref()) {
            // One forgotten sits in its cobwebs.
            let post = match wait.kind {
                _ if wait.idle => return None,
                WaitKind::User => Self::Door,
                WaitKind::Job => Self::Racks,
                WaitKind::Agent => Self::Kitchen,
            };
            let waited = ms.saturating_sub(wait.since_ms).min(same_for);
            return Some((post, waited >= WAIT_WORTH_MS));
        }
        if let Some(deed) = own.and_then(|own| own.deed) {
            let post = match deed.kind {
                DeedKind::Plan => Self::Board,
                DeedKind::Research => Self::Books,
                DeedKind::Ship => Self::Shelf,
            };
            if ms.saturating_sub(deed.at_ms) < DEED_FRESH_MS {
                return Some((post, true));
            }
        }
        let rests = matches!(slot.state, ActivityState::Idle);
        rests.then_some((Self::Sofa, same_for >= REST_WORTH_MS))
    }

    /// Whether what makes `slot` stand there still holds.
    pub(super) fn holds(self, floor: Floor<'_>, slot: &AgentSlot) -> bool {
        // A deed is done once: its walk is ended by the time spent.
        matches!(self, Self::Board | Self::Books | Self::Shelf)
            || Self::of(floor, slot).is_some_and(|(post, _)| post == self)
    }

    fn seats(self) -> &'static [WaypointKind] {
        match self {
            Self::Racks => &[WaypointKind::Printer],
            Self::Kitchen => &[
                WaypointKind::Pantry,
                WaypointKind::Island,
                WaypointKind::SnackShelf,
                WaypointKind::VendingMachine,
            ],
            Self::Sofa => &[WaypointKind::Couch, WaypointKind::MeetingSofa],
            Self::Door | Self::Board | Self::Books | Self::Shelf => &[],
        }
    }

    /// What one stands by, where it isn't one of `layout`'s
    /// [waypoints](SceneLayout::waypoints).
    fn thing(self, layout: &SceneLayout) -> Option<Bounds> {
        let hung = |kind: WallDecor, twin: Option<PodDecor>| {
            (layout.fixtures())
                .find(|f| match f.kind {
                    FixtureKind::Wall { kind: is, .. } => is == kind,
                    FixtureKind::Pod { kind: is, .. } => Some(is) == twin,
                    _ => false,
                })
                .map(|f| f.visual)
        };
        match self {
            Self::Racks => crate::signals::rooms::server_corner(layout),
            Self::Board => hung(WallDecor::Whiteboard, Some(PodDecor::Whiteboard)),
            Self::Books => hung(WallDecor::Bookshelf, None),
            Self::Shelf => crate::signals::rooms::trophy_shelf(layout).map(|(shelf, _)| Bounds {
                // It hangs over whoever stands at the wall under it.
                height: layout.top_margin.saturating_sub(shelf.y),
                ..shelf
            }),
            Self::Door => Some(Bounds {
                x: layout.door.x,
                y: layout.door.y,
                width: crate::layout::ELEVATOR_W,
                height: crate::layout::ELEVATOR_H,
            }),
            Self::Kitchen | Self::Sofa => None,
        }
    }

    /// Where `id`, whose desk is `desk`, goes for it: nobody else's place.
    fn spot(
        self,
        floor: Floor<'_>,
        (id, desk): (AgentId, HomeDesk),
        walks: &Walks,
    ) -> Option<WanderTarget> {
        let layout = floor.layout;
        let beside = || {
            let dest = stand_by(floor, self.thing(layout)?, desk, &(id, walks))?;
            Some(WanderTarget {
                dest,
                kind: WanderKind::Aimless,
            })
        };
        let taken = taken_seats(walks);
        let seat = || {
            let names = names(floor);
            let seats = self.seats();
            // The first kind they would take, but where a name hides them.
            (layout.waypoints.iter().enumerate())
                .filter(|(i, _)| !taken.contains(i))
                .filter_map(|(i, wp)| {
                    let rank = seats.iter().position(|kind| *kind == wp.kind)?;
                    let target = waypoint_target(layout, i, desk)?;
                    Some(((hides(&names, target.dest), rank), target))
                })
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, target)| target)
        };
        beside().or_else(seat)
    }
}

/// Where the names of the projects stand.
fn names(floor: Floor<'_>) -> Vec<Bounds> {
    let agents: Vec<AgentSlot> = floor.scene.agents.values().cloned().collect();
    crate::display::zones::large_name_boxes(floor.scene.zones(), &agents, floor.layout)
}

/// Whether one of `names` would hide whoever stands at `p`.
fn hides(names: &[Bounds], p: Point) -> bool {
    names.iter().any(|name| name.overlaps(figure(p)))
}

/// The box of a figure standing at `p`.
fn figure(p: Point) -> Bounds {
    Bounds {
        x: p.x.saturating_sub(CHARACTER_SPRITE_W / 2),
        y: p.y.saturating_sub(WALKING_Y_OFF),
        width: CHARACTER_SPRITE_W,
        height: CHARACTER_SPRITE_H,
    }
}

/// The open floor nearest `thing` where a figure hides nothing of it, clear of
/// every seat and of whoever else stands about; the nearest `desk`, all else
/// alike.
fn stand_by(
    floor: Floor<'_>,
    thing: Bounds,
    desk: HomeDesk,
    (id, walks): &(AgentId, &Walks),
) -> Option<Point> {
    let layout = floor.layout;
    let names = names(floor);
    let seat_of = |desk: &HomeDesk| desk_walk_anchor_facing(desk.at, desk.facing, layout.inner);
    let sitters = (floor.scene.agents.keys()).filter_map(|&id| floor.seated(id));
    let kept: Vec<Point> = (sitters.map(|(_, desk)| seat_of(&desk)))
        .chain(
            (walks.iter())
                .filter(|(other, _)| other != &id)
                .flat_map(|(_, walk)| claims(walk))
                .map(|t| t.kind.seat().unwrap_or(t.dest)),
        )
        .collect();
    let clear = |p: Point| {
        (kept.iter()).all(|k| {
            k.x.abs_diff(p.x) > CHARACTER_SPRITE_W || k.y.abs_diff(p.y) >= CHARACTER_SPRITE_H
        })
    };
    let gap = |a: (u16, u16), b: (u16, u16)| b.0.saturating_sub(a.1).max(a.0.saturating_sub(b.1));
    let reach = BESIDE + CHARACTER_SPRITE_H;
    let rows = thing.y.saturating_sub(BESIDE)..=thing.bottom() + reach;
    let cols = thing.x.saturating_sub(BESIDE)..=thing.right() + BESIDE;
    rows.flat_map(|y| cols.clone().map(move |x| Point { x, y }))
        .filter(|&p| {
            layout.is_walkable(p.x, p.y)
                && layout.reachable.reaches(p)
                && !figure(p).overlaps(thing)
                && clear(p)
                && layout.is_visually_clear(p)
        })
        .min_by_key(|&p| {
            let f = figure(p);
            let off = gap((f.x, f.right()), (thing.x, thing.right()))
                + gap((f.y, f.bottom()), (thing.y, thing.bottom()));
            // A project's name would hide a face.
            let hidden = hides(&names, p);
            (off + if hidden { BESIDE } else { 0 }, apart2(p, desk.at))
        })
}

/// Send everybody free to where what they do belongs: from their desk, or
/// straight from the post before.
pub(super) fn man(floor: Floor<'_>, walks: &mut Walks, planner: &mut Planner<'_>) {
    for (&id, slot) in &floor.scene.agents {
        let Some((_, desk)) = floor.seated(id) else {
            continue;
        };
        let Some((post, true)) = Post::of(floor, slot) else {
            continue;
        };
        let Some(walk) = walks.get(&id) else { continue };
        let free = match &walk.errand {
            Some(errand) => errand.is_there() && errand.post().is_some_and(|at| at != post),
            None => (walk.errand_home_at).is_none_or(|at| elapsed_ms(floor.now, at) >= HOME_MS),
        };
        if !free || walk.walk_path.is_some() || walk.lifted.is_some() {
            continue;
        }
        match post.spot(floor, (id, desk), walks) {
            Some(target) => floor.set_off(id, (Why::Post(post), target), walks, planner),
            // Full: it asks again in a while.
            None => {
                if let Some(walk) = walks.get_mut(&id).filter(|walk| walk.errand.is_none()) {
                    walk.errand_home_at = Some(floor.now);
                }
            }
        }
    }
}
