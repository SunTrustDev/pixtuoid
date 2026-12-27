//! The bug that keeps coming back, as a monster in its project's zone: it grows
//! with every try that fails, takes a beating while a test runs, and leaves a
//! small grave. All of it follows from the signals and the time.

use std::time::SystemTime;

use pixtuoid_core::AgentSlot;
use pixtuoid_core::signals::{Bug, Run, RunKind};
use pixtuoid_core::state::{ActivityState, FloorPod, Zone};

use super::{DENSITY, Stamp, View, epoch_ms};
use crate::display::pen::Pen;
use crate::display::{Layer, PieceKind, Span, zone_hue};
use crate::sim::SimFrame;
use crate::sprite::{Frame, Rgb};
use art::{Bar, Bit, Body, Growth, Pose};
use place::Place;

mod art;
mod place;

/// The most monsters on a floor.
const MOST: usize = 2;

/// A health bar full, in thousandths.
const FULL_HEALTH: u16 = 1_000;
/// What a blow takes off it, and what no test can.
const BLOW: u16 = 60;
const LEAST_HEALTH: u16 = 400;

/// From a blow of a running test to the next.
const BLOW_EVERY_MS: u64 = 1_100;
/// How long one shows.
const STRUCK_MS: u64 = 450;
/// How long of it the body is white.
const LIT_MS: u64 = 120;
/// How long a knocked thing keeps to one side.
const KNOCK_MS: u64 = 60;
/// Where a blow knocks it, a step after the other, in art pixels.
const KNOCKS: [i32; 5] = [4, -3, 2, -1, 0];
/// From one spark of a blow to the next.
const SPARK_LAG_MS: u64 = 110;
/// How long each picture of a spark holds.
const SPARK_MS: u64 = 90;
const SPARKS: u64 = 3;

/// How long it heals once a test ends, and gloats if it failed.
const HEAL_MS: u64 = 2_600;

/// From its defeat to its grave, and how long that stands.
const DEFEAT_MS: u64 = 5_000;
const GRAVE_MS: u64 = 60_000;
/// When in its defeat it stops flashing and staggers, when it bursts, and when
/// its stone falls.
const STAGGERS_AT: u64 = 1_500;
const BURSTS_AT: u64 = 2_800;
const STONE_AT: u64 = 3_500;
/// One flash of a defeat and the dark after it, under three a second.
const FLASH_MS: u64 = 200;
const FLASH_EVERY_MS: u64 = 500;
/// How long a stagger leans one way, and how far, in art pixels.
const LEAN_MS: u64 = 220;
const LEAN: i32 = 5;
/// How long each picture of the burst holds.
const BURST_MS: u64 = 150;
/// What it bursts into.
const DEBRIS: u64 = 30;
/// When the first of it is swept up.
const SWEPT_FROM: u64 = 4_300;
/// The stone's fall, in ms and art pixels.
const STONE_FALL: (u64, i32) = (240, 28);

/// How often it taunts, and for how long.
const TAUNT_EVERY_MS: u64 = 20_000;
const TAUNT_MS: u64 = 1_500;
/// A stomp's pictures, each a beat: how high it is, and the dust under it.
const STOMP: [(i32, Option<Bit>); 6] = [
    (4, None),
    (7, None),
    (5, None),
    (0, Some(Bit::DustA)),
    (0, Some(Bit::DustB)),
    (0, Some(Bit::DustC)),
];
const BEAT_MS: u64 = crate::anim::FULL_TICK_MS;
/// A breath in and out.
const BREATH_MS: u64 = 16 * BEAT_MS;
/// From one blink to the next, and how long one is.
const BLINK_EVERY_MS: u64 = 34 * BEAT_MS;
const BLINK_MS: u64 = 2 * BEAT_MS;
/// How long it eyes one agent before the next.
const EYES_MS: u64 = 4_000;
/// How far aside, in units, somebody is before it turns its eyes.
const ASIDE: u16 = 6;

/// A bug standing on this floor, or lately buried there.
struct Boss<'a> {
    zone: &'a Zone,
    bug: &'a Bug,
    growth: Growth,
    act: Act,
}

