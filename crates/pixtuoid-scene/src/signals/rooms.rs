//! What a project's work builds up: server racks, trophies, and an office that
//! grows.

use std::cmp::Reverse;
use std::sync::Arc;
use std::time::SystemTime;

use pixtuoid_core::signals::{Run, RunKind, Win, WinKind};
use pixtuoid_core::state::POD_DESKS;

use super::{DENSITY, Stamp, View, epoch_ms};
use crate::display::zones::{Plot, plots, zone_hue};
use crate::display::{Covering, Layer, PieceKind, Span};
use crate::layout::{
    BASEBOARD_H, Bounds, Depth, Fixture, FixtureKind, SceneLayout, WallDecor, furniture_def,
};
use crate::sim::SimFrame;
use crate::sprite::{Frame, Rgb};

mod art;

pub(crate) use art::{rack, trophy};

type Order = Vec<(Span, PieceKind)>;

/// Queue this family's pieces.
pub(crate) fn push(view: &View<'_>, order: &mut Order) {
    // Without a watcher nothing is known of any run, so nothing claims to.
    if *view.frame.signals == Default::default() {
        return;
    }
    push_racks(view, order);
    push_trophies(view, order);
    push_growth(view, order);
}

/// Whether it moves between beats at `now`: only while something new drops in.
/// The rest steps on the beat.
pub(crate) fn moves(frame: &SimFrame, now: SystemTime) -> bool {
    let now = epoch_ms(now);
    (frame.zones.iter())
        .filter_map(|zone| frame.signals.projects.get(&*zone.project))
        .any(|project| drop_age(project.grown_ms, now).is_some())
}

fn queue(
    order: &mut Order,
    art: &Arc<Frame>,
    at: (i32, i32),
    (depth, glows): ((u16, Layer), bool),
) {
    order.extend(Stamp::piece(art, at, depth, glows));
}

/// `units` in art pixels.
fn px(units: u16) -> i32 {
    i32::from(units) * i32::from(DENSITY)
}

/// `art`'s size in art pixels.
fn size(art: &Frame) -> (i32, i32) {
    (i32::from(art.width()), i32::from(art.height()))
}

// ---- server racks

/// How long a run that passed shows, and one that failed.
const PASSED_MS: u64 = 60_000;
const FAILED_MS: u64 = 3 * 60_000;
/// How long a run takes to half fill its bar. Nothing says how long a run will
/// take, so the bar slows as it goes and is full only once the run ends.
const HALF_FILLED_MS: u64 = 3 * 60_000;
/// How long each of a rack unit's [`art::RACK_PHASES`] holds.
const RACK_PHASE_MS: u64 = 500;
/// A cabinet's size, in units: too low to hide the face of whoever passes
/// behind it, and its foot no deeper than the baseboard, where nobody walks.
const CABINET: (u16, u16) = (8, 8);
/// The most cabinets in the row, and the units each holds.
const CABINETS: u16 = 3;
const _: () = assert!(CABINETS * CABINET.0 == crate::layout::RACKS_W);
const CABINET_UNITS: u16 = 2;

/// What a rack unit shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rack {
    /// Nothing runs on it.
    Idle,
    /// A run under way, its bar `fill` of [`art::FILL_MAX`] full.
    Running { kind: RunKind, fill: u8 },
    /// It ended well.
    Passed,
    /// It ended badly.
    Failed,
}

impl Rack {
    /// What `run` shows at `now`; `None` once its end is old.
    pub(crate) fn of(run: &Run, now: u64) -> Option<Self> {
        let Some(end) = run.ended else {
            let ran = now.saturating_sub(run.started_ms);
            let fill = ran * u64::from(art::FILL_MAX) / (ran + HALF_FILLED_MS);
            return Some(Self::Running {
                kind: run.kind,
                fill: u8::try_from(fill).unwrap_or(art::FILL_MAX),
            });
        };
        let (shown, keep) = if end.passed {
            (Self::Passed, PASSED_MS)
        } else {
            (Self::Failed, FAILED_MS)
        };
        (now.saturating_sub(end.at_ms) < keep).then_some(shown)
    }
}

