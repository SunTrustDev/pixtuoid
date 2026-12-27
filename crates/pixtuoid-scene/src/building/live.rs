//! What of the building moves besides its people: the alarms, the smoke, the
//! notes flying between desks, the elevator, the roof, the server room and
//! the monsters on its walls.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use pixtuoid_core::signals::{Bug, Run, RunKind, Signals, WinKind};
use pixtuoid_core::{AgentId, SceneState};

use super::ink::{
    GLYPH_W, LINE, LINE_H, Rect, boxed, drawn, fill, outlined, ring, stamp, text_w, write,
};
use super::plan::{
    ALARM_W, BAND_H, BASEMENT_H, MORE_W, Plan, Room, SHAFT_W, SLAB_H, Stature, hue_of,
};
use crate::anim::Easing;
use crate::signals::art;
use crate::sprite::{Frame, Rgb, RgbBuffer};
use crate::theme::Theme;

/// What the user has to answer.
const ALARM: Rgb = Rgb::from_u32(0xff_dc28);
const ALARM_HOT: Rgb = Rgb::from_u32(0xff_f8c0);
/// What is stuck, answered by nobody.
const STUCK: Rgb = Rgb::from_u32(0xff_8a5c);
const WORKING: Rgb = Rgb::from_u32(0x6c_e88c);
/// A count of none.
const NOBODY: Rgb = Rgb::from_u32(0x8a_90a4);
const SELECTED: Rgb = Rgb::from_u32(0xff_ffff);

/// One pulse of an alarm: slow, so it calls without flashing.
const PULSE_MS: u64 = 1_200;

/// How far into its pulse an alarm is at `ms`, 0 to 1 and back.
fn pulse(ms: u64) -> f32 {
    let t = (ms % PULSE_MS) as f32 / PULSE_MS as f32;
    Easing::Smoothstep.apply(1.0 - (2.0 * t - 1.0).abs())
}

/// The `!` over `room`, somebody in it waiting for the user, and its walls lit
/// with it.
pub(super) fn alarm(buf: &mut RgbBuffer, room: &Room, name_over: bool, ms: u64) {
    let swell = pulse(ms);
    let ink = ALARM.mix(ALARM_HOT, swell);
    ring(buf, room.at, 2, ink);
    let (x, top, room_h) = if name_over {
        (room.at.right() - ALARM_W, room.at.y, BAND_H)
    } else {
        let x = room.at.x + 2 + text_w(&room.name) + GLYPH_W / 2;
        (x, room.at.y, room.at.h)
    };
    // It swells by a row over and under.
    let bar_h = if swell > 0.5 { 11 } else { 9 };
    let y = top + (room_h - bar_h - 5) / 2 + i32::from(name_over);
    let (head, neck) = (
        Rect::new(x + 1, y, 6, bar_h - 4),
        Rect::new(x + 2, y + bar_h - 4, 4, 4),
    );
    let dot = Rect::new(x + 2, y + bar_h + 1, 4, 4);
    for part in [head, neck, dot] {
        fill(buf, part.inset(-1), LINE);
    }
    for part in [head, neck, dot] {
        fill(buf, part, ink);
    }
}

/// How many more are in `room` than it shows.
pub(super) fn more(buf: &mut RgbBuffer, room: &Room, theme: &Theme) {
    if room.more.is_empty() {
        return;
    }
    let text = format!("+{}", room.more.len());
    let shown = i32::try_from(room.seats.len()).unwrap_or(0);
    let x = room.desks.0 + shown * room.desks.1;
    let plate = Rect::new(
        x + (MORE_W - text_w(&text)) / 2 - 1,
        room.at.bottom() - LINE_H - 1,
        text_w(&text) + 2,
        LINE_H,
    );
    fill(buf, plate, theme.ui.tooltip_bg);
    write(buf, (plate.x + 1, plate.y), &text, theme.ui.tooltip_title);
}

/// How long a puff of smoke rises, and how many rise at once.
const PUFF_MS: u64 = 2_400;
const PUFFS: u64 = 3;
/// Dark to pale, as it thins.
const SMOKE: [Rgb; 3] = [
    Rgb::from_u32(0x4c_4c58),
    Rgb::from_u32(0x7c_7c8a),
    Rgb::from_u32(0xa8_a8b6),
];

