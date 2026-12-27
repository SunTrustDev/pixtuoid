//! The people of the building at their desks: the office's own figures, whole
//! or at half size, and what each is doing.

use std::collections::HashMap;

use pixtuoid_core::signals::AgentSignals;
use pixtuoid_core::{AgentId, AgentSlot, SceneState};

use super::ink::{LINE, Rect, boxed, dot, drawn, fill, greyed, outlined, stamp, trimmed};
use super::plan::Stature;
use super::turn::Turn;
use crate::character::{SHIRT_KEY, SKIN_KEY, SpritePose, agent_overrides, work_glow_tint};
use crate::pack::{OfficeArt, Piece};
use crate::signals::art;
use crate::sprite::{Frame, Rgb, RgbBuffer};
use crate::theme::Theme;

/// What an agent is seen doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    /// At work, its screen lit in its tool's glow.
    Works(Rgb),
    /// Up and waiting for a job, a helper or a message that will come.
    Waits,
    /// Waiting for something nothing known can end.
    Forgotten,
    /// Asleep: it has nothing to do.
    Sleeps,
    /// Its hand up for the user.
    Asks,
    /// Done, and up for what the user says next.
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mood {
    pub(super) act: Act,
    /// Its calls fail one after the other.
    pub(super) failing: bool,
    /// They fail for so long that it won't get out by itself.
    pub(super) lost: bool,
}

/// The calls failed in a row that make one lost.
const LOST_FROM: u32 = 4;

impl Mood {
    pub(super) fn of(
        agent: &AgentSlot,
        signals: Option<&AgentSignals>,
        theme: &Theme,
        ms: u64,
    ) -> Self {
        let wait = signals.and_then(|s| s.wait.as_ref());
        let turn = Turn::of(agent, signals, ms);
        let act = match (wait, work_glow_tint(agent, &theme.tool_glow)) {
            _ if turn.is_some_and(|turn| turn.asks) => Act::Asks,
            (Some(wait), _) if wait.idle => Act::Forgotten,
            (Some(_), _) => Act::Waits,
            (None, Some(glow)) => Act::Works(glow),
            (None, None) if turn.is_some() => Act::Done,
            (None, None) => Act::Sleeps,
        };
        let failing = signals.and_then(|s| s.failing.as_ref());
        Self {
            act,
            failing: failing.is_some(),
            lost: failing.is_some_and(|f| f.times >= LOST_FROM),
        }
    }

    /// Whether somebody has to look at it, short of answering it.
    pub(super) fn stuck(self) -> bool {
        self.act == Act::Forgotten || (self.lost && !matches!(self.act, Act::Asks | Act::Done))
    }
}

/// How each [`Stature`] is put together, in pixels from the desk's west edge
/// and up from the floor.
struct Build {
    /// Where the figure's canvas starts.
    figure_x: i32,
    /// How far over the floor a sitter's foot is, hidden by the desk.
    lap: i32,
    desk_h: i32,
    /// The desk's columns.
    desk_w: i32,
    /// The screen's box from the desk's west edge, up from its top.
    screen: (i32, i32, i32),
    /// The hands' columns on the desk, and a hand's side.
    hands: (i32, i32, i32),
    /// The raised arm's column, its width and how far over the floor it goes.
    arm: (i32, i32, i32),
}

const FULL: Build = Build {
    figure_x: -5,
    lap: 5,
    desk_h: 9,
    desk_w: 38,
    screen: (23, 14, 11),
    hands: (5, 15, 3),
    arm: (-3, 5, 34),
};

const HALF: Build = Build {
    figure_x: -2,
    lap: 3,
    desk_h: 6,
    desk_w: 22,
    screen: (13, 8, 7),
    hands: (3, 8, 2),
    arm: (-2, 3, 21),
};

impl Stature {
    fn build(self) -> &'static Build {
        match self {
            Self::Full => &FULL,
            Self::Half => &HALF,
        }
    }

    /// The middle of its screen's top edge from its desk's west edge and up
    /// from the floor, where smoke rises.
    pub(super) fn vent(self) -> (i32, i32) {
        let b = self.build();
        (b.screen.0 + b.screen.1 / 2, b.desk_h + b.screen.2)
    }

    /// The middle of its desk before its sitter, likewise, where notes leave
    /// and land: under every face and name of the storey.
    pub(super) fn tray(self) -> (i32, i32) {
        match self {
            Self::Full => (11, 5),
            Self::Half => (6, 3),
        }
    }
}