/// What each of `units` rack units shows: the newest of the floor's runs, each
/// staying on its unit for as long as the others allow.
fn racked(frame: &SimFrame, now: u64, units: usize) -> Vec<Rack> {
    let mut shown: Vec<(&Run, Rack)> = (frame.signals.runs.iter())
        .filter(|run| frame.agents.iter().any(|a| a.agent_id == run.agent))
        .filter_map(|run| Some((run, Rack::of(run, now)?)))
        .collect();
    shown.sort_by_key(|(run, _)| Reverse((run.started_ms, run.id)));
    shown.truncate(units);
    shown.sort_by_key(|(run, _)| run.id);
    let mut racks = vec![Rack::Idle; units];
    let mut taken = vec![false; units];
    for (run, state) in shown {
        let wanted = usize::try_from(run.id % units as u64).unwrap_or(0);
        if let Some(i) = (0..units)
            .map(|step| (wanted + step) % units)
            .find(|&i| !taken[i])
        {
            (taken[i], racks[i]) = (true, state);
        }
    }
    racks
}

/// The boxes of everything standing on `layout`'s floor or hung on its walls.
fn standing(layout: &SceneLayout) -> Vec<Bounds> {
    let walls = layout.wall_pieces.iter().map(|wall| {
        let (at, size) = wall.footprint();
        Bounds {
            x: at.x,
            y: at.y,
            width: size.w,
            height: size.h,
        }
    });
    let flat = |kind| Covering::of(kind, &crate::theme::NORMAL).is_some();
    (layout.fixtures())
        .filter(|f| !flat(f.kind))
        .map(|f| f.visual)
        .chain(walls)
        .collect()
}

/// Where the row of cabinets stands: along the floor's south wall, whose
/// baseboard the walkable mask already blocks, in the westmost free spot, or
/// nearest the [middle](SceneLayout::south_middle) kept for it.
/// As many cabinets as find one together.
pub(crate) fn server_corner(layout: &SceneLayout) -> Option<Bounds> {
    const _: () = assert!(CABINET.1 >= BASEBOARD_H);
    let blocked = standing(layout);
    let inner = layout.inner;
    (1..=CABINETS).rev().find_map(|cabinets| {
        let row = |x| Bounds {
            x,
            y: inner.bottom().saturating_sub(CABINET.1),
            width: cabinets * CABINET.0,
            height: CABINET.1,
        };
        (inner.x + 1..inner.right().saturating_sub(cabinets * CABINET.0))
            .map(row)
            .filter(|row| blocked.iter().all(|b| !b.overlaps(*row)))
            .min_by_key(|row| {
                (layout.south_middle).map_or(row.x, |at| (row.x + row.width / 2).abs_diff(at))
            })
    })
}

fn push_racks(view: &View<'_>, order: &mut Order) {
    let Some(row) = server_corner(view.office.layout) else {
        return;
    };
    let units = usize::from(row.width / CABINET.0 * CABINET_UNITS);
    let racks = racked(view.frame, epoch_ms(view.timing.now), units);
    let phase = view.timing.beat.ms() / RACK_PHASE_MS;
    let depth = (row.bottom() - 1, Layer::Over);
    for (i, state) in (0..).zip(racks) {
        let (cabinet, unit) = (i / CABINET_UNITS, i % CABINET_UNITS);
        let at = (px(row.x + cabinet * CABINET.0), px(row.y));
        if unit == 0 {
            queue(order, &art::ART.cabinet, at, (depth, false));
        }
        let bay = art::bay(unit);
        queue(
            order,
            &rack(state, phase),
            (at.0 + bay.0, at.1 + bay.1),
            (depth, true),
        );
    }
}

// ---- trophies

/// How long a trophy sparkles after its win.
const SPARKLE_MS: u64 = 60_000;
/// How long each frame of a sparkle holds.
const SPARKLE_PHASE_MS: u64 = 500;
/// The most trophies the shelf holds.
const SHELF_PLACES: u16 = 6;
/// The shelf's height with what stands on it, and how far it hangs over the
/// wall's trim, in units: over the badges of whoever sits by the wall.
const SHELF_H: u16 = 6;
const SHELF_RISE: u16 = 6;