/// Smoke from `(x, y)` up `rise` rows at most.
pub(super) fn smoke(buf: &mut RgbBuffer, (x, y): (i32, i32), (rise, wide): (i32, i32), ms: u64) {
    for nth in 0..PUFFS {
        let at = (ms + nth * PUFF_MS / PUFFS) % PUFF_MS;
        let up = at as f32 / PUFF_MS as f32;
        let r = 1.5 + up * wide as f32;
        let sway = libm::sinf((up + nth as f32) * std::f32::consts::TAU * 0.7) * 2.0;
        let room = (rise as f32 - r).max(0.0);
        let centre = (x as f32 + sway, y as f32 - up * room);
        let tone = SMOKE[((up * SMOKE.len() as f32) as usize).min(SMOKE.len() - 1)];
        disc(buf, centre, r, tone.ramp(-2));
        disc(buf, (centre.0 - 0.7, centre.1 - 0.7), r - 0.8, tone);
    }
}

fn disc(buf: &mut RgbBuffer, (cx, cy): (f32, f32), r: f32, ink: Rgb) {
    let reach = |c: f32| (c - r).floor() as i32..=(c + r).ceil() as i32;
    for y in reach(cy) {
        for x in reach(cx) {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            if dx * dx + dy * dy <= r * r {
                super::ink::dot(buf, x, y, ink);
            }
        }
    }
}

/// The selected storey's frame, over everything of it.
pub(super) fn chosen(buf: &mut RgbBuffer, plan: &Plan, floor: usize) {
    if let Some(storey) = plan.storey(floor).filter(|s| !s.rooms.is_empty()) {
        let at = Rect::new(
            storey.at.x - 2,
            storey.at.y - 2,
            storey.at.w + 4,
            storey.at.h + 3,
        );
        ring(buf, at, 1, LINE);
        ring(buf, at.inset(1), 2, SELECTED);
        ring(buf, at.inset(3), 1, LINE);
    }
}

/// How long the cabin takes to the storey chosen.
const RIDE_MS: u64 = 700;
const CABIN_LIT: Rgb = Rgb::from_u32(0xff_e08a);
const CABIN_DOOR: Rgb = Rgb::from_u32(0xb4_bccc);
/// The tallest a cabin is, and the widest.
const CABIN: (i32, i32) = (20, 32);

/// The elevator's cabin, on its way to where it was last sent.
#[derive(Debug, Default)]
pub(super) struct Elevator {
    ride: Option<Ride>,
}

#[derive(Debug, Clone, Copy)]
struct Ride {
    from: i32,
    to: i32,
    since_ms: u64,
}

impl Elevator {
    pub(super) fn draw(&mut self, buf: &mut RgbBuffer, plan: &Plan, floor: usize, ms: u64) {
        let Some(storey) = plan.storey(floor) else {
            return;
        };
        let foot = storey.at.bottom();
        let ride = *self.ride.get_or_insert(Ride {
            from: foot,
            to: foot,
            since_ms: ms,
        });
        let share = ms.saturating_sub(ride.since_ms) as f32 / RIDE_MS as f32;
        let gone = Easing::Smoothstep.apply(share) * (ride.to - ride.from) as f32;
        let at = ride.from + gone.round() as i32;
        if ride.to != foot {
            self.ride = Some(Ride {
                from: at,
                to: foot,
                since_ms: ms,
            });
        }
        let (w, h) = (CABIN.0, CABIN.1.min(storey.at.h - 2));
        let shaft_x = storey.at.right() - SHAFT_W;
        let cabin = Rect::new(shaft_x + (SHAFT_W - SLAB_H - w) / 2, at - h, w, h);
        boxed(buf, cabin, CABIN_LIT);
        // Its doors stand open at the storey it serves.
        let shut = if at == foot { 3 } else { w / 2 - 1 };
        for x in [cabin.x + 1, cabin.right() - 1 - shut] {
            fill(buf, Rect::new(x, cabin.y + 1, shut, h - 2), CABIN_DOOR);
            fill(
                buf,
                Rect::new(x + shut - 1, cabin.y + 1, 1, h - 2),
                CABIN_DOOR.ramp(-3),
            );
        }
    }
}

