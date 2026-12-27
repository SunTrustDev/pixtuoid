//! What rides on one agent or lights the whole room: cobwebs, a raised hand,
//! sweat, a smoking screen, alarm lights.

use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use pixtuoid_core::AgentSlot;
use pixtuoid_core::signals::{AgentSignals, Signals, WaitKind};
use pixtuoid_core::state::{ActivityState, FloorLocalDeskIndex};

use super::{DENSITY, Stamp, View, art, epoch_ms};
use crate::anim::{Beat, FULL_TICK_MS, Timing};
use crate::display::compose::{Office, desk_span};
use crate::display::{Layer, PieceKind, Span};
use crate::layout::{Bounds, Facing, FixtureKind, HomeDesk, Point, SceneLayout};
use crate::sim::{CharacterPlacement, SimFrame};
use crate::sprite::{Frame, Rgb};

/// One minute in ms.
const MINUTE_MS: u64 = 60_000;
/// How long a wait for the user lasts before the hand waves wider.
const IMPATIENT_MS: u64 = 2 * MINUTE_MS;
/// How long a wait for the user lasts before the room's alarm lights.
const ALARM_WAIT_MS: u64 = 5 * MINUTE_MS;
/// The failures in a row that light the alarm, and set the monitor on fire.
const BURNING: u32 = 6;
/// The failures in a row from which the smoke is thick.
const SMOKING: u32 = 4;
/// The failures in a row that draw a wisp.
const SMOULDERING: u32 = 2;
/// The strain over which an agent sweats.
const SWEATY: u8 = 80;
/// The most strain there is.
const FULL_STRAIN: u8 = 100;

/// Queue this family's pieces.
pub(crate) fn push(view: &View<'_>, order: &mut Vec<(Span, PieceKind)>) {
    let signals = &view.frame.signals;
    if **signals == Signals::default() {
        return;
    }
    let mut put = |piece: Option<(Span, PieceKind)>| order.extend(piece);
    for agent in &view.frame.agents {
        let Some(own) = signals.agents.get(&agent.agent_id) else {
            continue;
        };
        let Some(desk) = Workplace::of(agent, view.office) else {
            continue;
        };
        if let Some(waited) = idle_for(own, view.timing.now) {
            webs(&desk, waited, view, &mut put);
        }
        if let Some(failing) = &own.failing {
            smoke(&desk, failing.times, view.timing.beat, &mut put);
        }
    }
    for c in &view.frame.characters {
        let agent = &view.frame.agents[c.agent_idx];
        if raises_hand(signals, agent) {
            put(hand(c, agent, view));
        }
        let strain = (signals.agents.get(&agent.agent_id)).map_or(0, |own| own.strain);
        if strain > SWEATY {
            sweat(c, strain.min(FULL_STRAIN), view, &mut put);
        }
    }
    if alarmed(view.frame, view.timing.now) {
        let lit = usize::from(crate::lighting::alarm_level(view.timing.beat));
        for at in beacons(view.office.layout) {
            put(beacon(at, lit));
        }
    }
}

/// Whether it moves between beats at `now`: never, since each of its loops
/// steps on the beat.
pub(crate) fn moves(_frame: &SimFrame, _now: SystemTime) -> bool {
    false
}

/// The art pixel layout unit `v` starts at.
fn px(v: u16) -> i32 {
    i32::from(v) * i32::from(DENSITY)
}

/// Where an agent's desk stands: its art's top-left in art pixels, which way
/// its sitter looks, and the row its things sort on.
#[derive(Clone, Copy)]
pub(super) struct Workplace {
    pub(super) at: (i32, i32),
    pub(super) facing: Facing,
    pub(super) row: u16,
    home: HomeDesk,
}

impl Workplace {
    pub(super) fn of(agent: &AgentSlot, office: Office<'_>) -> Option<Self> {
        Self::at_desk(agent.desk?.index, office)
    }

    fn at_desk(i: FloorLocalDeskIndex, office: Office<'_>) -> Option<Self> {
        let home = office.layout.home_desk(i)?;
        let HomeDesk { at, facing } = home;
        let desk = crate::pack::Desk::facing(facing);
        let span = desk_span(office.pack, desk, at, office.scale);
        let row = office.layout.fixtures().find_map(|f| match f.depth {
            crate::layout::Depth::Sorted { row, .. } if f.kind == FixtureKind::Desk(i) => Some(row),
            _ => None,
        })?;
        Some(Self {
            at: (px(span.x0), px(span.y0)),
            facing,
            row,
            home,
        })
    }

    /// `art` on it, its top-left at `(x, y)` of the desk's own art.
    pub(super) fn lay(
        &self,
        art: &Arc<Frame>,
        (x, y): (i32, i32),
        glows: bool,
    ) -> Option<(Span, PieceKind)> {
        let at = (self.at.0 + x, self.at.1 + y);
        Stamp::piece(art, at, (self.row, Layer::Over), glows)
    }
}

// --- the raised hand

/// Whether `agent` holds its hand up: it waits for the user. A slot that
/// requires action counts only beside other signals, since an office without
/// any draws as it always has.
pub(crate) fn raises_hand(signals: &Signals, agent: &AgentSlot) -> bool {
    waits_for_user(signals, agent).is_some()
        || matches!(agent.state, ActivityState::RequiresAction { .. })
            && *signals != Signals::default()
}