/// Where the trophy shelf hangs, and how many places it has: on the north
/// wall, in the free spot nearest the wall's middle. Clear of the wall board
/// even at the size a TV shows it.
pub(crate) fn trophy_shelf(layout: &SceneLayout) -> Option<(Bounds, u16)> {
    let mut blocked = standing(layout);
    let (board, _) = layout.board_panel_for(crate::look::WorldText::BakedLarge);
    blocked.push(board);
    let wall = layout.wall_span();
    let middle = u16::midpoint(wall.start, wall.end);
    let y =
        (layout.wall_band_h().checked_sub(SHELF_H + SHELF_RISE)).filter(|&y| y > layout.inner.y)?;
    (1..=SHELF_PLACES).rev().find_map(|places| {
        let width = art::shelf_width(places) / DENSITY;
        (wall.start + 1..layout.door.x.saturating_sub(width))
            .map(|x| Bounds {
                x,
                y,
                width,
                height: SHELF_H,
            })
            .filter(|shelf| blocked.iter().all(|b| !b.overlaps(*shelf)))
            .min_by_key(|shelf| (shelf.x + width / 2).abs_diff(middle))
            .map(|shelf| (shelf, places))
    })
}

/// The `room` wins shown, newest first: every cup before anything else gets a
/// place.
fn shelved<'a>(wins: impl Iterator<Item = &'a Win>, room: usize) -> Vec<&'a Win> {
    let newest = |win: &&Win| Reverse((win.at_ms, win.id));
    let mut shown: Vec<&Win> = wins.collect();
    shown.sort_by_key(|win| (win.kind != WinKind::Release, newest(win)));
    shown.truncate(room);
    shown.sort_by_key(newest);
    shown
}

fn push_trophies(view: &View<'_>, order: &mut Order) {
    let (frame, layout) = (view.frame, view.office.layout);
    let mut wins = (frame.signals.wins.iter())
        .filter(|win| frame.zones.iter().any(|z| *z.project == *win.project))
        .peekable();
    if wins.peek().is_none() {
        return;
    }
    let Some((shelf, places)) = trophy_shelf(layout) else {
        return;
    };
    let depth = (shelf.bottom() - 1, Layer::Under);
    let at = (px(shelf.x), px(shelf.y));
    if let Some(art) = art::ART.shelves.get(usize::from(places - 1)) {
        queue(order, art, at, (depth, false));
    }
    let now = epoch_ms(view.timing.now);
    let twinkle = view.timing.beat.ms() / SPARKLE_PHASE_MS;
    let shown = shelved(wins, usize::from(places));
    for (i, win) in (0..).zip(shown) {
        let art = trophy(win.kind);
        let (w, h) = size(&art);
        let (left, foot) = art::place(i);
        let at = (
            at.0 + left + (i32::from(art::SLOT) - w) / 2,
            at.1 + foot - h,
        );
        queue(order, &art, at, (depth, false));
        if now.saturating_sub(win.at_ms) < SPARKLE_MS {
            let (big, small) = (&art::ART.sparkles[0], &art::ART.sparkles[1]);
            let (left, right) = if twinkle.is_multiple_of(2) {
                (big, small)
            } else {
                (small, big)
            };
            for (art, corner) in [(left, (0, 1)), (right, (w, h / 2))] {
                let (sw, sh) = size(art);
                let at = (at.0 + corner.0 - sw / 2, at.1 + corner.1 - sh / 2);
                queue(order, art, at, (depth, true));
            }
        }
    }
}

// ---- offices that grow

/// The levels each thing comes at.
const RUG: u8 = 1;
const PLANTS: u8 = 1;
const LIGHTS: u8 = 2;
const CABINET_TOPS: u8 = 2;
const NEON: u8 = 3;
const BIG_PLANTS: u8 = 3;
const DESK_STRIPS: u8 = 3;
const GILT: u8 = 4;
const ARCADE: u8 = 4;

/// How long a new thing takes to drop in, from how many art pixels up, and how
/// many half bounces it makes.
const DROP_MS: u64 = 700;
const DROP_PX: f32 = 22.0;
const DROP_BOUNCES: f32 = 2.5;
/// How long each frame of the arcade's game holds.
const GAME_MS: u64 = 1_000;

/// How far a pod's rug keeps inside its zone's ground, in units.
const RUG_INSET: u16 = 2;
/// The tone a rug's zone colour sinks into, and how far its field, trim and
/// accent line go.
const RUG_DARK: u32 = 0x0046_3c4c;
const RUG_FIELD: f32 = 0.7;
const RUG_TRIM: f32 = 0.5;
const RUG_ACCENT: f32 = 0.3;