/// How long a note takes between two desks.
const FLIGHT_MS: u64 = 2_600;
/// How far over the straight way it climbs between storeys, as a share of it,
/// and along one, in rows.
const ARC: f32 = 0.12;
const HOP: f32 = 3.0;
/// The dots of its wake, and how far apart they are in its flight.
const WAKE: u32 = 5;
const WAKE_GAP: f32 = 0.035;
const PAPER: &[&str] = &[
    "kkkk...........",
    "kwwwkkkk.......",
    ".kwwwwwwkkkk...",
    "..kwwwwwwwwwkkk",
    "...kssssssssskk",
    "...kwsssskkkk..",
    "...kwwskk......",
    "...kwkk........",
    "...kk..........",
];
const PAPER_INKS: &[(char, u32)] = &[('k', 0x001a_1a2e), ('w', 0x00ff_ffff), ('s', 0x00b8_c4dc)];

/// The small art the moving parts share.
#[derive(Debug)]
pub(super) struct Props {
    paper: [Frame; 2],
    cup: Arc<Frame>,
    monsters: BTreeMap<i32, [Frame; 2]>,
}

const CUP: &[&str] = &[
    "kkkkkkkkkkk",
    "kgkwyyygkgk",
    "kgkwyyygkgk",
    "kgkwyyygkgk",
    ".kkwyyygkk.",
    "..kkyygkk..",
    "....kyk....",
    "....kyk....",
    "...kyygk...",
    "..kbbbbbk..",
    "..kkkkkkk..",
];
const CUP_INKS: &[(char, u32)] = &[
    ('k', 0x003a_2408),
    ('y', 0x00ff_cc33),
    ('w', 0x00ff_f4b8),
    ('g', 0x00d0_8c1c),
    ('b', 0x0078_4c24),
];

impl Props {
    pub(super) fn new() -> Self {
        let paper = art(PAPER, PAPER_INKS);
        Self {
            paper: [paper.mirror_horizontal(), Frame::clone(&paper)],
            cup: art(CUP, CUP_INKS),
            monsters: BTreeMap::new(),
        }
    }

    /// The notes in the air between two of `trays`.
    pub(super) fn notes(
        &self,
        buf: &mut RgbBuffer,
        signals: &Signals,
        trays: &BTreeMap<AgentId, (i32, i32)>,
        ms: u64,
    ) {
        for talk in &signals.talks {
            let Some(at) = ms.checked_sub(talk.at_ms).filter(|at| *at < FLIGHT_MS) else {
                continue;
            };
            let (Some(&from), Some(&to)) = (trays.get(&talk.from), trays.get(&talk.to)) else {
                continue;
            };
            let (dx, dy) = ((to.0 - from.0) as f32, (to.1 - from.1) as f32);
            // Along one storey it keeps to the desks, clear of faces and names.
            let climb = if from.1 == to.1 {
                HOP
            } else {
                libm::sqrtf(dx * dx + dy * dy) * ARC
            };
            let on = |t: f32| {
                let t = Easing::Smoothstep.apply(t);
                (
                    from.0 + (dx * t).round() as i32,
                    from.1 + (dy * t - climb * 4.0 * t * (1.0 - t)).round() as i32,
                )
            };
            let t = at as f32 / FLIGHT_MS as f32;
            for behind in 1..=WAKE {
                let t = t - behind as f32 * WAKE_GAP;
                if t > 0.0 {
                    let (x, y) = on(t);
                    fill(buf, Rect::new(x - 1, y - 1, 3, 3), LINE);
                    fill(buf, Rect::new(x, y, 1, 1), SELECTED);
                }
            }
            let paper = &self.paper[usize::from(dx >= 0.0)];
            let (x, y) = on(t);
            let half = (i32::from(paper.width()) / 2, i32::from(paper.height()) / 2);
            stamp(buf, paper, (x - half.0, y - half.1));
        }
    }
}

/// The company's counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) working: usize,
    pub(super) waiting: usize,
    pub(super) stuck: usize,
}