/// Since when `agent` waits for the user, in epoch ms.
fn waits_for_user(signals: &Signals, agent: &AgentSlot) -> Option<u64> {
    let wait = signals.agents.get(&agent.agent_id)?.wait.as_ref()?;
    (wait.kind == WaitKind::User).then_some(wait.since_ms)
}

/// How far the hand swings out over a wave, one step each two beats: a gentle
/// one, and an impatient one.
const GENTLE: [u16; 8] = [1, 1, 2, 2, 2, 1, 1, 1];
const WIDE: [u16; 8] = [0, 2, 4, 4, 4, 2, 0, 0];
const WAVE_STEP_MS: u64 = 2 * FULL_TICK_MS;

fn hand(c: &CharacterPlacement, agent: &AgentSlot, view: &View<'_>) -> Option<(Span, PieceKind)> {
    let since = waits_for_user(&view.frame.signals, agent)
        .unwrap_or_else(|| epoch_ms(agent.state_started_at));
    let waited = epoch_ms(view.timing.now).saturating_sub(since);
    let wave = if waited >= IMPATIENT_MS {
        &WIDE
    } else {
        &GENTLE
    };
    let pose = crate::character::SpritePose::of(c, agent, view.office.theme).hand_up()?;
    let swing = step_of(view.timing.beat, WAVE_STEP_MS, wave);
    let (art, (dx, dy)) = crate::character::arm::raised(agent, pose.anim_name, pose.flip_x, swing)?;
    let at = (px(c.top_left.x) + dx, px(c.top_left.y) + dy);
    Stamp::piece(&art, at, (figure_row(c), Layer::Character), false)
}

/// The row a figure sorts on, the chair it carries included.
fn figure_row(c: &CharacterPlacement) -> u16 {
    let chair = c
        .seat_desk
        .filter(|desk| desk.facing == Facing::North)
        .map_or(0, |desk| {
            crate::layout::desk_chair_sort_row(desk.at, desk.facing)
        });
    c.sort_row.max(chair)
}

/// The step of `steps`, each held `held_ms`, a loop shows on `beat`.
fn step_of<T: Copy>(beat: Beat, held_ms: u64, steps: &[T]) -> T {
    steps[(beat.ms() / held_ms) as usize % steps.len()]
}

// --- sweat

const OUTLINE: (char, u32) = ('o', 0x001a_1a2e);

static DROP: LazyLock<Arc<Frame>> = LazyLock::new(|| {
    art(
        &[
            "...o...", //
            "..olo..", //
            "..olo..", //
            ".olbbo.", //
            "olbbbso", //
            "olbbbso", //
            "obbbsso", //
            ".ooooo.", //
        ],
        &[
            OUTLINE,
            ('l', 0x00e6_f8ff),
            ('b', 0x007c_cdf5),
            ('s', 0x0043_94cf),
        ],
    )
});
/// How often a drop leaves the brow just over [`SWEATY`], and at full strain:
/// never before the last one is gone.
const DRIP_MS: (u64, u64) = (2_500, 1_000);
/// The rows a drop has fallen on each of its beats: it swells, then lets go.
const DRIP_FALL: [i32; 6] = [0, 0, 1, 4, 9, 16];
const _: () = assert!(DRIP_FALL.len() as u64 * FULL_TICK_MS < DRIP_MS.1);
/// Where a drop hangs from the head's mark: beside the brow, either side.
const DRIP_DX: (i32, i32) = (-15, 9);
const DRIP_DY: i32 = -1;

/// Drops off `c`'s brow, the faster the harder it works.
fn sweat(
    c: &CharacterPlacement,
    strain: u8,
    view: &View<'_>,
    put: &mut impl FnMut(Option<(Span, PieceKind)>),
) {
    let scale = view.office.scale;
    let frame = crate::pack::densest_frame(view.office.pack, c.anim_name, c.frame_idx, scale);
    let (Some(head), true) = (frame.head, frame.density.get() == DENSITY) else {
        return;
    };
    let over = u64::from(strain - SWEATY);
    let span = u64::from(FULL_STRAIN - SWEATY);
    let every = DRIP_MS.0 - (DRIP_MS.0 - DRIP_MS.1) * over / span;
    let ms = view.timing.beat.ms();
    let beats = (ms % every) / FULL_TICK_MS;
    let Some(&fallen) = DRIP_FALL.get(beats as usize) else {
        return;
    };
    let head_x = if c.flip_x {
        frame.frame.width() - 1 - head.x
    } else {
        head.x
    };
    let side = if (ms / every).is_multiple_of(2) {
        DRIP_DX.1
    } else {
        DRIP_DX.0
    };
    let at = (
        px(c.top_left.x) + i32::from(head_x) + side,
        px(c.top_left.y) + i32::from(head.y) + DRIP_DY + fallen,
    );
    put(Stamp::piece(
        &DROP,
        at,
        (figure_row(c), Layer::Character),
        false,
    ));
}

// --- the monitor: smoke and flames

/// The monitor on a desk's art, alike on both facings: its west and east
/// columns.
const MONITOR: (i32, i32) = (11, 44);

/// A puff's three tones and the line round it.
type Tones = [(char, u32); 4];
const WISP: Tones = [
    ('o', 0x0074_7683),
    ('l', 0x00c3_c5cf),
    ('m', 0x00a4_a6b2),
    ('d', 0x008b_8d9a),
];
const THICK: Tones = [
    ('o', 0x001e_1e2a),
    ('l', 0x008b_8c98),
    ('m', 0x0066_6773),
    ('d', 0x004a_4b57),
];