/// What it does now, by the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Stands,
    /// A test runs: `health` left after `blows`, the last `ms` ago.
    Fights {
        health: u16,
        blows: u64,
        ms: u64,
    },
    /// The test ended `ms` ago with `health` left.
    Heals {
        health: u16,
        ms: u64,
        gloats: bool,
    },
    /// Beaten `ms` ago.
    Falls {
        ms: u64,
    },
    Buried,
}

impl Act {
    /// What `bug` does at `now` while its project's `tests` run; `None` once its
    /// grave is gone.
    fn of<'a>(bug: &Bug, tests: impl Iterator<Item = &'a Run>, now: u64) -> Option<Self> {
        if let Some(ms) = bug.beaten_ms.and_then(|at| now.checked_sub(at)) {
            return match ms {
                ..DEFEAT_MS => Some(Self::Falls { ms }),
                _ if ms < DEFEAT_MS + GRAVE_MS => Some(Self::Buried),
                _ => None,
            };
        }
        let blows = |run: &Run, until: u64| (until - run.started_ms) / BLOW_EVERY_MS;
        let left = |blows: u64| {
            let lost = u16::try_from(blows)
                .unwrap_or(u16::MAX)
                .saturating_mul(BLOW);
            FULL_HEALTH.saturating_sub(lost).max(LEAST_HEALTH)
        };
        let (mut under_way, mut over): (Option<&Run>, Option<(&Run, u64, bool)>) = (None, None);
        for run in tests.filter(|run| run.started_ms <= now) {
            match run.ended.filter(|end| end.at_ms <= now) {
                None if under_way.is_none_or(|first| run.started_ms < first.started_ms) => {
                    under_way = Some(run);
                }
                Some(end) if over.is_none_or(|(_, at, _)| end.at_ms > at) => {
                    over = Some((run, end.at_ms.max(run.started_ms), end.passed));
                }
                _ => {}
            }
        }
        if let Some(run) = under_way {
            let blows = blows(run, now);
            return Some(Self::Fights {
                health: left(blows),
                blows,
                ms: (now - run.started_ms) % BLOW_EVERY_MS,
            });
        }
        Some(match over {
            Some((run, at, passed)) if now - at < HEAL_MS => Self::Heals {
                health: left(blows(run, at)),
                ms: now - at,
                gloats: !passed,
            },
            _ => Self::Stands,
        })
    }

    /// Whether it changes between two beats.
    fn moves(self) -> bool {
        match self {
            // The first `BLOW_EVERY_MS` of a test land no blow.
            Self::Fights { blows, ms, .. } => blows > 0 && ms < STRUCK_MS,
            Self::Heals { .. } | Self::Falls { .. } => true,
            Self::Stands | Self::Buried => false,
        }
    }
}

/// Whether `agent` sits in `zone`.
fn sits_in(agent: &AgentSlot, zone: &Zone) -> bool {
    (agent.desk).is_some_and(|desk| zone.pods.contains(&FloorPod::of(desk)))
}

/// `frame`'s monsters at `now`, the longest there first: the standing before the
/// buried where there are too many.
fn bosses(frame: &SimFrame, now: u64) -> Vec<Boss<'_>> {
    let mut bosses: Vec<Boss<'_>> = (frame.zones.iter())
        .filter_map(|zone| {
            let bug = (frame.signals.projects.get(&*zone.project)?.bug).as_ref()?;
            // A zone nobody sits in isn't drawn.
            frame.agents.iter().find(|agent| sits_in(agent, zone))?;
            let tests = frame.signals.runs.iter().filter(|run| {
                run.kind == RunKind::Test
                    && (frame.agents.iter()).any(|a| a.agent_id == run.agent && sits_in(a, zone))
            });
            Some(Boss {
                zone,
                bug,
                growth: Growth::of(bug.tries),
                act: Act::of(bug, tests, now)?,
            })
        })
        .collect();
    let since = |boss: &Boss<'_>| (boss.bug.since_ms, boss.bug.id);
    bosses.sort_by_key(|boss| (boss.act == Act::Buried, since(boss)));
    bosses.truncate(MOST);
    bosses.sort_by_key(since);
    bosses
}