/// The rows between the roof and its sign, where the cups stand.
const POSTS_H: i32 = 14;
const SIGN_H: i32 = LINE_H + 8;
const SIGN_BACK: Rgb = Rgb::from_u32(0x12_1626);
const SIGN_RIM: Rgb = Rgb::from_u32(0x6c_7490);
const STEEL: Rgb = Rgb::from_u32(0xa0_a8bc);
const BEACON: Rgb = Rgb::from_u32(0xff_3c30);
const BEACON_OFF: Rgb = Rgb::from_u32(0x70_2024);
const BEACON_MS: u64 = 1_250;
/// The mast's and the flagpole's columns from the walls, and their heights.
const MAST: (i32, i32) = (16, 40);
const POLE: (i32, i32) = (12, 36);
const FLAG: Rgb = Rgb::from_u32(0xe8_4a5a);
const FLAG_SIZE: (i32, i32) = (18, 11);
const FLAG_MS: u64 = 250;
/// The columns a cup takes on the roof's edge.
const CUP_STEP: i32 = 14;

impl Counts {
    /// The sign's words, whole if they fit `w`.
    fn words(self, w: i32) -> Vec<(String, Rgb)> {
        let say = |whole: bool| -> Vec<(String, Rgb)> {
            let word = |n: usize, long: &str, short: &str| {
                format!("{n} {}", if whole { long } else { short })
            };
            let working = if self.working > 0 { WORKING } else { NOBODY };
            let mut words = vec![(word(self.working, "working", "work"), working)];
            if self.waiting > 0 {
                let long = if self.waiting == 1 {
                    "waits for you"
                } else {
                    "wait for you"
                };
                words.push((word(self.waiting, long, "you"), ALARM));
            }
            if self.stuck > 0 {
                words.push((word(self.stuck, "stuck", "stuck"), STUCK));
            }
            words
        };
        let long = say(true);
        if words_w(&long) <= w {
            long
        } else {
            say(false)
        }
    }
}

/// The columns between two words of the sign.
const WORD_GAP: i32 = 2 * GLYPH_W;

fn words_w(words: &[(String, Rgb)]) -> i32 {
    let gaps = i32::try_from(words.len()).unwrap_or(1) - 1;
    words.iter().map(|(w, _)| text_w(w)).sum::<i32>() + gaps * WORD_GAP
}

/// The roof: its flag, its mast, the day's cups and the sign.
pub(super) fn roof(
    buf: &mut RgbBuffer,
    plan: &Plan,
    props: &Props,
    (counts, cups): (Counts, usize),
    ms: u64,
) {
    let tower = plan.tower;
    let roof = tower.y - SLAB_H;

    let mast = Rect::new(tower.right() - MAST.0, roof - MAST.1, 2, MAST.1);
    fill(buf, mast.inset(-1), LINE);
    fill(buf, mast, STEEL);
    for (rung, w) in [(8, 10), (14, 6)] {
        let arm = Rect::new(mast.x + 1 - w / 2, mast.y + rung, w, 1);
        fill(buf, arm.inset(-1), LINE);
        fill(buf, arm, STEEL);
    }
    let lit = (ms / BEACON_MS).is_multiple_of(2);
    let light = Rect::new(mast.x - 2, mast.y - 4, 6, 6);
    boxed(buf, light, if lit { BEACON } else { BEACON_OFF });

    let pole = Rect::new(tower.x + POLE.0, roof - POLE.1, 2, POLE.1);
    fill(buf, pole.inset(-1), LINE);
    fill(buf, pole, STEEL);
    flag(buf, (pole.x, pole.y), ms);

    let room = tower.w - 2 * (POLE.0 + FLAG_SIZE.0);
    let words = counts.words(room - 2 * GLYPH_W);
    let w = words_w(&words) + 2 * GLYPH_W;
    let sign = Rect::new(
        tower.x + (tower.w - w) / 2,
        roof - POSTS_H - SIGN_H,
        w,
        SIGN_H,
    );
    for x in [sign.x + sign.w / 6, sign.right() - sign.w / 6] {
        let post = Rect::new(x, sign.bottom() - 1, 2, POSTS_H + 1);
        fill(buf, post.inset(-1), LINE);
        fill(buf, post, STEEL);
    }
    boxed(buf, sign, SIGN_RIM);
    boxed(buf, sign.inset(2), SIGN_BACK);
    let mut x = sign.x + GLYPH_W;
    for (word, ink) in &words {
        write(buf, (x, sign.y + (SIGN_H - LINE_H) / 2), word, *ink);
        x += text_w(word) + WORD_GAP;
    }

    let places = (sign.w * 2 / 3 - CUP_STEP) / CUP_STEP;
    let shown = i32::try_from(cups).unwrap_or(i32::MAX).min(places.max(1));
    let first = tower.x + (tower.w - shown * CUP_STEP) / 2;
    for nth in 0..shown {
        let at = (
            first + nth * CUP_STEP + 1,
            roof - i32::from(props.cup.height()),
        );
        stamp(buf, &props.cup, at);
    }
}