fn plots_of<'a>(frame: &'a SimFrame, layout: &SceneLayout) -> Vec<Plot<'a>> {
    plots(&frame.zones, &frame.agents, layout, &frame.signals.projects)
}

/// What grown zones lay flat on the floor, over their tint and under every
/// shadow.
pub(crate) fn coverings(frame: &SimFrame, layout: &SceneLayout) -> Vec<(Bounds, Covering)> {
    let mut laid = Vec::new();
    for plot in plots_of(frame, layout) {
        let level = plot.project.level;
        if level >= RUG {
            let hue = zone_hue(plot.zone.hue);
            let tone = |t| hue.mix(Rgb::from_u32(RUG_DARK), t);
            let rug = Covering::Rug {
                trim: tone(RUG_TRIM),
                accent: tone(RUG_ACCENT),
                field: tone(RUG_FIELD),
            };
            laid.extend(plot.groups.iter().map(|b| {
                let at = Bounds {
                    x: b.x + RUG_INSET,
                    y: b.y + RUG_INSET,
                    width: b.width.saturating_sub(2 * RUG_INSET),
                    height: b.height.saturating_sub(2 * RUG_INSET),
                };
                (at, rug)
            }));
        }
        if level >= GILT {
            // The corridor's runner would hide a border under it.
            let shown = |part: &Bounds| Bounds {
                height: part.bottom().min(layout.corridor.y).saturating_sub(part.y),
                ..*part
            };
            laid.extend(plot.parts.iter().map(|p| (shown(p), Covering::Gilt)));
        }
    }
    laid
}

/// An arcade cabinet's place.
pub(crate) struct Arcade {
    /// The aisle piece it stands in for.
    pub(crate) replaces: Fixture,
    /// When its zone grew it ([`Project::grown_ms`]).
    ///
    /// [`Project::grown_ms`]: pixtuoid_core::signals::Project::grown_ms
    grown_ms: Option<u64>,
}

/// The arcade cabinets, one a zone at most: each in place of an aisle piece
/// beside or among a fully grown zone's desks that nobody visits, whose ground
/// holds the cabinet's, so what is blocked stays what is seen.
pub(crate) fn arcades(frame: &SimFrame, layout: &SceneLayout) -> Vec<Arcade> {
    let mut spots: Vec<Arcade> = Vec::new();
    for plot in plots_of(frame, layout) {
        if plot.project.level < ARCADE {
            continue;
        }
        let spot = layout.fixtures().find(|f| {
            holds_an_arcade(f.kind)
                && spots.iter().all(|s| s.replaces.kind != f.kind)
                && plot.parts.iter().any(|part| part.overlaps(f.visual))
        });
        spots.extend(spot.map(|replaces| Arcade {
            replaces,
            grown_ms: plot.project.grown_ms,
        }));
    }
    spots
}

/// The arcade cabinet's foot, in units.
const ARCADE_FOOT_W: u16 = 6;

fn holds_an_arcade(kind: FixtureKind) -> bool {
    let piece = match kind {
        FixtureKind::Pod { kind, .. } if kind.waypoint().is_none() => kind.furniture(),
        FixtureKind::Wall {
            kind: kind @ WallDecor::Whiteboard,
            ..
        } => kind.furniture(),
        _ => return false,
    };
    (furniture_def(piece).footprint).is_some_and(|ground| ground.w >= ARCADE_FOOT_W)
}

/// How long ago what came at `grown` began to drop in; `None` once it stands.
fn drop_age(grown: Option<u64>, now: u64) -> Option<u64> {
    now.checked_sub(grown?).filter(|&age| age < DROP_MS)
}

/// How far up a thing `age` into its drop hangs, in art pixels.
fn drop_height(age: u64) -> i32 {
    let t = age as f32 / DROP_MS as f32;
    let swing = libm::cosf(std::f32::consts::PI * DROP_BOUNCES * t).abs();
    (DROP_PX * (1.0 - t) * (1.0 - t) * swing).round() as i32
}

/// A plot's things, each hung as high as its drop has left it.
struct Growth<'o> {
    order: &'o mut Order,
    level: u8,
    /// How high what came at its level hangs.
    lift: i32,
}