/// How far a forgotten agent's colours have gone.
const DUST: f32 = 0.85;
/// How far the wood of its desk has.
const DESK_DUST: f32 = 0.7;
/// How long a hand holds before the other goes down on the keys.
const KEYS_MS: u64 = 250;
/// How long a raised hand leans one way.
const WAVE_MS: u64 = 500;
/// How long a waiting screen's dots take a step, and how many there are.
const DOTS_MS: u64 = 500;
const DOTS: u64 = 3;
/// How long a line of a working screen stays before it scrolls.
const SCROLL_MS: u64 = 375;
/// How long a `Z` takes to rise, a step of a pixel at a time.
const SNORE_MS: u64 = 3_000;

const SCREEN_DARK: Rgb = Rgb::from_u32(0x1c_2432);
const SCREEN_WAIT: Rgb = Rgb::from_u32(0x2c_4668);
const SCREEN_WAIT_DOT: Rgb = Rgb::from_u32(0x9c_c4ec);
const SCREEN_FAIL: Rgb = Rgb::from_u32(0xd8_3a34);
/// The screen of one who waits for the user.
const SCREEN_CALL: Rgb = Rgb::from_u32(0xff_c23c);
const SCREEN_CASE: Rgb = Rgb::from_u32(0x4a_5064);
const COBWEB: Rgb = Rgb::from_u32(0xdc_dce4);
const SNORE: Rgb = Rgb::from_u32(0xc4_c8dc);
const STAR_INKS: &[(char, u32)] = &[('o', 0x005a_3a10), ('y', 0x00ff_d23c), ('w', 0x00ff_f2a8)];

const STAR_FULL: &[&str] = &[
    "....o....",
    "...oyo...",
    "oooywyooo",
    "oywyyyyyo",
    ".oyyyyyo.",
    ".oyyoyyo.",
    ".oyo.oyo.",
    "..o...o..",
];
const STAR_HALF: &[&str] = &["..y..", "yywyy", ".yyy.", ".y.y."];

/// A quarter of a web, spun from its corner at the top right.
const WEB_FULL: &[&str] = &[
    "ww.wwwwwwwwwwwww",
    "...w....w.....ww",
    "....w...w....w.w",
    ".....wwww...w..w",
    "......w..www...w",
    ".......w..w.w..w",
    "........ww...www",
    ".........w..w..w",
    "..........ww...w",
    "...........w.w.w",
    "............ww.w",
    ".............w.w",
    "..............ww",
];
const WEB_HALF: &[&str] = &[
    "w.wwwwwww",
    "..w..w.ww",
    "...www..w",
    "....w.www",
    ".....w..w",
    "......w.w",
    ".......ww",
];

/// A pose the office draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pose {
    Up,
    Asleep,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Key {
    agent: AgentId,
    /// What a folder learnt late changes: the shirt.
    shirt: Option<Rgb>,
    pose: Pose,
    dusty: bool,
    stature: Stature,
}

/// The figures drawn so far, and the small art every desk shares.
#[derive(Debug)]
pub(super) struct People {
    figures: HashMap<Key, Frame>,
    stars: [std::sync::Arc<Frame>; 2],
    webs: [std::sync::Arc<Frame>; 2],
}

/// How many figures an agent may leave behind before those of agents gone are
/// dropped: every pose, dusty and not, at both statures.
const FIGURES_EACH: usize = 8;

/// One agent at its desk.
pub(super) struct Sitter<'a> {
    pub(super) agent: &'a AgentSlot,
    pub(super) mood: Mood,
    pub(super) stature: Stature,
    /// Its desk's west edge, and the floor's row.
    pub(super) at: (i32, i32),
}

impl People {
    pub(super) fn new() -> Self {
        let web = [(
            'w',
            (u32::from(COBWEB.r) << 16) | (u32::from(COBWEB.g) << 8) | u32::from(COBWEB.b),
        )];
        Self {
            figures: HashMap::new(),
            stars: [art(STAR_FULL, STAR_INKS), art(STAR_HALF, STAR_INKS)],
            webs: [art(WEB_FULL, &web), art(WEB_HALF, &web)],
        }
    }

    /// Drop the figures of agents gone.
    pub(super) fn evict(&mut self, scene: &SceneState) {
        if self.figures.len() > scene.agents.len() * FIGURES_EACH {
            (self.figures).retain(|key, _| scene.agents.contains_key(&key.agent));
        }
    }

    fn figure(&mut self, pack: &OfficeArt, sitter: &Sitter<'_>, pose: Pose) -> &Frame {
        let dusty = sitter.mood.act == Act::Forgotten;
        let agent = sitter.agent;
        let key = Key {
            agent: agent.agent_id,
            shirt: ink_of(agent, SHIRT_KEY),
            pose,
            dusty,
            stature: sitter.stature,
        };
        self.figures.entry(key).or_insert_with(|| {
            let piece = match pose {
                Pose::Up => Piece::Seated,
                Pose::Asleep => Piece::SeatedSleeping,
            };
            let pose = SpritePose {
                anim_name: piece,
                frame_idx: 0,
                flip_x: false,
                glow_tint: None,
                arm_up: false,
            };
            let (whole, _) = pack.figure(agent, pose);
            let line = pack.inner().character_outline();
            let sized = match sitter.stature {
                Stature::Full => trimmed(&whole),
                Stature::Half => trimmed(&halved(&whole, line)),
            };
            if !dusty {
                return sized;
            }
            let pixels = (sized.as_slice().iter())
                .map(|px| px.map(|c| greyed(c, DUST)))
                .collect();
            Frame::from_pixels(sized.width(), sized.height(), pixels)
        })
    }