/// Queue this family's pieces.
pub(crate) fn push(view: &View<'_>, order: &mut Vec<(Span, PieceKind)>) {
    let pen = Pen::for_pack(view.office.scale, view.office.pack);
    if pen.density().get() != DENSITY {
        return;
    }
    let bosses = bosses(view.frame, epoch_ms(view.timing.now));
    if bosses.is_empty() {
        return;
    }
    for (boss, place) in bosses.iter().zip(place::places(view, pen, &bosses)) {
        if let Some(place) = place {
            let zone = zone_hue(boss.zone.hue);
            Stage {
                view,
                boss,
                place,
                zone,
                order,
            }
            .play();
        }
    }
}

/// Whether it moves between beats at `now`.
pub(crate) fn moves(frame: &SimFrame, now: SystemTime) -> bool {
    // Every frame asks, and a bug is rare.
    frame.signals.projects.values().any(|p| p.bug.is_some())
        && bosses(frame, epoch_ms(now)).iter().any(|b| b.act.moves())
}

/// `share` of a draw of `seed`, from 0.
fn draw(seed: u64, n: u64, share: u64) -> u64 {
    crate::splitmix_draw(seed, n) % share
}

/// [`draw`] as a distance to either side of 0.
fn aside(seed: u64, n: u64, reach: i32) -> i32 {
    let width = u64::from(reach.unsigned_abs()) * 2 + 1;
    i32::try_from(draw(seed, n, width)).unwrap_or(0) - reach
}

/// How far a blow `ms` ago has knocked it aside, and whether it is still white.
fn struck(ms: u64) -> (i32, bool) {
    let step = usize::try_from(ms / KNOCK_MS).unwrap_or(0);
    (KNOCKS.get(step).copied().unwrap_or(0), ms < LIT_MS)
}

/// The same `ms` into a defeat, while it still flashes.
fn flashes(ms: u64) -> (i32, bool) {
    let into = ms % FLASH_EVERY_MS;
    let step = usize::try_from(into / KNOCK_MS).unwrap_or(0) % KNOCKS.len();
    (KNOCKS[step], into < FLASH_MS)
}

/// Whether monster `id` blinks on `beat`, and whether it is breathed out.
fn breathes(id: u64, beat: crate::anim::Beat) -> (bool, bool) {
    let ms = beat.ms() + draw(id, 0, BLINK_EVERY_MS / BEAT_MS) * BEAT_MS;
    let moves = !beat.is_rest();
    (
        moves && ms % BLINK_EVERY_MS < BLINK_MS,
        moves && ms % BREATH_MS >= BREATH_MS / 2,
    )
}

/// Which of its taunts monster `id` is at on `beat`, and how far into it, in ms.
fn taunts(id: u64, beat: crate::anim::Beat) -> Option<(u64, u64)> {
    let ms = beat.ms() + draw(id, 1, TAUNT_EVERY_MS / BEAT_MS) * BEAT_MS;
    let into = ms % TAUNT_EVERY_MS;
    (!beat.is_rest() && into < TAUNT_MS).then_some((ms / TAUNT_EVERY_MS, into))
}

/// A roar's shake on its `beat`.
fn shake(beat: u64) -> i32 {
    if beat.is_multiple_of(2) { 1 } else { -1 }
}

/// How high a gloating one hops.
const HOP: i32 = 3;

/// A monster holding on to something, not standing on an office's floor: its
/// picture and where it is from its hold, in art pixels.
#[derive(Debug, Clone)]
pub(crate) struct Clinging {
    /// All of it but its eyes.
    pub(crate) body: std::sync::Arc<Frame>,
    /// Its eyes, which shine.
    pub(crate) eyes: std::sync::Arc<Frame>,
    /// How far east it is knocked.
    pub(crate) aside: i32,
    /// How far up it hops.
    pub(crate) up: i32,
    /// The share of its fall behind it, 0 while it holds on.
    pub(crate) fallen: f32,
}