/// A puff from the one that leaves the monitor to the last shred of it.
const PUFFS: [&[&str]; 5] = [
    &[
        ".ooo.", //
        "olmdo", //
        "ommdo", //
        "omddo", //
        ".ooo.", //
    ],
    &[
        "..oooo..", //
        ".ollmmo.", //
        "ollmmmdo", //
        "olmmmmdo", //
        "ommmmddo", //
        ".ommddo.", //
        "..oooo..", //
    ],
    &[
        "...oooo....", //
        "..olllmoo..", //
        ".ollmmmmmo.", //
        "ollmmmmmmdo", //
        "olmmmmmmmdo", //
        "ommmmmmmddo", //
        ".ommmmdddo.", //
        "..oodddoo..", //
        "....ooo....", //
    ],
    &[
        "...oo.ooo..", //
        "..ollollmo.", //
        ".olmmmmmmdo", //
        ".olmmmmmddo", //
        "olmmmmmmdo.", //
        ".ommmdmddo.", //
        "..oodddoo..", //
        "....ooo....", //
    ],
    &[
        "...oo......", //
        "..olmo.oo..", //
        "..omdoomdo.", //
        "...oo.omdo.", //
        ".oo....oo..", //
        "omdo.......", //
        ".oo........", //
    ],
];

/// Each puff's rim and its body, apart: every rim lies under every body, so a
/// column is one cloud with a line round it rather than a string of beads.
type Puffs = [[Arc<Frame>; 2]; PUFFS.len()];

fn puffs(tones: &Tones) -> Puffs {
    PUFFS.map(|rows| [art(rows, &tones[..1]), art(rows, &tones[1..])])
}

static WISPS: LazyLock<Puffs> = LazyLock::new(|| puffs(&WISP));
static CLOUDS: LazyLock<Puffs> = LazyLock::new(|| puffs(&THICK));

/// One column of smoke: its puffs, spaced evenly on their way.
struct Plume {
    puffs: u64,
    /// How long one takes from the monitor to its end.
    life_ms: u64,
    /// How far it rises and drifts, in art pixels.
    rise: f32,
    drift: f32,
    /// How far each puff billows out, to the side its neighbour doesn't.
    billow: f32,
    /// The size a puff grows to and shrinks from: an index in [`PUFFS`].
    sizes: &'static [usize],
}

/// A thread of small puffs beside the screen.
const THIN: Plume = Plume {
    puffs: 4,
    life_ms: 4_000,
    rise: 34.0,
    drift: 7.0,
    billow: 1.0,
    sizes: &[0, 0, 0, 0, 4],
};
/// A black column that clears the badge over it, bent away from the sitter's
/// head.
const COLUMN: Plume = Plume {
    puffs: 14,
    life_ms: 4_500,
    rise: 58.0,
    drift: 15.0,
    billow: 2.5,
    sizes: &[0, 1, 2, 2, 2, 3, 3, 4],
};
/// Where the smoke leaves the monitor: its east vents, since the sitter's face
/// is west of them.
const VENT: (i32, i32) = (40, 5);
/// The share of its way a puff has billowed out by.
const BILLOWED: f32 = 0.33;

const FIRE: [(char, u32); 5] = [
    ('o', 0x0058_1612),
    ('r', 0x00d8_3d1e),
    ('a', 0x00f5_8a28),
    ('y', 0x00ff_cb4d),
    ('w', 0x00ff_f3c4),
];
static FLAMES: LazyLock<[Arc<Frame>; 3]> = LazyLock::new(|| {
    [
        [
            "....o....", //
            "...oro...", //
            "...orro..", //
            "..orraro.", //
            ".oraaaro.", //
            ".oraayaro", //
            "oraayyaro", //
            "oraywyaro", //
            "orywwyro.", //
            ".oyywyo..", //
        ],
        [
            ".....o...", //
            "....oro..", //
            ".o..oro..", //
            "oro.oaro.", //
            "orroraro.", //
            "oraaayro.", //
            "oraayyaro", //
            "orayyyaro", //
            ".orywwyro", //
            "..oywyyo.", //
        ],
        [
            "...o.....", //
            "..oro....", //
            "..oro..o.", //
            ".orro.oro", //
            ".orarooro", //
            ".oraaarro", //
            "oraayyaro", //
            "orayywyro", //
            "orywwyro.", //
            ".oyywyo..", //
        ],
    ]
    .map(|rows| art(&rows, &FIRE))
});
/// Where the flames stand on the monitor: its two corners, clear of the face
/// between them, and one low on its casing. Each a step on in the loop.
const FIRES: [(i32, i32); 3] = [(9, -5), (36, -6), (24, 5)];
const FLAME_STEP_MS: u64 = 2 * FULL_TICK_MS;

/// What `times` failures in a row do to the monitor at `desk`.
fn smoke(
    desk: &Workplace,
    times: u32,
    beat: Beat,
    put: &mut impl FnMut(Option<(Span, PieceKind)>),
) {
    let (plume, art) = match times {
        SMOKING.. => (&COLUMN, &*CLOUDS),
        SMOULDERING.. => (&THIN, &*WISPS),
        _ => return,
    };
    for (part, nth) in (0..2).flat_map(|part| (0..plume.puffs).map(move |nth| (part, nth))) {
        let age = (beat.ms() + nth * plume.life_ms / plume.puffs) % plume.life_ms;
        let on = age as f32 / plume.life_ms as f32;
        let size = plume.sizes[(on * plume.sizes.len() as f32) as usize];
        let puff = &art[size][part];
        // It leaves straight up and leans further the higher it is.
        let side = if nth.is_multiple_of(2) { 1.0 } else { -1.0 };
        let x = plume.drift * on * on + side * plume.billow * (on / BILLOWED).min(1.0);
        let y = -plume.rise * on;
        let at = (
            VENT.0 + x.round() as i32 - i32::from(puff.width()) / 2,
            VENT.1 + y.round() as i32 - i32::from(puff.height()) / 2,
        );
        put(desk.lay(puff, at, false));
    }
    if times >= BURNING {
        for (nth, at) in FIRES.into_iter().enumerate() {
            let step = (beat.ms() / FLAME_STEP_MS) as usize + nth;
            put(desk.lay(&FLAMES[step % FLAMES.len()], at, true));
        }
    }
}