/// The company's flag, flying east of its pole's top at `(x, y)`.
fn flag(buf: &mut RgbBuffer, (x, y): (i32, i32), ms: u64) {
    let (w, h) = FLAG_SIZE;
    let step = i32::try_from(ms / FLAG_MS % 6).unwrap_or(0);
    // A wave of a row, three columns to a side, running out from the pole.
    let wave = |dx: i32| {
        if dx < 3 {
            0
        } else {
            ((dx - step).rem_euclid(6)) / 3
        }
    };
    let cloth = drawn((w, h + 1), |dx, dy| {
        let row = dy - wave(dx);
        let ink = match row {
            _ if !(0..h).contains(&row) => return None,
            _ if (h / 2 - 1..=h / 2 + 1).contains(&row) => SELECTED,
            _ => FLAG,
        };
        Some(if wave(dx) == 1 { ink.ramp(-1) } else { ink })
    });
    stamp(buf, &outlined(&cloth, LINE), (x + 1, y));
}

/// How many releases `signals` tells of the day `now` is in.
pub(super) fn cups(signals: &Signals, now: SystemTime) -> usize {
    let today = crate::tally::local_day(now);
    (signals.wins.iter())
        .filter(|win| {
            win.kind == WinKind::Release
                && crate::tally::local_day(crate::anim::from_epoch_ms(win.at_ms as f64)) == today
        })
        .count()
}

/// A rack's columns and rows, and what parts two.
const RACK: (i32, i32) = (22, 27);
const RACK_GAP: i32 = 4;
const RACK_BODY: Rgb = Rgb::from_u32(0x18_1c28);
const RACK_BAY: Rgb = Rgb::from_u32(0x38_4258);
const BUILDS: Rgb = Rgb::from_u32(0xff_b03c);
const TESTS: Rgb = Rgb::from_u32(0x50_d8ff);
const PASSED: Rgb = Rgb::from_u32(0x4c_e870);
const FAILED: Rgb = Rgb::from_u32(0xff_4038);
const LED_OFF: Rgb = Rgb::from_u32(0x24_2c3c);
const LED_MS: u64 = 250;

/// The server room: whoever has no desk yet, and a rack a run, the latest
/// where they don't all fit.
pub(super) fn server_room(
    buf: &mut RgbBuffer,
    plan: &Plan,
    (scene, theme): (&SceneState, &Theme),
    ms: u64,
) {
    let tower = plan.tower;
    let floor = plan.street() + BASEMENT_H - 2 * SLAB_H;
    let mut left = tower.x + 3 * SLAB_H;
    if plan.deskless > 0 {
        let text = format!("+{} without a desk", plan.deskless);
        let at = (left, floor - LINE_H - SLAB_H);
        write(buf, at, &text, theme.ui.tooltip_title);
        left += text_w(&text) + 2 * GLYPH_W;
    }
    let right = tower.right() - 3 * SLAB_H;
    let step = RACK.0 + RACK_GAP;
    let runs: Vec<&Run> = (scene.signals.runs.iter())
        .filter(|run| scene.agents.contains_key(&run.agent))
        .collect();
    let places = usize::try_from((right - left) / step).unwrap_or(0);
    let shown = &runs[runs.len().saturating_sub(places)..];
    for (x, run) in (left..)
        .step_by(usize::try_from(step).unwrap_or(1))
        .zip(shown)
    {
        let project = (scene.agents.get(&run.agent)).and_then(|agent| scene.project_of(agent));
        let hue = hue_of(scene, project.as_deref());
        rack(
            buf,
            Rect::new(x, floor - RACK.1, RACK.0, RACK.1),
            run,
            (hue, ms),
        );
    }
}