/// `bug`'s monster at `timing` while its project's `tests` run, looking `east`
/// or west at its hold: it acts as it does on the floor, but lets go when beaten.
/// `None` once it has fallen.
pub(crate) fn cling<'a>(
    bug: &Bug,
    tests: impl Iterator<Item = &'a Run>,
    timing: crate::anim::Timing,
    east: bool,
) -> Option<Clinging> {
    let look = if east { Pose::Right } else { Pose::Left };
    let ease = || {
        let (blinks, low) = breathes(bug.id, timing.beat);
        (
            if blinks { Pose::Blink } else { look },
            (0, 0),
            (low, false),
        )
    };
    let mut fallen = 0.0;
    let (pose, (aside, up), (low, lit)) = match Act::of(bug, tests, epoch_ms(timing.now))? {
        Act::Fights { blows, ms, .. } if blows > 0 && ms < STRUCK_MS => {
            let (knock, lit) = struck(ms);
            (Pose::Hurt, (knock, 0), (false, lit))
        }
        Act::Heals {
            ms, gloats: true, ..
        } => {
            let up = if (ms / BEAT_MS).is_multiple_of(2) {
                0
            } else {
                HOP
            };
            (Pose::Laugh, (0, up), (false, false))
        }
        Act::Stands => match taunts(bug.id, timing.beat) {
            Some((_, into)) => (Pose::Roar, (shake(into / BEAT_MS), 0), (false, false)),
            None => ease(),
        },
        Act::Fights { .. } | Act::Heals { .. } => ease(),
        Act::Falls { ms } if ms < STAGGERS_AT => {
            let (knock, lit) = flashes(ms);
            (Pose::Hurt, (knock, 0), (false, lit))
        }
        Act::Falls { ms } if ms < BURSTS_AT => {
            let share = (ms - STAGGERS_AT) as f32 / (BURSTS_AT - STAGGERS_AT) as f32;
            fallen = share * share;
            (Pose::Hurt, (0, 0), (true, false))
        }
        Act::Falls { .. } | Act::Buried => return None,
    };
    let (body, eyes) = art::body(Body {
        growth: Growth::of(bug.tries),
        pose,
        low,
        burrowed: false,
        lit,
    });
    Some(Clinging {
        body,
        eyes,
        aside,
        up,
        fallen,
    })
}

/// One monster being drawn. Everything is laid from its foot, in art pixels: how
/// far right of its middle, and how far up its art's last row.
struct Stage<'a, 'v> {
    view: &'a View<'v>,
    boss: &'a Boss<'a>,
    place: Place,
    zone: Rgb,
    order: &'a mut Vec<(Span, PieceKind)>,
}

impl Stage<'_, '_> {
    fn play(&mut self) {
        match self.boss.act {
            Act::Stands => self.stand(),
            Act::Fights { health, blows, ms } => self.fight(health, blows, ms),
            Act::Heals { health, ms, gloats } => self.heal(health, ms, gloats),
            Act::Falls { ms } => self.fall(ms),
            Act::Buried => self.grave(0),
        }
    }

    fn lay(&mut self, art: &std::sync::Arc<Frame>, (dx, up): (i32, i32), at: (Layer, bool)) {
        let d = i32::from(DENSITY);
        let foot = self.place.foot;
        let left = i32::from(foot.x) * d + dx - i32::from(art.width() / 2);
        let top = i32::from(foot.y) * d - up - i32::from(art.height());
        let depth = (foot.y - 1, at.0);
        self.order
            .extend(Stamp::piece(art, (left, top), depth, at.1));
    }

    fn bit(&mut self, bit: Bit, at: (i32, i32), how: (Layer, bool)) {
        self.lay(&art::bit(bit, self.zone), at, how);
    }

    /// Its rows over the floor, in art pixels.
    fn height(&self) -> i32 {
        i32::from(if self.place.burrowed {
            self.boss.growth.out_of_burrow()
        } else {
            self.boss.growth.size().1
        })
    }

    /// How far its sides are from its middle, in art pixels.
    fn half_width(&self) -> i32 {
        i32::from(self.boss.growth.size().0 / 2)
    }