// --- cobwebs

/// How long a wait for nothing lasts before the first thread hangs, before the
/// corners fill, and before the web is whole and its spider moves in.
const STRAND_MS: u64 = 5 * MINUTE_MS;
const CORNERS_MS: u64 = 15 * MINUTE_MS;
const WHOLE_MS: u64 = 30 * MINUTE_MS;
/// How often a web grows between those.
const GROWS_MS: u64 = 5 * MINUTE_MS;

const SILK: Rgb = Rgb::from_u32(0x00e3_e6ef);
const SILK_DIM: Rgb = Rgb::from_u32(0x00a3_a8b8);

/// How long `own` has waited for nothing that can come, in ms.
fn idle_for(own: &AgentSignals, now: SystemTime) -> Option<u64> {
    let wait = own.wait.as_ref().filter(|wait| wait.idle)?;
    Some(epoch_ms(now).saturating_sub(wait.since_ms))
}

/// Lines drawn a pixel wide.
struct Loom(Frame);

impl Loom {
    fn new(w: u16, h: u16) -> Self {
        Self(Frame::from_pixels(
            w,
            h,
            vec![None; usize::from(w) * usize::from(h)],
        ))
    }

    fn thread(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), ink: Rgb) {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).round().max(1.0);
        for i in 0..=steps as u16 {
            let t = f32::from(i) / steps;
            let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
            let (x, y) = (x.round() as i32, y.round() as i32);
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
                && x < self.0.width()
                && y < self.0.height()
            {
                self.0.set(x, y, Some(ink));
            }
        }
    }

    /// A web's `rings` round `hub`, each a share of the way out along `spokes`,
    /// and the spokes over them.
    fn web(&mut self, hub: (f32, f32), spokes: &[(f32, f32)], rings: &[f32], closed: bool) {
        let on = |(x, y): (f32, f32), share: f32| {
            (hub.0 + (x - hub.0) * share, hub.1 + (y - hub.1) * share)
        };
        let pairs = spokes.iter().zip(spokes.iter().skip(1));
        let last = closed.then(|| spokes.last().zip(spokes.first())).flatten();
        for (&a, &b) in pairs.chain(last) {
            for &ring in rings {
                self.thread(on(a, ring), on(b, ring), SILK);
            }
        }
        for &end in spokes {
            self.thread(hub, end, SILK_DIM);
        }
        for &ring in rings {
            for &end in spokes {
                self.thread(on(end, ring), on(end, ring), SILK);
            }
        }
    }
}

/// A web in the top-east corner of a `size` square, its rings `size / 4`
/// apart.
fn corner_web(size: u16) -> Arc<Frame> {
    /// The turn between two spokes: four in a corner's quarter.
    const SPOKE: f32 = std::f32::consts::FRAC_PI_2 / 4.0;
    let mut loom = Loom::new(size, size);
    let far = f32::from(size - 1);
    let spokes: Vec<(f32, f32)> = (0..=4)
        .map(|i| {
            let (sin, cos) = libm::sincosf(SPOKE * f32::from(i as u8));
            (far - far * cos, far * sin)
        })
        .collect();
    loom.web((far, 0.0), &spokes, &[0.4, 0.7, 1.0], false);
    Arc::new(loom.0)
}

/// The corner webs from the first to the last they grow to, each beside its
/// mirror image.
static CORNER_WEBS: LazyLock<[[Arc<Frame>; 2]; 4]> = LazyLock::new(|| {
    [8, 11, 14, 17].map(|size| {
        let east = corner_web(size);
        let west = Arc::new(east.mirror_horizontal());
        [west, east]
    })
});

/// The size of a whole web: a monitor's face, corner to corner.
const WHOLE_WEB: (u16, u16) = (34, 17);
static WEB: LazyLock<Arc<Frame>> = LazyLock::new(|| {
    let mut loom = Loom::new(WHOLE_WEB.0, WHOLE_WEB.1);
    let (e, s) = (f32::from(WHOLE_WEB.0 - 1), f32::from(WHOLE_WEB.1 - 1));
    /// The web's half width and half height inside the frame it hangs in.
    const RADII: (f32, f32) = (13.0, 8.0);
    const SPOKES: usize = 8;
    let hub = (e * 0.54, s / 2.0);
    let on = |i: usize| {
        let (sin, cos) = libm::sincosf(std::f32::consts::TAU * i as f32 / SPOKES as f32);
        (hub.0 + RADII.0 * cos, hub.1 + RADII.1 * sin)
    };
    for corner in [(0.0, 0.0), (e, 0.0), (e, s), (0.0, s)] {
        loom.thread(hub, corner, SILK_DIM);
    }
    loom.web(
        hub,
        &std::array::from_fn::<_, SPOKES, _>(on),
        &[0.45, 0.95],
        true,
    );
    Arc::new(loom.0)
});

