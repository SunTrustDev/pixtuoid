//! What of the building moves besides its people: the alarms, the smoke, the
//! notes flying between desks, the elevator, the roof and the server room.

use std::collections::BTreeMap;
use std::time::SystemTime;

use pixtuoid_core::signals::{Run, Signals, WinKind};
use pixtuoid_core::{AgentId, SceneState};

use super::ink::{
    GLYPH_W, LINE, LINE_H, Rect, boxed, drawn, fill, outlined, ring, stamp, text_w, write,
};
use super::plan::{BAND_H, BASEMENT_H, MORE_W, Plan, Room, SHAFT_W, SLAB_H, Stature, hue_of};
use super::turn::Turn;
use crate::anim::Easing;
use crate::nameplate::Nameplate;
use crate::signals::art;
use crate::signals::rooms::{Rack, rack, trophy};
use crate::sprite::{Frame, Rgb, RgbBuffer};
use crate::theme::Theme;

/// What the user has to answer.
const ALARM: Rgb = Rgb::from_u32(0xff_dc28);
/// Who is done and waits for the user's next word.
const DONE: Rgb = Rgb::from_u32(0xff_a828);
/// Who fails again and again, and how strong its light is.
const TROUBLE: Rgb = Rgb::from_u32(0xf0_3028);
const TROUBLE_LIT: f32 = 0.7;
/// How much of the light one forgotten has lost.
const GLOOM: f32 = 0.55;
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

/// How much of a desk's wall its light takes, bright or dim: a warm one that
/// lets a blue wall through is a grey one.
const LIT: f32 = 0.92;
/// How much of its colour a light keeps at its dimmest.
const DIMMEST: f32 = 0.45;
/// How much brighter the beam in its middle is, and the beam's half width at
/// the ceiling.
const BEAM: f32 = 0.3;
const BEAM_FROM: i32 = 6;
/// How far the light over whoever is first dims between two pulses.
const DIMS: f32 = 0.6;

/// The wall of `bay` lit in `ink`, `level` strong, with a beam down onto its desk.
fn light(buf: &mut RgbBuffer, bay: Rect, ink: Rgb, level: f32) {
    let ink = LINE.mix(ink, DIMMEST + (1.0 - DIMMEST) * level);
    wash(buf, bay, ink, LIT);
    let reach = (bay.w / 2 - BEAM_FROM).max(0);
    for down in 0..bay.h {
        let half = (BEAM_FROM + reach * down / bay.h.max(1)).min(bay.w / 2);
        let row = Rect::new(bay.x + bay.w / 2 - half, bay.y + down, 2 * half, 1);
        wash(buf, row, SELECTED, level * BEAM);
    }
}

/// `r` with `share` of `ink` in it.
fn wash(buf: &mut RgbBuffer, r: Rect, ink: Rgb, share: f32) {
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            if x < buf.width() && y < buf.height() {
                buf.put(x, y, buf.get(x, y).mix(ink, share));
            }
        }
    }
}

/// The light over the desk of one who waits for the user: amber that grows with
/// the wait, or a question's yellow. That of whoever is `first` pulses, and no
/// other.
pub(super) fn call(buf: &mut RgbBuffer, bay: Rect, turn: Turn, first: bool, ms: u64) {
    let dims = if first { DIMS * (1.0 - pulse(ms)) } else { 0.0 };
    let ink = if turn.asks { ALARM } else { DONE };
    light(buf, bay, ink, turn.loudness() * (1.0 - dims));
}

/// The red light over one whose calls keep failing.
pub(super) fn trouble(buf: &mut RgbBuffer, bay: Rect) {
    light(buf, bay, TROUBLE, TROUBLE_LIT);
}

/// The dark one forgotten sits in.
pub(super) fn unlit(buf: &mut RgbBuffer, bay: Rect) {
    wash(buf, bay, LINE, GLOOM);
}

/// How many more are in `room` than it shows, lit when one of them `calls` for
/// the user.
pub(super) fn more(buf: &mut RgbBuffer, room: &Room, theme: &Theme, calls: bool) {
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
    let (back, ink) = if calls {
        (DONE, LINE)
    } else {
        (theme.ui.tooltip_bg, theme.ui.tooltip_title)
    };
    fill(buf, plate, back);
    write(buf, (plate.x + 1, plate.y), &text, ink);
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
}