    /// It in `pose`, `(dx, up)` from its foot, over its shadow or in its burrow.
    fn body(&mut self, pose: Pose, at: (i32, i32), (low, lit): (bool, bool)) {
        let (growth, burrowed) = (self.boss.growth, self.place.burrowed);
        let (hole, rim) = growth.burrow();
        if burrowed {
            self.bit(hole, (0, 0), (Layer::Under, false));
        } else {
            self.bit(growth.shade(), (0, -SHADE_SINKS), (Layer::Under, false));
        }
        let (body, eyes) = art::body(Body {
            growth,
            pose,
            low,
            burrowed,
            lit,
        });
        let at = (
            at.0,
            at.1 + i32::from(if burrowed { place::LIFT } else { 0 }),
        );
        self.lay(&body, at, (Layer::Creature, lit));
        self.lay(&eyes, at, (Layer::Creature, true));
        if burrowed {
            self.bit(rim, (0, 0), (Layer::Creature, false));
        }
    }

    fn bar(&mut self, health: (u16, u16), dx: i32) {
        let bug = self.boss.bug;
        let art = Bar::new(&bug.title, bug.tries, health, self.view.office.theme).art();
        let (d, at) = (i32::from(DENSITY), self.place.bar);
        let at = (i32::from(at.x) * d + dx, i32::from(at.y) * d);
        let depth = (self.place.foot.y - 1, Layer::Over);
        self.order.extend(Stamp::piece(&art, at, depth, true));
    }

    /// How it looks between one thing and the next: at whoever works, breathing.
    fn at_ease(&self) -> (Pose, bool) {
        let beat = self.view.timing.beat;
        let (blinks, low) = breathes(self.boss.bug.id, beat);
        if blinks {
            return (Pose::Blink, low);
        }
        (self.eyes(beat.ms()), low)
    }

    fn eyes(&self, ms: u64) -> Pose {
        let working: Vec<_> = (self.view.frame.agents.iter())
            .filter(|a| sits_in(a, self.boss.zone))
            .filter(|a| matches!(a.state, ActivityState::Running { .. }))
            .filter_map(|a| self.view.office.layout.home_desk_of(a))
            .collect();
        let turn = usize::try_from(ms / EYES_MS).unwrap_or(0);
        let Some(desk) = working.get(turn % working.len().max(1)) else {
            return Pose::Rest;
        };
        let (at, me) = (desk.at.x + crate::layout::DESK_W / 2, self.place.foot.x);
        if at + ASIDE < me {
            Pose::Left
        } else if at > me + ASIDE {
            Pose::Right
        } else {
            Pose::Rest
        }
    }

    fn stand(&mut self) {
        let beat = self.view.timing.beat;
        let id = self.boss.bug.id;
        match taunts(id, beat) {
            None => {
                let (pose, low) = self.at_ease();
                self.body(pose, (0, 0), (low, false));
            }
            Some((nth, into)) if self.place.burrowed || draw(id, nth, 2) == 0 => {
                self.roar(into / BEAT_MS);
            }
            Some((_, into)) => self.stomp(into / BEAT_MS),
        }
        self.bar((FULL_HEALTH, 0), 0);
    }

    fn roar(&mut self, beat: u64) {
        let shake = shake(beat);
        self.body(Pose::Roar, (shake, 0), (false, false));
        let (out, up) = (self.half_width() + ROAR_OUT + shake, self.height() / 3);
        self.bit(Bit::ShakeWest, (-out, up), (Layer::Over, true));
        self.bit(Bit::ShakeEast, (out, up), (Layer::Over, true));
    }

    fn stomp(&mut self, beat: u64) {
        let step = usize::try_from(beat).unwrap_or(0) % STOMP.len();
        let (up, dust) = STOMP[step];
        let pose = if dust.is_some() {
            Pose::Roar
        } else {
            Pose::Rest
        };
        self.body(pose, (0, up), (false, false));
        if let Some(dust) = dust {
            self.puffs(dust);
        }
    }

    /// `dust` at both its feet.
    fn puffs(&mut self, dust: Bit) {
        let out = self.half_width() * 3 / 4;
        for dx in [-out, out] {
            self.bit(dust, (dx, -SHADE_SINKS), (Layer::Over, false));
        }
    }