/// A slack thread `size` big, from its top-west corner to its bottom-east one.
fn slack(size: (u16, u16)) -> Arc<Frame> {
    /// How far the middle sags under the straight line, as a share of the
    /// height.
    const SAG: f32 = 0.45;
    let mut loom = Loom::new(size.0, size.1);
    let (e, s) = (f32::from(size.0 - 1), f32::from(size.1 - 1));
    let at = |t: f32| (e * t, (s * (t + SAG * 4.0 * t * (1.0 - t))).min(s));
    for i in 0..size.0 {
        let t = |i: u16| f32::from(i) / f32::from(size.0);
        loom.thread(at(t(i)), at(t(i + 1)), SILK);
    }
    Arc::new(loom.0)
}

/// The threads that hang first: from the monitor to the desk either side.
static STRANDS: LazyLock<[Arc<Frame>; 2]> = LazyLock::new(|| {
    let east = slack((12, 13));
    [Arc::new(east.mirror_horizontal()), east]
});

static SPIDER: LazyLock<Arc<Frame>> = LazyLock::new(|| {
    art(
        &[
            ".k.......k.", //
            "k.k.kkk.k.k", //
            "k..kmmmk..k", //
            ".kkmllmmkk.", //
            "...mmmmm...", //
            ".kkkmmmkkk.", //
            "k..kekek..k", //
            "k...kkk...k", //
            ".k.......k.", //
        ],
        &[
            ('k', 0x0012_0f1a),
            ('m', 0x006f_6590),
            ('l', 0x00b3_a9d0),
            ('e', 0x00ff_6a4d),
        ],
    )
});
/// A pixel of the thread the spider hangs by.
static THREAD: LazyLock<Vec<Arc<Frame>>> = LazyLock::new(|| {
    (1..=SPIDER_DROP.1 as u16)
        .map(|len| {
            Arc::new(Frame::from_pixels(
                1,
                len,
                vec![Some(SILK); usize::from(len)],
            ))
        })
        .collect()
});
/// The desk art's columns the spider's thread hangs down, off the monitor's
/// foot, on a desk facing the viewer and on one whose sitter hides its east,
/// and the row it starts on.
const SPIDER_X: (i32, i32) = (39, 15);
const SPIDER_Y: i32 = 14;
/// The shortest and longest its thread gets.
const SPIDER_DROP: (i32, i32) = (2, 15);
/// How long it hangs still at either end, and takes between them.
const SPIDER_REST_MS: u64 = 4_000;
const SPIDER_CLIMB_MS: u64 = 3_000;

/// How long the spider's thread is on `beat`.
fn spider_drop(beat: Beat) -> i32 {
    let leg = SPIDER_REST_MS + SPIDER_CLIMB_MS;
    let into = beat.ms() % (2 * leg);
    let moved = (into % leg).saturating_sub(SPIDER_REST_MS) as f32 / SPIDER_CLIMB_MS as f32;
    let eased = crate::anim::Easing::Smoothstep.apply(moved);
    let down = if into < leg { eased } else { 1.0 - eased };
    SPIDER_DROP.0 + ((SPIDER_DROP.1 - SPIDER_DROP.0) as f32 * down).round() as i32
}

/// The knee hole under a desk facing the viewer, the only room for a web below
/// its top: its west and east edge and its top row, on the desk's art.
const KNEE_HOLE: (i32, i32, i32) = (6, 38, 30);
/// The back of a desk chair, on the chair's art: its east edge and the row its
/// shoulders are on.
const CHAIR_BACK: (i32, i32) = (25, 2);

/// The webs a wait of `waited` ms has spun over `desk`.
fn webs(
    desk: &Workplace,
    waited: u64,
    view: &View<'_>,
    put: &mut impl FnMut(Option<(Span, PieceKind)>),
) {
    if waited < STRAND_MS {
        return;
    }
    let (west, east) = MONITOR;
    let strand = |i: usize| {
        let w = i32::from(STRANDS[i].width());
        if i == 0 { west - w + 1 } else { east - 1 }
    };
    put(desk.lay(&STRANDS[1], (strand(1), 2), false));
    if waited >= STRAND_MS + GROWS_MS {
        put(desk.lay(&STRANDS[0], (strand(0), 2), false));
    }
    if waited < CORNERS_MS {
        return;
    }
    let grown = ((waited - CORNERS_MS) / GROWS_MS) as usize;
    let web = &CORNER_WEBS[grown.min(CORNER_WEBS.len() - 1)];
    // Where the web fills the east corner of something that ends at column
    // `end`, under row `top`.
    let corner = |end: i32, top: i32| (end - i32::from(web[1].width()), top);
    if waited >= WHOLE_MS {
        put(desk.lay(&WEB, (west, 0), false));
        let drop = spider_drop(view.timing.beat);
        let x = if desk.facing == Facing::North {
            SPIDER_X.1
        } else {
            SPIDER_X.0
        };
        let y = SPIDER_Y;
        put(desk.lay(&THREAD[drop as usize - 1], (x, y), false));
        let half = i32::from(SPIDER.width()) / 2;
        put(desk.lay(&SPIDER, (x - half, y + drop), false));
    } else {
        put(desk.lay(&web[1], corner(east, 1), false));
    }
    if desk.facing == Facing::North {
        put(chair_web(
            desk,
            web,
            corner(CHAIR_BACK.0, CHAIR_BACK.1),
            view,
        ));
    } else {
        let (x0, x1, top) = KNEE_HOLE;
        // As deep as the hole and no deeper.
        let [west_web, east_web] = &CORNER_WEBS[0];
        put(desk.lay(west_web, (x0, top), false));
        if grown > 0 {
            let x = x1 - i32::from(east_web.width());
            put(desk.lay(east_web, (x, top), false));
        }
    }
}