impl Growth<'_> {
    /// Queue `art`, which came at level `came`, if its zone got there.
    fn add(&mut self, came: u8, art: &Arc<Frame>, at: (i32, i32), (row, glows): (u16, bool)) {
        if self.level < came {
            return;
        }
        let lift = if self.level == came { self.lift } else { 0 };
        let depth = (row, Layer::Under);
        queue(self.order, art, (at.0, at.1 - lift), (depth, glows));
    }
}

fn row_of(fixture: &Fixture) -> u16 {
    match fixture.depth {
        Depth::Sorted { row, .. } => row,
        Depth::Backdrop => 0,
    }
}

/// How deep into a cabinet's lid what stands on it reaches, in art pixels.
const LID: i32 = 2;
/// Which of its zone's cabinets wears the neon sign, or the last of fewer: the
/// first stands level with the badges of the row behind it.
const SIGNED_CABINET: usize = 1;
/// Where a neon sign hangs on a cabinet's front, in art pixels.
const SIGN_AT: (i32, i32) = (1, 6);

fn push_growth(view: &View<'_>, order: &mut Order) {
    let (frame, layout) = (view.frame, view.office.layout);
    let now = epoch_ms(view.timing.now);
    let art = &*art::ART;
    let lift = |grown| {
        let age = drop_age(grown, now).filter(|_| !view.timing.beat.is_rest());
        age.map_or(0, drop_height)
    };
    for plot in plots_of(frame, layout) {
        let mut growth = Growth {
            order,
            level: plot.project.level,
            lift: lift(plot.project.grown_ms),
        };
        for part in &plot.parts {
            push_lights(*part, &mut growth);
        }
        let hue = plot.zone.hue;
        let on_plot = |desk: usize| plot.pods.contains(&(desk / POD_DESKS));
        let mut cabinets = 0_usize;
        let signed = (layout.fixtures())
            .filter(|f| matches!(f.kind, FixtureKind::FilingCabinet(i) if on_plot(i.0)))
            .take(SIGNED_CABINET + 1)
            .count()
            .saturating_sub(1);
        for f in layout.fixtures() {
            let at = (px(f.visual.x), px(f.visual.y));
            match f.kind {
                FixtureKind::FilingCabinet(i) if on_plot(i.0) => {
                    furnish_cabinet(
                        at,
                        row_of(&f),
                        (cabinets, cabinets == signed),
                        hue,
                        &mut growth,
                    );
                    cabinets += 1;
                }
                FixtureKind::Desk(i) if on_plot(i.0) => {
                    if let Some(strip) = art.strips.get(hue % art.strips.len()) {
                        let (_, h) = size(strip);
                        let front = px(crate::layout::DESK_SURFACE_ROWS + 1);
                        let at = (at.0 + 1, at.1 + front - h);
                        growth.add(DESK_STRIPS, strip, at, (row_of(&f), true));
                    }
                }
                _ => {}
            }
        }
    }
    let game = usize::from(!(view.timing.beat.ms() / GAME_MS).is_multiple_of(2));
    for Arcade { replaces, grown_ms } in arcades(frame, layout) {
        let (w, h) = size(&art.arcade);
        let place = replaces.visual;
        let at = (
            px(place.x) + (px(place.width) - w) / 2,
            px(place.bottom()) - h - lift(grown_ms),
        );
        let depth = (row_of(&replaces), Layer::Under);
        queue(order, &art.arcade, at, (depth, false));
        let screen = (at.0 + art::GAME_AT.0, at.1 + art::GAME_AT.1);
        queue(order, &art.games[game], screen, (depth, true));
    }
}

/// A string of lights lying along the far edge of `part`, flat on the floor
/// under everybody's feet.
fn push_lights(part: Bounds, growth: &mut Growth<'_>) {
    let string = &art::ART.lights;
    let (w, _) = size(string);
    let along = px(part.width);
    let strings = along / w;
    let left = px(part.x) + (along - strings * w) / 2;
    for i in 0..strings {
        growth.add(LIGHTS, string, (left + i * w, px(part.y)), (0, true));
    }
}