    /// `sitter` at its desk at `ms`.
    pub(super) fn draw(
        &mut self,
        buf: &mut RgbBuffer,
        (pack, theme): (&OfficeArt, &Theme),
        sitter: &Sitter<'_>,
        ms: u64,
    ) {
        let b = sitter.stature.build();
        let (x, floor) = sitter.at;
        let Mood { act, failing, .. } = sitter.mood;
        let asleep = act == Act::Sleeps;
        let pose = if asleep { Pose::Asleep } else { Pose::Up };
        // Nobody's clock ticks with their neighbour's.
        let ms = ms + sitter.agent.agent_id.raw() % SNORE_MS;

        let figure = self.figure(pack, sitter, pose);
        let at = (x + b.figure_x, floor - b.lap - i32::from(figure.height()));
        stamp(buf, figure, at);
        desk(buf, theme, sitter);
        let top = floor - b.desk_h;
        let ink = |key| ink_of(sitter.agent, key).unwrap_or(LINE);
        if act == Act::Asks {
            let lean = i32::from((ms / WAVE_MS).is_multiple_of(2));
            raised_arm(buf, b, (x, floor), lean, (ink(SHIRT_KEY), ink(SKIN_KEY)));
        }
        if let Act::Works(_) = act {
            let left_down = (ms / KEYS_MS).is_multiple_of(2);
            let (left, right, side) = b.hands;
            for (hand, down) in [(left, left_down), (right, !left_down)] {
                let y = top - side + i32::from(down);
                boxed(
                    buf,
                    Rect::new(x + hand - 1, y - 1, side + 2, side + 2),
                    ink(SKIN_KEY),
                );
            }
        }
        screen(buf, b, (x, top), (act, failing), ms);
        let of = usize::from(sitter.stature == Stature::Half);
        if act == Act::Forgotten {
            let web = &self.webs[of];
            let (sx, sw, sh) = b.screen;
            let at = (
                x + sx + sw - i32::from(web.width()),
                top - sh - i32::from(web.height()) / 2,
            );
            stamp(buf, web, at);
        }
        if sitter.agent.parent_id.is_none() {
            let star = &self.stars[of];
            let at = (
                x + b.screen.0 / 2 - i32::from(star.width()) / 2,
                floor - i32::midpoint(b.desk_h, i32::from(star.height())),
            );
            stamp(buf, star, at);
        }
        if asleep {
            snore(buf, sitter.stature, (x, floor), ms);
        }
    }
}

fn ink_of(agent: &AgentSlot, key: char) -> Option<Rgb> {
    (agent_overrides(agent, None).iter())
        .find(|(k, _)| *k == key)
        .and_then(|(_, ink)| *ink)
}

fn desk(buf: &mut RgbBuffer, theme: &Theme, sitter: &Sitter<'_>) {
    let b = sitter.stature.build();
    let (x, floor) = sitter.at;
    let wood = |c: Rgb| {
        if sitter.mood.act == Act::Forgotten {
            greyed(c, DESK_DUST)
        } else {
            c
        }
    };
    let front = Rect::new(x, floor - b.desk_h, b.desk_w, b.desk_h);
    boxed(buf, front, wood(theme.furniture.wood_top));
    let lit = Rect {
        h: 1,
        ..front.inset(1)
    };
    fill(buf, lit, wood(theme.furniture.wood_top.ramp(2)));
    let foot = Rect {
        y: floor - 2,
        h: 1,
        ..front.inset(1)
    };
    fill(buf, foot, wood(theme.furniture.wood_trim));
}

fn raised_arm(
    buf: &mut RgbBuffer,
    b: &Build,
    (x, floor): (i32, i32),
    lean: i32,
    (shirt, skin): (Rgb, Rgb),
) {
    let (dx, w, reach) = b.arm;
    let top = floor - reach;
    let sleeve = Rect::new(x + dx, top + w, w, reach - w - b.desk_h - w / 2);
    boxed(buf, sleeve, shirt);
    boxed(buf, Rect::new(x + dx - lean, top, w + 1, w + 1), skin);
}