/// The `web` on the chair at `desk`, at `(x, y)` of the chair's art.
fn chair_web(
    desk: &Workplace,
    web: &[Arc<Frame>; 2],
    (x, y): (i32, i32),
    view: &View<'_>,
) -> Option<(Span, PieceKind)> {
    let home = desk.home;
    let inner = view.office.layout.inner;
    let chair = crate::layout::desk_chair_top_left(home.at, home.facing, inner)?;
    Stamp::piece(
        &web[1],
        (px(chair.x) + x, px(chair.y) + y),
        (
            crate::layout::desk_chair_sort_row(home.at, home.facing),
            Layer::Over,
        ),
        false,
    )
}

// --- the alarm

/// Whether somebody on this floor has needed the user for long.
fn alarmed(frame: &SimFrame, now: SystemTime) -> bool {
    let now = epoch_ms(now);
    frame
        .agents
        .iter()
        .filter_map(|agent| frame.signals.agents.get(&agent.agent_id))
        .any(|own| {
            let waits = own.wait.as_ref().is_some_and(|wait| {
                wait.kind == WaitKind::User && now.saturating_sub(wait.since_ms) >= ALARM_WAIT_MS
            });
            waits || own.failing.as_ref().is_some_and(|f| f.times >= BURNING)
        })
}

/// The light the alarm throws over the room, while it is on.
pub(crate) fn alarm_wash(
    frame: &SimFrame,
    layout: &SceneLayout,
    timing: Timing,
) -> Option<crate::lighting::Emitter> {
    if !alarmed(frame, timing.now) {
        return None;
    }
    let at = beacons(layout).next()?;
    Some(crate::lighting::alarm_wash(at, timing.beat))
}

/// The room a beacon takes on the wall, in layout units, and how far it hangs
/// under the wall's top.
const BEACON: (u16, u16) = (4, 4);
const BEACON_TOP: u16 = 2;
/// The most beacons a wall takes.
const BEACONS: usize = 2;

/// Where the alarm's beacons hang, each its middle: on the posts between the
/// windows, from the door west, clear of the board and of whatever hangs there.
fn beacons(layout: &SceneLayout) -> impl Iterator<Item = Point> + '_ {
    let top = layout.inner.y + BEACON_TOP;
    let (board, _) = layout.board_panel_for(crate::look::WorldText::BakedLarge);
    let ends: Vec<u16> = layout.window_bays().map(|bay| bay.span().end).collect();
    let starts =
        (layout.window_bays().skip(1).map(|bay| bay.x)).chain(std::iter::once(layout.door.x));
    let posts: Vec<(u16, u16)> = ends.into_iter().zip(starts).collect();
    posts
        .into_iter()
        .rev()
        .map(move |(west, east)| Bounds {
            x: (west + east).saturating_sub(BEACON.0) / 2,
            y: top,
            width: BEACON.0,
            height: BEACON.1,
        })
        .filter(move |at| {
            !at.overlaps(board)
                && !layout
                    .fixtures()
                    .filter(|f| f.kind != FixtureKind::NeonSign)
                    .any(|f| f.visual.overlaps(*at))
        })
        .take(BEACONS)
        .map(|at| Point {
            x: at.x + at.width / 2,
            y: at.y + at.height / 2,
        })
}

const LAMP: [&str; 13] = [
    ".....oooo.....", //
    "...oorrrroo...", //
    "..orlhhrrrro..", //
    ".orlhhrrrrrdo.", //
    ".orlhrrrrrrdo.", //
    ".orhhrrrrrrdo.", //
    ".orrrrrrrrddo.", //
    ".orrrrrrrdddo.", //
    "oooooooooooooo", //
    "ogggggggggggso", //
    "ogssssssssssso", //
    ".osssssssssso.", //
    "..oooooooooo..", //
];
/// The lamp's glass at each of the alarm's levels, dimmest first: its shade,
/// its colour, its light and its glint.
const GLASS: [[u32; 4]; 4] = [
    [0x005e_161c, 0x0084_1f24, 0x00a4_3030, 0x00bf_4c44],
    [0x0082_1d20, 0x00b0_2a2a, 0x00cf_4038, 0x00e4_6a58],
    [0x00a8_2624, 0x00dc_3a30, 0x00f2_5e48, 0x00ff_9a7e],
    [0x00cf_332a, 0x00ff_5340, 0x00ff_8464, 0x00ff_d6c0],
];
static LAMPS: LazyLock<[Arc<Frame>; GLASS.len()]> = LazyLock::new(|| {
    GLASS.map(|[shade, glass, light, glint]| {
        art(
            &LAMP,
            &[
                OUTLINE,
                ('d', shade),
                ('r', glass),
                ('h', light),
                ('l', glint),
                ('g', 0x008a_8f9e),
                ('s', 0x005c_606c),
            ],
        )
    })
});