/// What stands on and hangs from the `nth` filing cabinet of a zone of `hue`,
/// whose top-left is `at`; the `signed` one wears its neon.
fn furnish_cabinet(
    at: (i32, i32),
    row: u16,
    (nth, signed): (usize, bool),
    hue: usize,
    growth: &mut Growth<'_>,
) {
    let art = &*art::ART;
    let (width, _) = size(&art.small_plant);
    let second = if nth.is_multiple_of(2) {
        &art.coffee
    } else {
        &art.books
    };
    let (came, plant) = if growth.level >= BIG_PLANTS {
        (BIG_PLANTS, &art.big_plant)
    } else {
        (PLANTS, &art.small_plant)
    };
    for (came, art, dx) in [(came, plant, 0), (CABINET_TOPS, second, width)] {
        let (_, h) = size(art);
        growth.add(came, art, (at.0 + dx, at.1 + LID - h), (row, false));
    }
    if signed && let Some(sign) = art.neons.get(hue % art.neons.len()) {
        growth.add(
            NEON,
            sign,
            (at.0 + SIGN_AT.0, at.1 + SIGN_AT.1),
            (row, true),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pixtuoid_core::signals::{Project, RunEnd};
    use pixtuoid_core::state::{FloorDesk, FloorPod, Zone};

    use super::*;
    use crate::anim::Motion;
    use crate::display::compose::Office;
    use crate::display::compose::tests::empty_frame;
    use crate::layout::{CHARACTER_SPRITE_H, SWEEP_INSETS, Viewport, inset_viewport};

    const NOW_MS: u64 = 1_700_000_000_000;

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(NOW_MS)
    }

    /// A TV's office on each of its first floors, and other sizes, inset too.
    fn layouts() -> Vec<SceneLayout> {
        let tv = (0..4).map(|floor| (Viewport::full(160, 90), floor));
        let sizes = [(64, 48), (96, 70), (128, 100), (240, 160)];
        let others = (sizes.into_iter())
            .flat_map(|(w, h)| SWEEP_INSETS.map(|insets| inset_viewport(w, h, insets)))
            .flat_map(|viewport| (0..5).map(move |floor| (viewport, floor)));
        tv.chain(others)
            .map(|(viewport, floor)| {
                SceneLayout::compute(viewport, None, crate::floor::floor_seed(floor))
                    .expect("lays out")
            })
            .collect()
    }

    fn tv() -> SceneLayout {
        layouts().swap_remove(0)
    }

    fn sitter(desk: usize) -> pixtuoid_core::AgentSlot {
        let path = format!("/{desk}.jsonl");
        let mut agent = crate::character::test_support::make_slot_cwd(&path, "/a", false);
        agent.desk = Some(FloorDesk::new(0, desk));
        agent
    }

    /// An office with one project, `a`, at `level` since `grown_ms`, on pods 0
    /// and 1.
    fn grown(layout: &SceneLayout, level: u8, grown_ms: Option<u64>) -> SimFrame {
        let mut frame = empty_frame(layout);
        frame.agents = vec![sitter(0), sitter(POD_DESKS)];
        frame.zones = vec![Zone {
            project: "a".into(),
            hue: 0,
            pods: [0, 1].map(|index| FloorPod { floor: 0, index }).to_vec(),
        }];
        let project = Project {
            level,
            grown_ms,
            bug: None,
        };
        Arc::make_mut(&mut frame.signals).projects = [("a".to_owned(), project)].into();
        frame
    }

    fn drawn(frame: &SimFrame, layout: &SceneLayout, now: SystemTime) -> Vec<Span> {
        let pack = crate::pack::test_office();
        let view = View {
            frame,
            office: Office {
                layout,
                pack: &pack,
                theme: &crate::theme::NORMAL,
                scale: crate::render_scale::RenderScale::ONE,
            },
            timing: Motion::Full.timing(now),
        };
        let mut order = Vec::new();
        push(&view, &mut order);
        order.into_iter().map(|(span, _)| span).collect()
    }

    fn run(id: u64, agent: &pixtuoid_core::AgentSlot, ended: Option<(u64, bool)>) -> Run {
        Run {
            id,
            agent: agent.agent_id,
            kind: RunKind::Build,
            started_ms: NOW_MS - 1_000_000 + id,
            ended: ended.map(|(ago, passed)| RunEnd {
                at_ms: NOW_MS - ago,
                passed,
            }),
            label: String::new(),
        }
    }

    #[test]
    fn the_racks_stand_on_blocked_ground_clear_of_everything() {
        for l in layouts() {
            let row = server_corner(&l).expect("every office has a server corner");
            assert!(standing(&l).iter().all(|b| !b.overlaps(row)));
            for y in row.bottom() - BASEBOARD_H..row.bottom() {
                assert!((row.x..row.right()).all(|x| !l.is_walkable(x, y)));
            }
            // Whoever walks right behind it still shows down to the chest.
            let foot = (0..l.buf_h).rfind(|&y| (0..l.buf_w).any(|x| l.is_walkable(x, y)));
            let head = foot.expect("a floor to walk on") + 1 - CHARACTER_SPRITE_H;
            assert!(row.y >= head + CHARACTER_SPRITE_H / 2);
        }
    }

    #[test]
    fn a_rack_shows_a_run_until_its_end_is_old() {
        let agent = sitter(0);
        let shown = |ended| Rack::of(&run(1, &agent, ended), NOW_MS);
        assert!(matches!(shown(None), Some(Rack::Running { .. })));
        assert_eq!(shown(Some((PASSED_MS - 1, true))), Some(Rack::Passed));
        assert_eq!(shown(Some((PASSED_MS, true))), None);
        assert_eq!(shown(Some((PASSED_MS, false))), Some(Rack::Failed));
        assert_eq!(shown(Some((FAILED_MS, false))), None);
    }

    /// Nobody knows how long a run takes, so no bar claims it is done.
    #[test]
    fn a_running_bar_fills_but_never_whole() {
        let mut long = run(1, &sitter(0), None);
        let mut fill = |ran| {
            long.started_ms = NOW_MS - ran;
            match Rack::of(&long, NOW_MS) {
                Some(Rack::Running { fill, .. }) => fill,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(fill(0), 0);
        assert_eq!(fill(HALF_FILLED_MS), art::FILL_MAX / 2);
        assert!(fill(1_000 * HALF_FILLED_MS) < art::FILL_MAX);
    }

    #[test]
    fn the_newest_of_the_floors_runs_take_the_racks_and_keep_them() {
        let l = tv();
        let mut frame = empty_frame(&l);
        let (here, elsewhere) = (sitter(0), sitter(1));
        frame.agents = vec![here.clone()];
        let ended = |id| run(id, &here, Some((0, id == 4)));
        let runs = &mut Arc::make_mut(&mut frame.signals).runs;
        *runs = vec![
            run(1, &here, None),
            ended(2),
            ended(4),
            run(9, &elsewhere, None),
        ];
        let two = racked(&frame, NOW_MS, 2);
        assert!(two.contains(&Rack::Failed) && two.contains(&Rack::Passed));

        let before = racked(&frame, NOW_MS, 6);
        let running = |r: &Rack| matches!(r, Rack::Running { .. });
        assert_eq!(before.iter().filter(|r| running(r)).count(), 1);
        let place = |racks: &[Rack]| racks.iter().position(|r| *r == Rack::Failed);
        let runs = &mut Arc::make_mut(&mut frame.signals).runs;
        runs.push(run(5, &here, None));
        assert_eq!(place(&before), place(&racked(&frame, NOW_MS, 6)));
    }

    #[test]
    fn ribbons_never_push_a_cup_off_the_shelf() {
        let win = |id, kind| Win {
            id,
            project: "a".into(),
            kind,
            at_ms: id,
            title: String::new(),
        };
        let mut wins = vec![win(1, WinKind::Release), win(2, WinKind::Merge)];
        wins.extend((3..9).map(|id| win(id, WinKind::Push)));
        let ids: Vec<u64> = shelved(wins.iter(), 3).iter().map(|w| w.id).collect();
        assert_eq!(ids, [8, 7, 1], "newest first, the old cup kept");
    }

    #[test]
    fn the_trophy_shelf_hangs_on_the_wall_clear_of_everything() {
        for l in layouts() {
            let Some((shelf, _)) = trophy_shelf(&l) else {
                continue;
            };
            assert!(standing(&l).iter().all(|b| !b.overlaps(shelf)));
            assert!(shelf.bottom() < l.wall_band_h());
        }
        for l in &layouts()[..4] {
            let (_, places) = trophy_shelf(l).expect("a TV's wall has room");
            assert_eq!(places, SHELF_PLACES);
        }
    }

    #[test]
    fn a_floor_shows_only_its_own_projects_wins() {
        let l = tv();
        let mut frame = grown(&l, 0, None);
        let bare = drawn(&frame, &l, now()).len();
        let signals = Arc::make_mut(&mut frame.signals);
        signals.wins = vec![Win {
            id: 1,
            project: "elsewhere".into(),
            kind: WinKind::Release,
            at_ms: NOW_MS - SPARKLE_MS,
            title: String::new(),
        }];
        assert_eq!(drawn(&frame, &l, now()).len(), bare);
        Arc::make_mut(&mut frame.signals).wins[0].project = "a".into();
        assert_eq!(drawn(&frame, &l, now()).len(), bare + 2, "shelf and cup");
    }

    #[test]
    fn an_office_without_signals_shows_none_of_it() {
        let l = tv();
        let mut frame = grown(&l, 0, None);
        frame.signals = Default::default();
        assert!(drawn(&frame, &l, now()).is_empty());
        assert!(coverings(&frame, &l).is_empty() && arcades(&frame, &l).is_empty());
    }

    #[test]
    fn each_level_adds_to_the_last() {
        for l in &layouts()[..4] {
            let shown = |level| {
                let frame = grown(l, level, None);
                drawn(&frame, l, now()).len() + coverings(&frame, l).len()
            };
            let counts: Vec<usize> = (0..=Project::TOP_LEVEL).map(shown).collect();
            assert!(counts.is_sorted_by(|a, b| a < b), "{counts:?}");
        }
    }

    /// What is new at a level falls onto its place, and the office rests again.
    #[test]
    fn a_new_level_drops_in_and_lands() {
        let l = tv();
        let after = |ms| now() + Duration::from_millis(ms);
        for level in 1..=Project::TOP_LEVEL {
            let frame = grown(&l, level, Some(NOW_MS));
            let rest = drawn(&grown(&l, level, None), &l, after(DROP_MS));
            let falling = drawn(&frame, &l, now());
            assert!(falling.iter().zip(&rest).all(|(a, b)| a.y0 <= b.y0));
            assert!(
                falling.iter().zip(&rest).any(|(a, b)| a.y0 < b.y0),
                "{level}"
            );
            assert_eq!(drawn(&frame, &l, after(DROP_MS)), rest);
            assert!(moves(&frame, now()));
            assert!(!moves(&frame, after(DROP_MS)));
            assert!(!moves(&grown(&l, level, None), now()));
        }
    }

    /// It takes the place of a piece nobody visits, on that piece's ground.
    #[test]
    fn an_arcade_cabinet_stands_on_ground_already_blocked() {
        let mut stood = 0;
        for l in layouts() {
            for Arcade { replaces: spot, .. } in arcades(&grown(&l, ARCADE, None), &l) {
                let x = spot.visual.x + (spot.visual.width - ARCADE_FOOT_W) / 2;
                let y = spot.visual.bottom() - 1;
                assert!((x..x + ARCADE_FOOT_W).all(|x| !l.is_walkable(x, y)));
                assert!(l.waypoints.iter().all(|w| w.pos != spot.at));
                stood += 1;
            }
        }
        assert!(stood > 0);
    }

    /// The building view shows them in cells of 40x24 art pixels.
    #[test]
    fn a_rack_unit_and_a_trophy_fit_a_buildings_cell() {
        let trophies = [WinKind::Release, WinKind::Merge, WinKind::Push].map(trophy);
        for art in trophies.iter().chain([&rack(Rack::Idle, 0)]) {
            assert!(art.width() <= 40 && art.height() <= 24);
        }
    }

    /// Every look a rack goes through is its own: no two states share one.
    #[test]
    fn no_two_states_look_alike() {
        let running = |kind| Rack::Running { kind, fill: 6 };
        let states = [
            Rack::Idle,
            Rack::Passed,
            Rack::Failed,
            running(RunKind::Build),
            running(RunKind::Test),
        ];
        for phase in 0..art::RACK_PHASES {
            for (i, a) in states.iter().enumerate() {
                for b in &states[i + 1..] {
                    let (x, y) = (rack(*a, phase), rack(*b, phase));
                    assert_ne!(x.as_slice(), y.as_slice(), "{a:?} {b:?} {phase}");
                }
            }
        }
    }
}