/// The screen on a desk whose top's west end is at `(x, top)`.
fn screen(
    buf: &mut RgbBuffer,
    b: &Build,
    (x, top): (i32, i32),
    (act, failing): (Act, bool),
    ms: u64,
) {
    let (dx, w, h) = b.screen;
    let case = Rect::new(x + dx, top - h, w, h - 1);
    fill(buf, Rect::new(case.x + w / 2 - 2, top - 2, 4, 2), LINE);
    boxed(buf, case, SCREEN_CASE);
    let glass = case.inset(if h > HALF.screen.2 { 2 } else { 1 });
    let lit = match act {
        _ if failing => SCREEN_FAIL,
        Act::Works(glow) => glow,
        Act::Asks | Act::Done => SCREEN_CALL,
        Act::Waits => SCREEN_WAIT,
        Act::Forgotten | Act::Sleeps => SCREEN_DARK,
    };
    fill(buf, glass, lit);
    match act {
        Act::Works(_) => {
            // Lines of work, each its own length, scrolling up.
            let first = ms / SCROLL_MS;
            for (nth, y) in (glass.y + 1..glass.bottom()).step_by(2).enumerate() {
                let line = first + u64::try_from(nth).unwrap_or(0);
                let hash = crate::splitmix_draw(line, 1) % 3;
                let len = glass.w - 2 - i32::try_from(hash).unwrap_or(0) * glass.w / 5;
                let ink = lit.ramp(if failing { 4 } else { -5 });
                fill(buf, Rect::new(glass.x + 1, y, len, 1), ink);
            }
        }
        Act::Waits => {
            let on = ms / DOTS_MS % (DOTS + 1);
            let side = if glass.h > 5 { 2 } else { 1 };
            for nth in 0..i32::try_from(on).unwrap_or(0) {
                let at = Rect::new(
                    glass.x + 1 + nth * (side + 1),
                    glass.y + glass.h / 2 - side / 2,
                    side,
                    side,
                );
                fill(buf, at, SCREEN_WAIT_DOT);
            }
        }
        Act::Done => {
            // A tick: its work is done.
            let (x, y) = (glass.x + glass.w / 2, glass.bottom() - 2);
            let long = if glass.h > 5 { 4 } else { 3 };
            for (dx, up) in [(-2, 1), (-1, 0)]
                .into_iter()
                .chain((0..long).map(|i| (i, i)))
            {
                fill(buf, Rect::new(x + dx - 1, y - up, 2, 1), LINE);
            }
        }
        Act::Asks => {
            let mark = Rect::new(glass.x + glass.w / 2 - 1, glass.y + 1, 2, glass.h - 4);
            fill(buf, mark, LINE);
            let dot = Rect::new(mark.x, glass.bottom() - 2, 2, 1);
            fill(buf, dot, LINE);
        }
        Act::Forgotten | Act::Sleeps => {}
    }
}

/// Two `Z`s rising off a sleeper's head.
fn snore(buf: &mut RgbBuffer, stature: Stature, (x, floor): (i32, i32), ms: u64) {
    let (hx, _) = stature.tray();
    let (from, rise, sides) = match stature {
        Stature::Full => (24, 9, [6, 4]),
        Stature::Half => (14, 5, [4, 3]),
    };
    for (nth, side) in (0..).zip(sides) {
        let at = (ms + nth * SNORE_MS / 2) % SNORE_MS;
        let up = i32::try_from(at * rise / SNORE_MS).unwrap_or(0);
        let (left, top) = (x + hx + 1 + up / 2 + side, floor - from - up - side / 2);
        for i in 0..side {
            dot(buf, left + i, top, SNORE);
            dot(buf, left + side - 1 - i, top + i, SNORE);
            dot(buf, left + i, top + side - 1, SNORE);
        }
    }
}

/// `art` at half its size: each two by two in the colour most of it has, its
/// `line` left out and drawn round what remains, a pixel thick again.
fn halved(art: &Frame, line: Rgb) -> Frame {
    let (w, h) = (i32::from(art.width()), i32::from(art.height()));
    let bare = drawn((w / 2, h / 2), |x, y| {
        let four: Vec<Rgb> = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .filter_map(|(dx, dy)| {
                let x = u16::try_from(2 * x + dx).ok()?;
                // From the foot up, so a figure of any height keeps its pixels.
                let y = u16::try_from(h % 2 + 2 * y + dy).ok()?;
                art.get(x, y).copied().flatten()
            })
            .collect();
        let inked = four.iter().filter(|c| **c != line).count();
        if inked < 2 {
            // The line within a figure, as a cap's over its hair.
            return (four.len() == 4).then_some(line);
        }
        (four.iter().filter(|c| **c != line))
            .max_by_key(|c| four.iter().filter(|other| other == c).count())
            .copied()
    });
    outlined(&bare, line)
}