/// The beacon round `at`, `lit` levels bright.
fn beacon(at: Point, lit: usize) -> Option<(Span, PieceKind)> {
    let art = &LAMPS[lit.min(LAMPS.len() - 1)];
    let at = (
        px(at.x) - i32::from(art.width()) / 2,
        px(at.y) - i32::from(art.height()) / 2,
    );
    Stamp::piece(art, at, (0, Layer::Over), true)
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Duration;

    use pixtuoid_core::AgentId;
    use pixtuoid_core::signals::{Failing, Wait};

    use super::*;
    use crate::anim::Motion;
    use crate::display::compose::tests::{empty_frame, lively_office};
    use crate::pack::{OfficeArt, Piece};
    use crate::render_scale::RenderScale;

    pub(in crate::signals) const NOW_MS: u64 = 1_800_000_000_000;

    pub(in crate::signals) fn at(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
    }

    /// An office with somebody idle at each of its first `people` desks.
    pub(in crate::signals) struct Staged {
        layout: SceneLayout,
        pack: OfficeArt,
        pub(in crate::signals) frame: SimFrame,
    }

    impl Staged {
        pub(in crate::signals) fn new(people: usize) -> Self {
            let layout = lively_office();
            let mut frame = empty_frame(&layout);
            for (n, &home) in layout.home_desks.iter().enumerate().take(people) {
                let mut slot = crate::character::test_support::make_slot(
                    AgentId::from_transcript_path(&format!("/{n}.jsonl")),
                    ActivityState::Idle,
                );
                let index = FloorLocalDeskIndex(n);
                slot.desk = Some(pixtuoid_core::state::FloorDesk { floor: 0, index });
                frame.agents.push(slot);
                frame.characters.push(CharacterPlacement {
                    agent_idx: n,
                    sort_row: home.at.y,
                    anim_name: if home.facing == Facing::North {
                        Piece::SeatedBack
                    } else {
                        Piece::Seated
                    },
                    frame_idx: 0,
                    top_left: home.at,
                    label_anchor: home.at,
                    flip_x: false,
                    glow: crate::sim::CharacterGlow::None,
                    effects: Vec::new(),
                    breathes: true,
                    seat_desk: Some(home),
                    seated: true,
                });
            }
            Self {
                layout,
                pack: crate::pack::test_office(),
                frame,
            }
        }

        pub(in crate::signals) fn id(&self, n: usize) -> AgentId {
            self.frame.agents[n].agent_id
        }

        /// What `family` queues at `now`.
        pub(in crate::signals) fn drawn(
            &self,
            family: fn(&View<'_>, &mut Vec<(Span, PieceKind)>),
            now: u64,
        ) -> Vec<(Span, PieceKind)> {
            let view = View {
                frame: &self.frame,
                office: Office {
                    layout: &self.layout,
                    pack: &self.pack,
                    theme: &crate::theme::NORMAL,
                    scale: RenderScale::new(DENSITY).expect("nonzero"),
                },
                timing: Motion::Full.timing(at(now)),
            };
            let mut order = Vec::new();
            family(&view, &mut order);
            order
        }

        /// How many pieces the marks take with `own` said of the first agent.
        fn marks(&mut self, own: AgentSignals) -> usize {
            self.frame.signals = Arc::new(Signals {
                agents: [(self.id(0), own)].into(),
                ..Default::default()
            });
            self.drawn(push, NOW_MS).len()
        }
    }

    fn waits(kind: WaitKind, for_ms: u64, idle: bool) -> AgentSignals {
        AgentSignals {
            wait: Some(Wait {
                kind,
                since_ms: NOW_MS - for_ms,
                idle,
            }),
            ..Default::default()
        }
    }

    fn fails(times: u32) -> AgentSignals {
        AgentSignals {
            failing: Some(Failing {
                times,
                since_ms: NOW_MS,
            }),
            ..Default::default()
        }
    }

    /// A slot that requires action as well, whose own mark is drawn without
    /// any signals.
    #[test]
    fn an_office_without_signals_draws_nothing() {
        let mut office = Staged::new(1);
        office.frame.agents[0].state = ActivityState::RequiresAction { reason: None };
        assert!(office.drawn(push, NOW_MS).is_empty());
        assert!(
            alarm_wash(
                &office.frame,
                &office.layout,
                Motion::Full.timing(at(NOW_MS))
            )
            .is_none()
        );
    }

    #[test]
    fn an_agent_on_another_floor_marks_nothing_here() {
        let mut office = Staged::new(1);
        let elsewhere = AgentId::from_transcript_path("/elsewhere.jsonl");
        office.frame.signals = Arc::new(Signals {
            agents: [(elsewhere, waits(WaitKind::User, ALARM_WAIT_MS, true))].into(),
            ..Default::default()
        });
        assert!(office.drawn(push, NOW_MS).is_empty());
    }

    #[test]
    fn webs_grow_with_the_wait_and_go_with_it() {
        let mut office = Staged::new(1);
        let mut spun = |for_ms, idle| office.marks(waits(WaitKind::Job, for_ms, idle));
        assert_eq!(spun(STRAND_MS - 1, true), 0);
        let grown = [STRAND_MS, CORNERS_MS, WHOLE_MS].map(|ms| spun(ms, true));
        assert!(
            grown[0] > 0 && grown.is_sorted_by(|a, b| a < b),
            "{grown:?}"
        );
        assert_eq!(spun(WHOLE_MS, false), 0, "a wait something can end");
        assert_eq!(office.marks(AgentSignals::default()), 0, "the wait ended");
    }

    /// The webs are the desk's: they hang there with nobody in the chair.
    #[test]
    fn webs_stay_when_the_agent_walks_off() {
        let mut office = Staged::new(1);
        let seated = office.marks(waits(WaitKind::Agent, WHOLE_MS, true));
        office.frame.characters.clear();
        assert_eq!(office.drawn(push, NOW_MS).len(), seated);
    }

    #[test]
    fn smoke_thickens_and_catches_fire_with_the_failures() {
        let mut office = Staged::new(1);
        let mut puffs = |times| office.marks(fails(times));
        assert_eq!(puffs(SMOULDERING - 1), 0);
        assert!(0 < puffs(SMOULDERING) && puffs(SMOULDERING) < puffs(SMOKING));
        assert!(puffs(BURNING) > puffs(BURNING - 1));
    }

    #[test]
    fn only_a_wait_for_the_user_raises_the_hand() {
        let mut office = Staged::new(1);
        assert_eq!(office.marks(waits(WaitKind::User, 1, false)), 1);
        assert_eq!(office.marks(waits(WaitKind::Job, 1, false)), 0);
    }

    /// The hand is the agent's: up in the skin and shirt its figure has, and
    /// off the figure while it is up.
    #[test]
    fn a_raised_arm_leaves_its_figure() {
        let office = Staged::new(1);
        let agent = &office.frame.agents[0];
        let pose = crate::character::SpritePose::of(
            &office.frame.characters[0],
            agent,
            &crate::theme::NORMAL,
        );
        let drawn = |pose| {
            let scale = RenderScale::new(DENSITY).expect("nonzero");
            let mut cache = crate::frame_cache::FrameCache::new();
            let frame =
                crate::character::character_frame(pose, agent, &office.pack, scale, &mut cache);
            frame.frame.as_slice().iter().flatten().count()
        };
        let up = pose.hand_up().expect("a sitter raises it");
        assert!(drawn(up) < drawn(pose));
        let (arm, _) =
            crate::character::arm::raised(agent, up.anim_name, false, 0).expect("an arm");
        let worn = crate::character::agent_overrides(agent, None);
        for key in [crate::character::SHIRT_KEY, crate::character::SKIN_KEY] {
            let colour = worn.iter().find(|(k, _)| *k == key).expect("worn").1;
            assert!(arm.as_slice().contains(&colour), "{key}");
        }
        let walking = crate::character::SpritePose {
            anim_name: Piece::Walking,
            ..pose
        };
        assert!(walking.hand_up().is_none());
    }

    #[test]
    fn the_hand_waves_wider_once_the_wait_is_long() {
        let mut office = Staged::new(1);
        let mut reach = |for_ms| {
            office.marks(waits(WaitKind::User, for_ms, false));
            let mut cells: Vec<_> = (0..WIDE.len() as u64)
                .map(|step| NOW_MS + step * WAVE_STEP_MS)
                .map(|now| {
                    let PieceKind::Stamp(stamp) = &office.drawn(push, now)[0].1 else {
                        panic!("a stamp");
                    };
                    let row = usize::from(stamp.art.width());
                    let hand = stamp.art.as_slice()[row..2 * row].iter();
                    hand.take_while(|px| px.is_none()).count()
                })
                .collect();
            cells.sort_unstable();
            cells[cells.len() - 1] - cells[0]
        };
        assert!(reach(IMPATIENT_MS) > reach(MINUTE_MS / 2));
    }

    #[test]
    fn sweat_drips_over_its_strain_and_faster_near_the_top() {
        let mut office = Staged::new(1);
        let mut drops = |strain| {
            office.marks(AgentSignals {
                strain,
                ..Default::default()
            });
            let beats = (0..MINUTE_MS).step_by(FULL_TICK_MS as usize);
            let wet: Vec<bool> = beats
                .map(|ms| !office.drawn(push, NOW_MS + ms).is_empty())
                .collect();
            wet.windows(2).filter(|w| !w[0] && w[1]).count()
        };
        assert_eq!(drops(SWEATY), 0);
        let (some, many) = (drops(SWEATY + 1), drops(FULL_STRAIN));
        assert!(0 < some && some < many, "{some} then {many}");
    }

    #[test]
    fn the_alarm_lights_only_for_a_long_wait_or_a_fire() {
        let mut office = Staged::new(1);
        let mut lit = |own| {
            office.marks(own);
            let timing = Motion::Full.timing(at(NOW_MS));
            alarm_wash(&office.frame, &office.layout, timing).is_some()
        };
        assert!(!lit(waits(WaitKind::User, ALARM_WAIT_MS - 1, false)));
        assert!(lit(waits(WaitKind::User, ALARM_WAIT_MS, false)));
        assert!(!lit(waits(WaitKind::Agent, WHOLE_MS, false)));
        assert!(!lit(fails(BURNING - 1)));
        assert!(lit(fails(BURNING)));
    }

    /// The pulse is slow and shallow, and one even glow at rest.
    #[test]
    fn the_alarm_never_strobes() {
        let level = |motion: Motion, ms: u64| {
            crate::lighting::alarm_wash(Point { x: 0, y: 0 }, motion.beat(at(ms))).strength
        };
        let samples = |motion| {
            (0..MINUTE_MS)
                .step_by(FULL_TICK_MS as usize)
                .map(move |ms| (ms, level(motion, ms)))
        };
        assert!(crate::anim::most_flashes_in_a_second(samples(Motion::Full)) <= 1);
        let still: Vec<f32> = samples(Motion::Still).map(|(_, level)| level).collect();
        assert!(still.windows(2).all(|w| w[0] == w[1]) && still[0] > 0.0);
    }
}