fn rack(buf: &mut RgbBuffer, at: Rect, run: &Run, (hue, ms): (Rgb, u64)) {
    boxed(buf, at, RACK_BODY);
    // Whose it is, across its top.
    fill(buf, Rect::new(at.x + 1, at.y + 1, at.w - 2, 4), hue);
    let ended = run.ended.map(|end| end.passed);
    let tick = ms / LED_MS;
    for (nth, y) in (at.y + 7..at.bottom() - 4).step_by(5).enumerate() {
        fill(buf, Rect::new(at.x + 2, y, at.w - 4, 4), RACK_BAY);
        for led in 0..5 {
            let seed = run.id ^ (tick << 8) ^ u64::try_from(nth * 8 + led).unwrap_or(0);
            let ink = match (ended, run.kind) {
                (Some(true), _) => PASSED,
                (Some(false), _) => FAILED,
                (None, _) if crate::splitmix_draw(seed, 1).is_multiple_of(3) => LED_OFF,
                (None, RunKind::Build) => BUILDS,
                (None, RunKind::Test) => TESTS,
            };
            let x = at.x + 4 + i32::try_from(led).unwrap_or(0) * 3;
            fill(buf, Rect::new(x, y + 1, 2, 2), ink);
        }
    }
}

/// How a monster's body grows with the tries it beat: the tries it takes for
/// each size, largest first.
const GROWTH: [(u32, i32); 4] = [(12, 19), (7, 16), (4, 13), (0, 10)];
const FUR: Rgb = Rgb::from_u32(0x9a_52d0);
const FUR_BELLY: Rgb = Rgb::from_u32(0xc8_94f0);
const HORN: Rgb = Rgb::from_u32(0xf4_e4b4);
const MAW: Rgb = Rgb::from_u32(0x48_1430);
const EYE: Rgb = Rgb::from_u32(0xff_ffff);
/// How long it holds before it reaches with the other arm.
const CLIMB_MS: u64 = 800;
/// How long a beaten one falls, and how fast.
const FALL_MS: u64 = 1_500;
const FALL_ROWS: f32 = 400.0;
/// How far its paws reach over the wall.
const GRIP_W: i32 = 4;

/// The bugs that keep coming back, each on the wall beside its project's
/// storey.
pub(super) fn monsters(
    buf: &mut RgbBuffer,
    plan: &Plan,
    props: &mut Props,
    signals: &Signals,
    ms: u64,
) {
    let mut taken = std::collections::BTreeSet::new();
    for storey in &plan.storeys {
        let bugs = (storey.rooms.iter())
            .filter_map(|room| signals.projects.get(room.project.as_deref()?)?.bug.as_ref());
        let mut hung = 0;
        for bug in bugs {
            let fallen = match bug.beaten_ms.map(|beaten| ms.saturating_sub(beaten)) {
                Some(since) if since >= FALL_MS => continue,
                Some(since) => {
                    let t = since as f32 / FALL_MS as f32;
                    (t * t * FALL_ROWS) as i32
                }
                None => 0,
            };
            // A project over several storeys has the one bug.
            if !taken.insert(bug.id) {
                continue;
            }
            monster(buf, plan, props, (bug, storey.at, hung, fallen), ms);
            hung += 1;
        }
    }
}