    fn fight(&mut self, health: u16, blows: u64, ms: u64) {
        if blows == 0 || ms >= STRUCK_MS {
            let (pose, low) = self.at_ease();
            self.body(pose, (0, 0), (low, false));
            self.bar((health, 0), 0);
            return;
        }
        let (knock, lit) = struck(ms);
        self.body(Pose::Hurt, (knock, 0), (false, lit));
        self.sparks(self.boss.bug.id ^ blows, ms);
        self.bar((health, BLOW), -knock / 2);
    }

    /// The sparks of blow `seed`, landed `ms` ago.
    fn sparks(&mut self, seed: u64, ms: u64) {
        let (w, h) = (self.half_width(), self.height());
        for n in 0..SPARKS {
            let Some(age) = ms.checked_sub(n * SPARK_LAG_MS) else {
                return;
            };
            let bit = match age / SPARK_MS {
                0 => Bit::SparkA,
                1 => Bit::SparkB,
                2 => Bit::SparkC,
                _ => continue,
            };
            let art = art::bit(bit, self.zone);
            // Round its middle, so one grows where it struck.
            let up = h / 2 + aside(seed, n * 2 + 1, h / 4) - i32::from(art.height() / 2);
            let at = (aside(seed, n * 2, w * 2 / 3), up);
            self.lay(&art, at, (Layer::Over, true));
        }
    }

    fn heal(&mut self, health: u16, ms: u64, gloats: bool) {
        let beat = ms / BEAT_MS;
        if gloats {
            let odd = !beat.is_multiple_of(2);
            // Only what stands can hop.
            let up = if odd && !self.place.burrowed { HOP } else { 0 };
            let low = odd && self.place.burrowed;
            self.body(Pose::Laugh, (0, up), (low, false));
            for n in 0..PLUSES {
                let age = ms.checked_sub(n * PLUS_LAG_MS).filter(|a| *a < PLUS_MS);
                if let Some(age) = age {
                    let rise = i32::try_from(age / PLUS_PX_MS).unwrap_or(0);
                    let side = if n.is_multiple_of(2) { -1 } else { 1 };
                    let dx = side * (self.half_width() - draw_px(self.boss.bug.id, n));
                    self.bit(
                        Bit::Plus,
                        (dx, self.height() / 3 + rise),
                        (Layer::Over, true),
                    );
                }
            }
        } else {
            let (pose, low) = self.at_ease();
            self.body(pose, (0, 0), (low, false));
        }
        let missing = u64::from(FULL_HEALTH - health);
        let back = missing * ms.min(REFILL_MS) / REFILL_MS;
        let back = u16::try_from(back).unwrap_or(0);
        self.bar((health + back, 0), 0);
    }

    fn fall(&mut self, ms: u64) {
        let (id, now) = (self.boss.bug.id, ms);
        if now < BURSTS_AT {
            let (dx, lit) = if now < STAGGERS_AT {
                flashes(now)
            } else if (now / LEAN_MS).is_multiple_of(2) {
                (LEAN, false)
            } else {
                (-LEAN, false)
            };
            self.body(Pose::Hurt, (dx, 0), (now >= STAGGERS_AT, lit));
            let blow = now / FLASH_EVERY_MS;
            self.sparks(id ^ blow, now % FLASH_EVERY_MS);
            let drained = u64::from(FULL_HEALTH) * now.min(DRAIN_MS) / DRAIN_MS;
            let left = FULL_HEALTH - u16::try_from(drained).unwrap_or(FULL_HEALTH);
            // What the last blow took goes with the rest.
            let lost = if left > 0 { BLOW * 2 } else { 0 };
            self.bar((left, lost), dx / 2);
            return;
        }
        if let Some(fallen) = now.checked_sub(STONE_AT) {
            self.stone(fallen);
        }
        let since = now - BURSTS_AT;
        self.debris(since);
        let burst = match since / BURST_MS {
            0 => Some(Bit::BoomA),
            1 | 2 => Some(Bit::BoomB),
            3 | 4 => Some(Bit::BoomC),
            5 | 6 => Some(Bit::BoomD),
            _ => None,
        };
        if let Some(burst) = burst {
            let art = art::bit(burst, self.zone);
            let up = (self.height() - i32::from(art.height())) / 2;
            let own = matches!(burst, Bit::BoomA | Bit::BoomB);
            self.lay(&art, (0, up), (Layer::Over, own));
        }
    }