impl Props {
    pub(super) fn new() -> Self {
        let paper = art(PAPER, PAPER_INKS);
        Self {
            paper: [paper.mirror_horizontal(), Frame::clone(&paper)],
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
    pub(super) stuck: usize,
    /// Nobody answers for the company: its counts are old.
    pub(super) offline: bool,
}

/// The rows between the roof and its sign, where the cups stand.
const POSTS_H: i32 = 19;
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
const CUP_STEP: i32 = 21;

impl Counts {
    /// The sign's words, whole if they fit `w`.
    fn words(self, w: i32) -> Vec<(String, Rgb)> {
        if self.offline {
            return vec![("offline".to_owned(), ALARM)];
        }
        let say = |whole: bool| -> Vec<(String, Rgb)> {
            let word = |n: usize, long: &str, short: &str| {
                format!("{n} {}", if whole { long } else { short })
            };
            let working = if self.working > 0 { WORKING } else { NOBODY };
            let mut words = vec![(word(self.working, "working", "work"), working)];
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

/// Whom the user is to see to next.
#[derive(Debug)]
pub(super) struct Next {
    pub(super) turn: Turn,
    pub(super) project: String,
    /// How many wait after it.
    pub(super) others: usize,
}

impl Next {
    /// The sign's words in `w`: the project's name is cut to what the rest leaves.
    fn words(&self, w: i32) -> Vec<(String, Rgb)> {
        let (says, ink) = if self.turn.asks {
            (" asks you", ALARM)
        } else {
            (": your turn", DONE)
        };
        let mut words = Vec::new();
        if self.others > 0 {
            words.push((format!("+{}", self.others), NOBODY));
        }
        let mut says = says.to_owned();
        if self.turn.for_ms >= 60_000 {
            says.push(' ');
            says.push_str(&crate::cutaway::replay::spent(self.turn.for_ms));
        }
        let others = words.iter().map(|(word, _)| text_w(word) + WORD_GAP);
        let left = (w - others.sum::<i32>() - text_w(&says)) / GLYPH_W;
        let name = Nameplate::bare(&self.project);
        let name = name.fit(u16::try_from(left).unwrap_or(0));
        words.insert(0, (format!("{}{says}", name.trim_end()), ink));
        words
    }
}

/// The columns between two words of the sign.
const WORD_GAP: i32 = 2 * GLYPH_W;

fn words_w(words: &[(String, Rgb)]) -> i32 {
    let gaps = i32::try_from(words.len()).unwrap_or(1) - 1;
    words.iter().map(|(w, _)| text_w(w)).sum::<i32>() + gaps * WORD_GAP
}

/// The roof: its flag, its mast, the day's cups and the sign, which says who is
/// `next` for the user, else how everybody does.
pub(super) fn roof(
    buf: &mut RgbBuffer,
    plan: &Plan,
    (counts, next, cups): (Counts, Option<&Next>, usize),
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
    let within = room - 2 * GLYPH_W;
    let words = match next.filter(|_| !counts.offline) {
        Some(next) => next.words(within),
        None => counts.words(within),
    };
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

    let cup = trophy(WinKind::Release);
    let places = (sign.w * 2 / 3 - CUP_STEP) / CUP_STEP;
    let shown = i32::try_from(cups).unwrap_or(i32::MAX).min(places.max(1));
    let first = tower.x + (tower.w - shown * CUP_STEP) / 2;
    for nth in 0..shown {
        let at = (first + nth * CUP_STEP + 1, roof - i32::from(cup.height()));
        stamp(buf, &cup, at);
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

/// The columns a stack of units takes, the rows a unit does, and the units in a
/// stack.
const RACK_W: i32 = 37;
const UNIT_H: i32 = 13;
const RACK_ROWS: i32 = 2;
/// The columns of the tag at a unit's side.
const TAG_W: i32 = 6;
const RACK_PHASE_MS: u64 = 500;

/// The server room: whoever has no desk yet, and one of the office's rack units
/// a run, two to a stack, the latest where they don't all fit.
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
    let runs: Vec<&Run> = (scene.signals.runs.iter())
        .filter(|run| scene.agents.contains_key(&run.agent) && Rack::of(run, ms).is_some())
        .collect();
    let places = usize::try_from((right - left) / RACK_W * RACK_ROWS).unwrap_or(0);
    let shown = &runs[runs.len().saturating_sub(places)..];
    for (nth, run) in (0..).zip(shown) {
        let project = (scene.agents.get(&run.agent)).and_then(|agent| scene.project_of(agent));
        let hue = hue_of(scene, project.as_deref());
        let at = (
            left + nth / RACK_ROWS * RACK_W,
            floor - (RACK_ROWS - nth % RACK_ROWS) * UNIT_H,
        );
        if let Some(state) = Rack::of(run, ms) {
            let unit = rack(state, ms / RACK_PHASE_MS);
            let h = i32::from(unit.height());
            stamp(buf, &unit, (at.0 + TAG_W - 1, at.1));
            // Whose it is, at its side.
            boxed(buf, Rect::new(at.0, at.1, TAG_W, h), hue);
        }
    }
}

/// How far smoke rises over a storey's people without reaching its name.
pub(super) fn smoke_room(room: &Room, name_over: bool, (stature, floor): (Stature, i32)) -> i32 {
    let ceiling = room.at.y + if name_over { BAND_H + 1 } else { 1 };
    (floor - stature.vent().1 - ceiling).max(0)
}