fn monster(
    buf: &mut RgbBuffer,
    plan: &Plan,
    props: &mut Props,
    (bug, storey, nth, fallen): (&Bug, Rect, i32, i32),
    ms: u64,
) {
    let size = (GROWTH.iter())
        .find(|(tries, _)| bug.tries >= *tries)
        .map_or(GROWTH[GROWTH.len() - 1].1, |(_, size)| *size);
    let poses =
        (props.monsters.entry(size)).or_insert_with(|| [false, true].map(|up| beast(size, up)));
    let reach = (ms / CLIMB_MS).is_multiple_of(2);
    let art = &poses[usize::from(reach)];
    let (w, h) = (i32::from(art.width()), i32::from(art.height()));
    // Two to a storey hang on either wall, any more over them.
    let y = storey.y + (storey.h - h) / 2 - i32::from(reach) - nth / 2 * h;
    let y = y.min(plan.street() - h).max(0) + fallen;
    if y < plan.street() {
        if nth % 2 == 0 {
            stamp(buf, art, (storey.x - w + GRIP_W, y));
        } else {
            let art = art.mirror_horizontal();
            stamp(buf, &art, (storey.right() - GRIP_W, y));
        }
    }
}

/// A monster whose body is `s` across to each side, holding on to a wall east
/// of it, its upper arm reaching high or low.
fn beast(s: i32, high: bool) -> Frame {
    let sf = s as f32;
    let (w, h) = (s * 5 / 2 + 2, s * 5 / 2 + 2);
    let centre = (sf + 1.0, 1.45 * sf);
    let reach = if high { 0.55 } else { 0.8 } * sf;
    let within = |x: i32, y: i32, (cx, cy): (f32, f32), (rx, ry): (f32, f32)| {
        let (dx, dy) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
        dx * dx + dy * dy <= 1.0
    };
    let eye = |x, y, side: f32, r: f32| {
        within(
            x,
            y,
            (centre.0 + side * 0.36 * sf + 0.12 * sf, 1.1 * sf),
            (r, r),
        )
    };
    let shape = drawn((w, h), |x, y| {
        let (xf, yf) = (x as f32, y as f32);
        let grip = w as f32 - 0.22 * sf;
        for side in [-1.0, 1.0] {
            // The pupil, turned on the building.
            if eye(x - 1, y, side, 0.13 * sf) {
                return Some(LINE);
            }
            if eye(x, y, side, 0.27 * sf) {
                return Some(EYE);
            }
        }
        let mouth = ((xf - centre.0 - 0.1 * sf).abs() <= 0.5 * sf, yf - 1.6 * sf);
        if mouth.0 && (0.0..0.4 * sf).contains(&mouth.1) {
            let tooth = mouth.1 < 0.16 * sf && (x / 2) % 2 == 0;
            return Some(if tooth { EYE } else { MAW });
        }
        // Two arms and a foot on the wall.
        for (row, thick) in [
            (reach + 0.35 * sf, 0.17),
            (1.75 * sf, 0.17),
            (2.25 * sf, 0.2),
        ] {
            if within(x, y, (grip, row), (0.24 * sf, 0.26 * sf)) {
                return Some(FUR_BELLY);
            }
            if xf > centre.0 && xf < grip && (yf - row).abs() <= thick * sf {
                return Some(FUR.ramp(-1));
            }
        }
        for side in [-1.0_f32, 1.0] {
            let root = centre.0 + side * 0.62 * sf;
            let up = 0.62 * sf - yf;
            if up >= -0.1 * sf && up <= 0.55 * sf {
                let lean = root + side * up * 0.25;
                if (xf - lean).abs() <= (0.6 * sf - up) * 0.32 {
                    return Some(HORN);
                }
            }
        }
        if within(x, y, centre, (sf, 1.05 * sf)) {
            if within(x, y, (centre.0 + 0.1 * sf, 2.2 * sf), (0.6 * sf, 0.55 * sf)) {
                return Some(FUR_BELLY);
            }
            let lit = within(x, y, (centre.0 - 0.2 * sf, 1.2 * sf), (0.8 * sf, 0.8 * sf));
            return Some(if lit { FUR.ramp(1) } else { FUR.ramp(-1) });
        }
        None
    });
    outlined(&shape, LINE)
}

/// How far smoke rises over a storey's people without reaching its name.
pub(super) fn smoke_room(room: &Room, name_over: bool, (stature, floor): (Stature, i32)) -> i32 {
    let ceiling = room.at.y + if name_over { BAND_H + 1 } else { 1 };
    (floor - stature.vent().1 - ceiling).max(0)
}