    /// Its grave, the stone still falling `fallen` ms after it was let go.
    fn stone(&mut self, fallen: u64) {
        let (whole, from) = STONE_FALL;
        let down = i32::try_from(fallen.min(whole)).unwrap_or(0);
        let whole_px = i32::try_from(whole).unwrap_or(1);
        // It gathers speed.
        self.grave(from - from * down * down / (whole_px * whole_px));
        let puff = fallen.checked_sub(whole).map(|ms| ms / PUFF_MS);
        let dust = match puff {
            Some(0) => Bit::DustA,
            Some(1) => Bit::DustB,
            Some(2) => Bit::DustC,
            _ => return,
        };
        self.puffs(dust);
    }

    fn grave(&mut self, up: i32) {
        self.bit(Bit::ShadeTomb, (0, -SHADE_SINKS), (Layer::Under, false));
        self.bit(Bit::Tomb, (0, up), (Layer::Creature, false));
    }

    /// The coins and the crumbs of it, thrown `ms` ago.
    fn debris(&mut self, ms: u64) {
        let id = self.boss.bug.id;
        for n in 0..DEBRIS {
            let roll = |k: u64, share: u64| draw(id, n * DEBRIS_DRAWS + k, share);
            // It is swept up piece by piece.
            let swept = SWEPT_FROM - BURSTS_AT + roll(0, DEFEAT_MS - SWEPT_FROM);
            if ms >= swept {
                continue;
            }
            let reach = |v: u64| u16::try_from(v).map_or(0.0, f32::from);
            let vx = (reach(roll(1, 221)) - 110.0) / 1_000.0;
            let vy = (reach(roll(2, 110)) + 70.0) / 1_000.0;
            let from = reach(roll(3, u64::from(self.height().unsigned_abs())));
            // It lands a little before or behind the monster's own foot.
            let floor = reach(roll(4, 24)) - 14.0;
            let lands = (vy + (vy * vy + 2.0 * GRAVITY * (from - floor)).max(0.0).sqrt()) / GRAVITY;
            let t = reach(ms).min(lands);
            let up = (from + vy * t - GRAVITY * t * t / 2.0).max(floor);
            let spin = if t < lands { ms / SPIN_MS + n } else { 0 };
            let bit = match (n % 4, spin % 4) {
                (0 | 1, 0) => Bit::CoinA,
                (0 | 1, 2) => Bit::CoinC,
                (0 | 1, _) => Bit::CoinB,
                (2, _) => Bit::ChipZone,
                (_, _) if n % 8 == 3 => Bit::ChipBody,
                _ => Bit::ChipShell,
            };
            let coin = n % 4 < 2;
            self.bit(bit, ((vx * t) as i32, up as i32), (Layer::Over, coin));
        }
    }
}

/// How far a shadow lies below the foot, in art pixels.
const SHADE_SINKS: i32 = 4;
/// How far past its side a roar's lines are.
const ROAR_OUT: i32 = 8;
/// What it heals with: how many, how far apart, how long each rises, and the ms
/// it takes for a pixel.
const PLUSES: u64 = 5;
const PLUS_LAG_MS: u64 = 300;
const PLUS_MS: u64 = 1_100;
const PLUS_PX_MS: u64 = 40;
/// How long its health takes to come back, and to run out for good.
const REFILL_MS: u64 = 1_600;
const DRAIN_MS: u64 = 600;
/// How long each picture of the stone's dust holds.
const PUFF_MS: u64 = 110;
/// How many draws a piece of debris takes, its fall in art pixels a ms², and how
/// long a coin shows one side.
const DEBRIS_DRAWS: u64 = 5;
const GRAVITY: f32 = 0.000_45;
const SPIN_MS: u64 = 70;

/// How far in from its side a plus rises.
fn draw_px(seed: u64, n: u64) -> i32 {
    const IN: i32 = 10;
    aside(seed, n, IN / 2) + IN / 2
}

#[cfg(test)]
mod tests;
