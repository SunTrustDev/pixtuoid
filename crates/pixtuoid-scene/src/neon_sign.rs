//! Backend-agnostic neon wall-board model — the SINGLE source of truth for the
//! office's "lit sign": brand + ★ CTA (L1), the mood pulse (L2: the tally and a
//! plain-English line, swapped by a split-flap roll), and the office-context row
//! (L3: uptime · floor · today · gateway chip), rendered by the TUI, the floating
//! window, and the wasm hero. It also owns `OfficeMood`, which the sign's light reads.
//!
//! `scene` has no terminal/window deps (invariant #1), so the model carries a
//! backend-agnostic `BoardTone` and [`BoardTone::rgb`] is the ONE tone→theme-role
//! map all three painters share. The activity tally it shows lives in
//! [`tally`](crate::tally).

use std::time::SystemTime;

use crate::sprite::Rgb;
use pixtuoid_core::SceneState;
use pixtuoid_core::signals::Signals;
use pixtuoid_core::state::DaemonState;

use crate::brief::{Brief, Trouble};
use crate::display::{Content, Icon};
use crate::nameplate::Nameplate;
use crate::tally::{StateCounts, scene_stats, today_headline};
use crate::theme::Theme;

/// The oldest in-scene agent's age in seconds — every agent still in the scene
/// (live or walking out; swept ones are gone).
pub(crate) fn scene_uptime_secs(scene: &SceneState, now: SystemTime) -> u64 {
    scene
        .agents
        .values()
        .filter_map(|a| now.duration_since(a.created_at).ok())
        .max()
        .unwrap_or_default()
        .as_secs()
}

/// Format a duration in seconds as a compact `"{h}h{m}m"` / `"{m}m"` / `"<1m"`
/// string, with no prefix.
pub(crate) fn compact_hms(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h{}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        "<1m".to_string()
    }
}

/// The board text's tone — backend-agnostic. Deliberately NOT
/// `badge::BadgeTone`: the variant sets are disjoint (labels never show
/// Brand/Star/Dim; the board never shows a per-agent Exiting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardTone {
    /// L1 brand — `neon_brand`.
    Brand,
    /// L1 ★ Star CTA — `neon_star`.
    Star,
    /// A running count — `label_running`.
    Running,
    /// A requires-action "needs-you" count — `label_requires_action`.
    RequiresAction,
    /// A fault (a degraded or down gateway) — `label_warn`.
    Warn,
    /// An idle count — `label_idle`.
    Idle,
    /// Muted context/separator text, and a flap mid-roll — `tooltip_dim`.
    Dim,
    /// A project's name, in its zone's colour.
    Project(Rgb),
}

impl BoardTone {
    /// This tone's theme color role — the SINGLE authority the three board
    /// painters share, so a `theme.ui` role change lands in ONE place.
    pub fn rgb(self, theme: &Theme) -> Rgb {
        match self {
            BoardTone::Brand => theme.ui.neon_brand,
            BoardTone::Star => theme.ui.neon_star,
            BoardTone::Running => theme.ui.label_running,
            BoardTone::RequiresAction => theme.ui.label_requires_action,
            BoardTone::Warn => theme.ui.label_warn,
            BoardTone::Idle => theme.ui.label_idle,
            BoardTone::Dim => theme.ui.tooltip_dim,
            BoardTone::Project(hue) => hue.mix(crate::composite::WHITE, PROJECT_LIFT),
        }
    }
}

/// How far a project's name goes from its zone's colour to white, to be read on
/// the board's dark.
const PROJECT_LIFT: f32 = 0.35;

/// One tone-tagged stretch of the board: text, or an icon. The model bakes in
/// the inter-segment separators so no painter re-derives them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BoardSegment {
    pub content: Content,
    pub tone: BoardTone,
}

impl BoardSegment {
    fn new(text: impl Into<String>, tone: BoardTone) -> Self {
        Self {
            content: Content::Text(text.into()),
            tone,
        }
    }

    fn icon(icon: Icon, tone: BoardTone) -> Self {
        Self {
            content: Content::Icon(icon),
            tone,
        }
    }

    /// It as a terminal writes it: [`Content::text`].
    pub fn text(&self) -> &str {
        self.content.text()
    }
}

/// The cells `segs` take, end to end.
fn segs_cells(segs: &[BoardSegment]) -> usize {
    segs.iter()
        .map(|s| usize::from(crate::display::text::cells(s.text())))
        .sum()
}

/// The whole board, as tone-tagged segments — L1 `brand` + `star`, L2 `mood`,
/// L3 `context`. No baked padding between brand/star ([`BoardModel::runs`]
/// right-aligns the star); the mood + context separators ARE baked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BoardModel {
    pub brand: BoardSegment,
    pub star: Vec<BoardSegment>,
    pub mood: Vec<BoardSegment>,
    pub context: Vec<BoardSegment>,
}

/// The board's brand line. It carries NO version: the board is in every committed
/// still, so a version here made each release re-render all of them.
pub const BOARD_BRAND: &str = "pixtuoid";

/// The board's L1 star CTA: the star, then its word.
fn board_star() -> Vec<BoardSegment> {
    vec![
        BoardSegment::icon(Icon::Star, BoardTone::Star),
        BoardSegment::new(" Star", BoardTone::Star),
    ]
}

/// How long the requires-action lamp holds lit, then dark. A whole number of them
/// fits gen-media's hour grid, so a committed frame shows it lit.
const BLINK_HALF_MS: u64 = 600;
const _: () = assert!(crate::anim::HOUR_MS.is_multiple_of(2 * BLINK_HALF_MS));

/// Whether the requires-action lamp is lit `now_ms` into the beat.
fn lamp_lit(now_ms: u64) -> bool {
    (now_ms / BLINK_HALF_MS).is_multiple_of(2)
}

/// The lamp for agents in `tone`, the requires-action one dark while it blinks off.
fn lamp(tone: BoardTone, lit: bool) -> BoardSegment {
    let icon = match tone {
        BoardTone::RequiresAction => Icon::Alert,
        BoardTone::Running => Icon::Running,
        _ => Icon::Idle,
    };
    let tone = if tone == BoardTone::RequiresAction && !lit {
        BoardTone::Dim
    } else {
        tone
    };
    BoardSegment::icon(icon, tone)
}

/// The `⬢gw` chip's terse liveness word.
pub fn gateway_label(state: DaemonState) -> &'static str {
    match state {
        DaemonState::Idle => "ok",
        DaemonState::Running => "run",
        DaemonState::Degraded => "err",
        DaemonState::Down => "down",
    }
}

/// The gateway chip's tone — mirrors the footer's `FooterTone::Gateway` severity
/// map, but returns a plain `BoardTone` so `DaemonState` is only ever an INPUT to
/// the model and never leaks a color out of `scene`.
pub fn gateway_tone(state: DaemonState) -> BoardTone {
    match state {
        DaemonState::Idle => BoardTone::Idle,
        DaemonState::Running => BoardTone::Running,
        DaemonState::Degraded | DaemonState::Down => BoardTone::Warn,
    }
}

/// The office's mood: what the tally's empty line and the persona line read, and the sign
/// while its room is lit. A room judged vacant ([dimmed](crate::floor::VacancyDim::dimmed))
/// starves its sign whatever the mood. Exiting agents never count: a walkout isn't the mood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfficeMood {
    /// `requires_action` agents are blocked on the user — outranks everything.
    Alert {
        /// How many agents require action.
        requires_action: usize,
    },
    /// Nobody requires action and `running` agents are running.
    Running {
        /// How many agents are running.
        running: usize,
    },
    /// Everyone present is idle.
    Calm,
    /// Nobody is present.
    Empty,
}

impl OfficeMood {
    /// Classify `counts`.
    pub(crate) fn of(counts: StateCounts) -> Self {
        if counts.requires_action > 0 {
            Self::Alert {
                requires_action: counts.requires_action,
            }
        } else if counts.running > 0 {
            Self::Running {
                running: counts.running,
            }
        } else if counts.idle > 0 {
            Self::Calm
        } else {
            Self::Empty
        }
    }
}

/// The board's "mood pulse" tally — a lamp and a count per non-zero present
/// state, the requires-action lamp dark unless `lit`. Exiting agents are absent by
/// design: a walkout isn't the mood.
///
/// Its text is ASCII and each lamp one cell, so a roll keeps every column in
/// place (pinned by `every_l2_face_is_one_cell_per_char`).
pub(crate) fn board_mood_segments(counts: StateCounts, lit: bool) -> Vec<BoardSegment> {
    if OfficeMood::of(counts) == OfficeMood::Empty {
        return vec![BoardSegment::new(
            "\u{2014} office empty \u{2014}",
            BoardTone::Dim,
        )];
    }
    let build = |words: [&str; 3]| -> Vec<BoardSegment> {
        let rows = [
            (counts.requires_action, words[0], BoardTone::RequiresAction),
            (counts.running, words[1], BoardTone::Running),
            (counts.idle, words[2], BoardTone::Idle),
        ];
        let mut segs: Vec<BoardSegment> = Vec::new();
        for (n, word, tone) in rows {
            if n == 0 {
                continue;
            }
            if !segs.is_empty() {
                segs.push(BoardSegment::new("  ", BoardTone::Dim));
            }
            segs.push(lamp(tone, lit));
            segs.push(BoardSegment::new(format!("{n} {word}"), tone));
        }
        segs
    };
    let full = build(["req", "run", "idle"]);
    if segs_cells(&full) <= crate::layout::NEON_PANEL_INNER_W as usize {
        full
    } else {
        build(["rq", "rn", "id"])
    }
}

/// One persona line: fixed text, or the mood's agent count followed by text.
enum Persona {
    Says(&'static str),
    Counts(&'static str),
}

/// L2's plain-English pools. The `_ONE` pools carry no count, so one agent is
/// never pluralised.
const PERSONA_ALERT_ONE: &[Persona] = &[
    Persona::Says("someone needs you!"),
    Persona::Says("psst. your turn."),
];
const PERSONA_ALERT_MANY: &[Persona] = &[
    Persona::Counts("agents need you!"),
    Persona::Counts("require action..."),
];
const PERSONA_RUNNING_ONE: &[Persona] = &[
    Persona::Says("heads down, shipping"),
    Persona::Says("do not disturb :)"),
];
const PERSONA_RUNNING_MANY: &[Persona] = &[
    Persona::Says("heads down, shipping"),
    Persona::Counts("brains running"),
    Persona::Says("do not disturb :)"),
];
const PERSONA_CALM: &[Persona] = &[
    Persona::Says("quiet... too quiet"),
    Persona::Says("coffee break?"),
];
// `board_persona_segments` picks from a pool modulo its length.
const _: () = assert!(
    !PERSONA_ALERT_ONE.is_empty()
        && !PERSONA_ALERT_MANY.is_empty()
        && !PERSONA_RUNNING_ONE.is_empty()
        && !PERSONA_RUNNING_MANY.is_empty()
        && !PERSONA_CALM.is_empty()
);

/// L2's plain-English face for `mood`, after its lamp; `pick` rotates the
/// pool. Same 1-col vocabulary as the tally (see [`board_mood_segments`]).
/// `None` = L2 stays on the
/// tally: a line too wide for the panel (the tally abbreviates, this can't), and
/// an EMPTY office — its tally already reads in plain English.
fn board_persona_segments(mood: OfficeMood, pick: u64, lit: bool) -> Option<Vec<BoardSegment>> {
    let (pool, n, tone) = match mood {
        OfficeMood::Alert { requires_action: 1 } => {
            (PERSONA_ALERT_ONE, 1, BoardTone::RequiresAction)
        }
        OfficeMood::Alert { requires_action } => (
            PERSONA_ALERT_MANY,
            requires_action,
            BoardTone::RequiresAction,
        ),
        OfficeMood::Running { running: 1 } => (PERSONA_RUNNING_ONE, 1, BoardTone::Running),
        OfficeMood::Running { running } => (PERSONA_RUNNING_MANY, running, BoardTone::Running),
        OfficeMood::Calm => (PERSONA_CALM, 0, BoardTone::Idle),
        OfficeMood::Empty => return None,
    };
    let text = match pool[(pick % pool.len() as u64) as usize] {
        Persona::Says(line) => format!(" {line}"),
        Persona::Counts(rest) => format!(" {n} {rest}"),
    };
    let segs = vec![lamp(tone, lit), BoardSegment::new(text, tone)];
    (segs_cells(&segs) <= crate::layout::NEON_PANEL_INNER_W as usize).then_some(segs)
}

/// L2 alternates in equal halves — tally, persona, tally, … — each HOLDING and
/// then rolling into the next so the roll ends exactly on the hand-over. An even
/// half is the tally, so a frame on gen-media's hour grid opens on it
/// (`no_committed_frame_catches_l2_mid_roll`). In loop time: a slower motion
/// holds each line longer, and rolls as fast.
const FLAP_HALF_MS: u64 = 4_000;
const _: () = assert!(crate::anim::HOUR_MS.is_multiple_of(2 * FLAP_HALF_MS));
/// How long one column spins before it lands.
const FLAP_SPIN_MS: u64 = 180;
/// How long after its left neighbour a column starts to spin: a roll crosses the
/// line as a wave a few columns wide, the old text ahead of it and the new behind.
const FLAP_STEP_MS: u64 = 24;
/// How long one drum glyph shows.
const FLAP_TICK_MS: u64 = 60;

/// The glyph `flips` before `target` on its drum: a letter's is the alphabet in
/// its own case, a digit's the digits, so a rolling line stays in the text's own
/// look and in one cell per char. `None` for anything else, which switches as it
/// lands, as an icon does.
fn drum_glyph(target: char, flips: u64) -> Option<char> {
    let (first, len) = match target {
        'a'..='z' => (b'a', 26),
        'A'..='Z' => (b'A', 26),
        '0'..='9' => (b'0', 10),
        _ => return None,
    };
    let home = u64::from(target as u8 - first);
    let at = (home + len - flips % len) % len;
    Some(char::from(first + at as u8))
}

/// When column `col` starts to spin, in ms from the roll's start.
fn flap_start_ms(col: usize) -> u64 {
    col as u64 * FLAP_STEP_MS
}

/// When column `col` lands, in ms from the roll's start.
fn flap_settle_ms(col: usize) -> u64 {
    flap_start_ms(col) + FLAP_SPIN_MS
}

/// How long a `cols`-wide roll takes: until its LAST column lands.
fn flap_roll_ms(cols: usize) -> u64 {
    flap_settle_ms(cols.saturating_sub(1))
}

/// A column of a rolling line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flap {
    Char(char),
    Icon(Icon),
}

const BLANK: (Flap, BoardTone) = (Flap::Char(' '), BoardTone::Dim);

fn flap_cells(segs: &[BoardSegment]) -> Vec<(Flap, BoardTone)> {
    segs.iter()
        .flat_map(|s| {
            let cells: Vec<Flap> = match &s.content {
                Content::Text(text) => text.chars().map(Flap::Char).collect(),
                Content::Icon(icon) => vec![Flap::Icon(*icon)],
            };
            cells.into_iter().map(move |c| (c, s.tone))
        })
        .collect()
}

/// `from` rolling into `to`, `since_ms` into the roll. A real flap only rolls
/// FORWARD and stops ON its letter, so a column shows the drum glyphs leading up
/// to its target, never noise; a column that isn't changing doesn't move.
fn flap_roll(
    from: &[(Flap, BoardTone)],
    to: &[(Flap, BoardTone)],
    since_ms: u64,
) -> Vec<BoardSegment> {
    let blank = |c: (Flap, BoardTone)| c.0 == BLANK.0;
    let mut cells: Vec<(Flap, BoardTone)> = (0..from.len().max(to.len()))
        .map(|col| {
            let old = from.get(col).copied().unwrap_or(BLANK);
            let new = to.get(col).copied().unwrap_or(BLANK);
            let settle = flap_settle_ms(col);
            // A blank's tone is invisible, so blank-to-blank is "not changing" too.
            let unchanged = old == new || (blank(old) && blank(new));
            // An icon only re-inked takes its new tone at once, so the requires-action
            // lamp blinks through a roll.
            let reinked = matches!(old.0, Flap::Icon(_)) && old.0 == new.0;
            if since_ms >= settle || unchanged || reinked {
                return new;
            }
            let (Flap::Char(target), Flap::Char(_)) = (new.0, old.0) else {
                return old;
            };
            if since_ms < flap_start_ms(col) {
                return old;
            }
            let flips_left = (settle - since_ms).div_ceil(FLAP_TICK_MS);
            drum_glyph(target, flips_left).map_or(old, |ch| (Flap::Char(ch), BoardTone::Dim))
        })
        .collect();
    while cells.last().is_some_and(|&c| blank(c)) {
        cells.pop();
    }
    let mut segs: Vec<BoardSegment> = Vec::new();
    for (cell, tone) in cells {
        match (cell, segs.last_mut()) {
            (Flap::Icon(icon), _) => segs.push(BoardSegment::icon(icon, tone)),
            (
                Flap::Char(ch),
                Some(BoardSegment {
                    content: Content::Text(text),
                    tone: last,
                }),
            ) if *last == tone => text.push(ch),
            (Flap::Char(ch), _) => segs.push(BoardSegment::new(ch.to_string(), tone)),
        }
    }
    segs
}

/// L2's two lines around a hand-over, and the roll between them in wall ms.
struct HandOver {
    showing: Vec<BoardSegment>,
    next: Vec<BoardSegment>,
    roll: std::ops::Range<u64>,
}

impl HandOver {
    /// The one the half at `wall_ms` ends in — see [`FLAP_HALF_MS`] for the
    /// timeline, stretched to `pace` wall ms per ms of loop time. `None` where L2
    /// stays on the tally.
    ///
    /// The roll reads the wall clock, not the motion's beat: a slow beat's few
    /// steps would hold each drum glyph long enough to read as garbled text.
    fn at(counts: StateCounts, lit: bool, wall_ms: u64, pace: u64) -> Option<Self> {
        let half_ms = FLAP_HALF_MS * pace;
        let half = wall_ms / half_ms;
        let tally = board_mood_segments(counts, lit);
        let persona = board_persona_segments(OfficeMood::of(counts), half / 2, lit)?;
        let (showing, next) = if half.is_multiple_of(2) {
            (tally, persona)
        } else {
            (persona, tally)
        };
        let end = (half + 1) * half_ms;
        let cols = usize::max(segs_cells(&showing), segs_cells(&next));
        Some(Self {
            showing,
            next,
            roll: end - flap_roll_ms(cols)..end,
        })
    }
}

/// L2 at `wall_ms`, its requires-action lamp `lit`: [`HandOver::at`].
fn board_mood_at(counts: StateCounts, lit: bool, wall_ms: u64, pace: u64) -> Vec<BoardSegment> {
    let Some(HandOver {
        showing,
        next,
        roll,
    }) = HandOver::at(counts, lit, wall_ms, pace)
    else {
        return board_mood_segments(counts, lit);
    };
    match wall_ms.checked_sub(roll.start) {
        Some(since_ms) => flap_roll(&flap_cells(&showing), &flap_cells(&next), since_ms),
        None => showing,
    }
}

/// When the sign over `counts` next changes between `motion`'s beats: the roll
/// `now` is in, else the next one; `None` where L2 never rolls.
pub(crate) fn next_roll(
    counts: StateCounts,
    motion: crate::anim::Motion,
    now: SystemTime,
) -> Option<std::ops::Range<SystemTime>> {
    let at = |ms| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms);
    let roll = HandOver::at(counts, true, crate::anim::epoch_ms(now), motion.pace()?)?.roll;
    Some(at(roll.start)..at(roll.end))
}

/// Assemble the whole board model. `of_floors` is the drawn floor's `FloorPlace::of_floors`,
/// `(floor, floors)` counted from 1, `None` drawing none; `headline` is the day's count in
/// words, which yields first when the row can't hold it; `gateway` is the
/// [`gateway_rollup`](crate::tally::gateway_rollup), where `None` suppresses the
/// chip; `now` under `motion` drives L2's flap. The context separators (`"  "`)
/// are baked into each following segment so painters just concatenate.
pub fn build_board(
    counts: StateCounts,
    uptime_secs: u64,
    of_floors: Option<(usize, usize)>,
    headline: Option<&str>,
    gateway: Option<DaemonState>,
    motion: crate::anim::Motion,
    now: SystemTime,
) -> BoardModel {
    let mut context = vec![BoardSegment::new(
        format!("up {}", compact_hms(uptime_secs)),
        BoardTone::Dim,
    )];
    if let Some((floor, floors)) = of_floors {
        context.push(BoardSegment::new(
            format!("  F{floor}/{floors}"),
            BoardTone::Dim,
        ));
    }
    let chip = gateway.map_or_else(Vec::new, |state| {
        let tone = gateway_tone(state);
        vec![
            BoardSegment::new("  ", tone),
            BoardSegment::icon(Icon::Gateway, tone),
            BoardSegment::new(format!("gw {}", gateway_label(state)), tone),
        ]
    });
    let headline = headline
        .map(|headline| BoardSegment::new(format!("  {headline}"), BoardTone::Dim))
        .filter(|headline| {
            let row = [&context[..], std::slice::from_ref(headline), &chip[..]].concat();
            segs_cells(&row) <= crate::layout::NEON_PANEL_INNER_W as usize
        });
    context.extend(headline);
    context.extend(chip);
    let lit = lamp_lit(motion.beat(now).ms());
    let mood = match motion.pace() {
        Some(pace) => board_mood_at(counts, lit, crate::anim::epoch_ms(now), pace),
        None => board_mood_segments(counts, lit),
    };
    BoardModel {
        brand: BoardSegment::new(BOARD_BRAND, BoardTone::Brand),
        star: board_star(),
        mood,
        context,
    }
}

/// The board of an office whose host has signals of it. Its first line always
/// says whether anybody needs the user; the two under it take turns: how the
/// office does, then what each session is on.
fn brief_board(
    brief: &Brief,
    signals: &Signals,
    motion: crate::anim::Motion,
    now: SystemTime,
) -> BoardModel {
    let cells = usize::from(crate::layout::NEON_PANEL_INNER_W);
    let ms = crate::anim::epoch_ms(now);
    let brand = match brief.next(ms) {
        Some((turn, project, others)) => {
            let more = if others > 0 {
                format!(" +{others}")
            } else {
                String::new()
            };
            let says = turn.says(project, ms, cells - more.len());
            BoardSegment::new(says + &more, BoardTone::RequiresAction)
        }
        None => BoardSegment::new("Nobody needs you", BoardTone::Running),
    };
    let pages = brief.tasks.len() as u64 + 1;
    let page = |nth: u64| match usize::try_from(nth % pages).unwrap_or(0) {
        0 => [brief_work(brief, cells), vec![brief_shipped(signals, now)]],
        nth => brief_task(&brief.tasks[nth - 1], cells),
    };
    let nth = ms / PAGE_MS;
    let [mood, context] = match brief_roll(brief, motion, now) {
        Some(roll) if roll.contains(&now) => {
            let since_ms = crate::anim::elapsed_ms(now, roll.start);
            let (from, to) = (page(nth), page(nth + 1));
            std::array::from_fn(|row| {
                flap_roll(&flap_cells(&from[row]), &flap_cells(&to[row]), since_ms)
            })
        }
        _ => page(nth),
    };
    BoardModel {
        brand,
        star: Vec::new(),
        mood,
        context,
    }
}

/// How long a page of the briefing stays, its roll into the next included.
const PAGE_MS: u64 = 7_000;

/// When the briefing's page at `now` rolls into the next; `None` where it has
/// one alone, or nothing moves.
pub(crate) fn brief_roll(
    brief: &Brief,
    motion: crate::anim::Motion,
    now: SystemTime,
) -> Option<std::ops::Range<SystemTime>> {
    motion.pace().filter(|_| !brief.tasks.is_empty())?;
    let end = (crate::anim::epoch_ms(now) / PAGE_MS + 1) * PAGE_MS;
    let long = flap_roll_ms(usize::from(crate::layout::NEON_PANEL_INNER_W));
    let at = |ms| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms);
    Some(at(end - long)..at(end))
}

fn brief_shipped(signals: &Signals, now: SystemTime) -> BoardSegment {
    let says = match crate::brief::shipped(signals, now) {
        Some((count, ago_ms)) => {
            let last = if ago_ms < 60_000 {
                "just now".to_owned()
            } else {
                format!("{} ago", crate::brief::spent(ago_ms))
            };
            format!("{count} shipped, last {last}")
        }
        None => "Nothing shipped today".to_owned(),
    };
    BoardSegment::new(says, BoardTone::Idle)
}

/// The most cells a project's name takes before its task.
const TASK_NAME_MAX: u16 = 14;

/// `task` over two lines of `cells`, its project's name first.
fn brief_task(task: &crate::brief::Task, cells: usize) -> [Vec<BoardSegment>; 2] {
    let name = Nameplate::bare(&task.project);
    let name = format!("{}: ", name.fit(TASK_NAME_MAX).trim_end());
    let left = cells.saturating_sub(usize::from(crate::display::text::cells(&name)));
    let (first, rest) = broken(&task.says, left);
    let (second, over) = broken(rest, cells);
    let second = if over.is_empty() {
        second.to_owned()
    } else {
        format!("{}\u{2026}", cut(rest, cells - 1).trim_end())
    };
    let says = |text: String| BoardSegment::new(text, BoardTone::Idle);
    [
        vec![
            BoardSegment::new(name, BoardTone::Project(task.hue)),
            says(first.to_owned()),
        ],
        vec![says(second)],
    ]
}

/// As much of `text`'s start as `cells` take.
fn cut(text: &str, cells: usize) -> &str {
    let mut end = 0;
    for (at, c) in text.char_indices() {
        let next = at + c.len_utf8();
        if usize::from(crate::display::text::cells(&text[..next])) > cells {
            break;
        }
        end = next;
    }
    &text[..end]
}

/// `text` broken after the last word that `cells` hold, or within one that is
/// longer than a line; and what is left of it.
fn broken(text: &str, cells: usize) -> (&str, &str) {
    let line = cut(text, cells);
    if line.len() == text.len() {
        return (text, "");
    }
    let ends_word = text[line.len()..].starts_with(' ');
    let at = match line.rfind(' ') {
        Some(space) if !ends_word => space,
        // Nothing of a long word goes on a line another begins.
        None if !ends_word && cells < usize::from(crate::layout::NEON_PANEL_INNER_W) => 0,
        _ => line.len(),
    };
    (text[..at].trim_end(), text[at..].trim_start())
}

/// Who works and who is in trouble, by its project's name where it is one.
fn brief_work(brief: &Brief, cells: usize) -> Vec<BoardSegment> {
    let tone = if brief.working > 0 {
        BoardTone::Running
    } else {
        BoardTone::Idle
    };
    let working = format!("{} working", brief.working);
    let word = |trouble| match trouble {
        Trouble::Stuck => " stuck",
        Trouble::Failing => " failing",
    };
    if let Some((trouble, project)) = brief.only_trouble() {
        let word = word(trouble);
        let left = cells.saturating_sub(working.len() + 2 + word.len());
        let name = Nameplate::bare(project);
        let name = name.fit(u16::try_from(left).unwrap_or(0));
        let says = format!("  {}{word}", name.trim_end());
        return vec![
            BoardSegment::new(working, tone),
            BoardSegment::new(says, BoardTone::Warn),
        ];
    }
    let mut segs = vec![BoardSegment::new(working, tone)];
    for trouble in [Trouble::Stuck, Trouble::Failing] {
        let count = brief.count(trouble);
        if count > 0 {
            let says = format!("  {count}{}", word(trouble));
            segs.push(BoardSegment::new(says, BoardTone::Warn));
        }
    }
    if segs_cells(&segs) > cells {
        segs[0] = BoardSegment::new(format!("{} work", brief.working), tone);
    }
    segs
}

/// The wall board every painter shows over `drawn`, the floor it draws: that
/// floor's tally, uptime and place among the building's floors (none in a
/// one-floor office), and the office's `gateway`
/// ([`office_gateway`](crate::tally::office_gateway)); or the whole office's
/// briefing, where its host has signals of it.
pub(crate) fn wall_board(
    drawn: &crate::floor::FloorScene,
    gateway: Option<DaemonState>,
    motion: crate::anim::Motion,
    now: SystemTime,
) -> BoardModel {
    if let Some(brief) = drawn.brief() {
        return brief_board(brief, &drawn.scene().signals, motion, now);
    }
    let place = drawn.floor_place();
    let drawn = drawn.scene();
    let headline = drawn.today.and_then(today_headline);
    build_board(
        scene_stats(drawn),
        scene_uptime_secs(drawn, now),
        place.of_floors(),
        headline.as_deref(),
        gateway,
        motion,
        now,
    )
}

impl BoardModel {
    /// Its lines as the frame shows them on `board`, the neon sign's dark
    /// interior ([`SceneLayout::board`](crate::layout::SceneLayout::board)),
    /// each kept to `within`: the brand at its top-left, the star flush to
    /// its right, then the mood and the context a cell row each.
    pub fn runs(
        &self,
        theme: &Theme,
        board: crate::layout::Bounds,
        within: crate::layout::Bounds,
    ) -> Vec<crate::display::TextRun> {
        use crate::display::{Align, TextRole, TextRun, TextSpan};
        use crate::layout::CELL_ROWS;
        let span = |s: &BoardSegment| TextSpan {
            content: s.content.clone(),
            ink: s.tone.rgb(theme),
        };
        let line = |n: u16| crate::layout::Point {
            x: board.x,
            y: board.y + n * CELL_ROWS,
        };
        let run = |at, align, spans, role| TextRun {
            at,
            align,
            within,
            spans,
            plate: None,
            ring: None,
            zoom: 1,
            role,
        };
        let mut runs = vec![
            run(
                line(0),
                Align::Left,
                vec![span(&self.brand)],
                TextRole::Brand,
            ),
            run(
                crate::layout::Point {
                    x: board.x + board.width,
                    ..line(0)
                },
                Align::Right,
                self.star.iter().map(span).collect(),
                TextRole::Star,
            ),
            run(
                line(1),
                Align::Left,
                self.mood.iter().map(span).collect(),
                TextRole::Board,
            ),
            run(
                line(2),
                Align::Left,
                self.context.iter().map(span).collect(),
                TextRole::Board,
            ),
        ];
        // A briefing has none, nor anything a click there would open.
        runs.retain(|run| !run.spans.is_empty());
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Motion;
    use pixtuoid_core::signals::{AgentSignals, Failing, Wait, WaitKind, Win, WinKind};
    use pixtuoid_core::state::Today;

    /// Every face L2 can show — tally, persona, each drum glyph mid-roll — is
    /// one cell per char inside the sign's interior, or a roll shoves the row
    /// (`board_mood_segments`'s claim).
    #[test]
    fn every_l2_face_is_one_cell_per_char() {
        use crate::display::text::cells;
        const A_MINUTE_MS: u64 = 60_000;
        const FRAME_MS: usize = crate::anim::PAINT_FRAME_MS as usize;
        let offices = [(0, 0, 0), (0, 0, 3), (4, 0, 6), (4, 2, 6), (1, 1, 0)];
        for (running, requires_action, idle) in offices {
            let counts = StateCounts {
                running,
                requires_action,
                idle,
                exiting: 0,
                total: running + requires_action + idle,
            };
            for ms in (0..A_MINUTE_MS).step_by(FRAME_MS) {
                let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms);
                let model = build_board(counts, 0, None, None, None, Motion::Full, now);
                let l2: String = model.mood.iter().map(|s| s.text()).collect();
                let n = usize::from(cells(&l2));
                assert_eq!(n, l2.chars().count(), "{l2:?} at {ms}ms");
                assert!(
                    n <= usize::from(crate::layout::NEON_PANEL_INNER_W),
                    "{l2:?} at {ms}ms"
                );
            }
        }
    }

    fn mood_text(counts: StateCounts) -> String {
        board_mood_segments(counts, true)
            .into_iter()
            .map(|s| s.text().to_owned())
            .collect()
    }

    fn counts(running: usize, requires_action: usize, idle: usize) -> StateCounts {
        StateCounts {
            running,
            requires_action,
            idle,
            exiting: 0,
            total: running + requires_action + idle,
        }
    }

    fn text_of(segs: &[BoardSegment]) -> String {
        segs.iter().map(|s| s.text()).collect()
    }

    fn persona_of(c: StateCounts) -> Vec<BoardSegment> {
        board_persona_segments(OfficeMood::of(c), 0, true).expect("this office has a persona line")
    }

    /// How long the roll between `c`'s tally and its first persona line takes.
    fn roll_ms(c: StateCounts) -> u64 {
        let tally = text_of(&board_mood_segments(c, true)).chars().count();
        let persona = text_of(&persona_of(c)).chars().count();
        flap_roll_ms(tally.max(persona))
    }

    /// L2 at `ms` under full motion.
    fn board_mood_at(c: StateCounts, ms: u64) -> Vec<BoardSegment> {
        super::board_mood_at(c, lamp_lit(ms), ms, 1)
    }

    /// Calm holds each line longer than full, and rolls between them as fast:
    /// drum glyphs never linger.
    #[test]
    fn calm_rolls_as_fast_as_full() {
        let c = counts(3, 0, 3);
        let lines: Vec<String> = std::iter::once(mood_text(c))
            .chain((0..PERSONA_RUNNING_MANY.len() as u64).map(|pick| {
                text_of(&board_persona_segments(OfficeMood::of(c), pick, true).expect("fits"))
            }))
            .collect();
        let longest_roll = |motion: Motion| {
            const STEP_MS: u64 = 10;
            let (mut longest, mut rolling) = (0, 0);
            for ms in (0..60_000).step_by(STEP_MS as usize) {
                let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms);
                let shown = text_of(&build_board(c, 0, None, None, None, motion, now).mood);
                rolling = if lines.contains(&shown) {
                    0
                } else {
                    rolling + STEP_MS
                };
                longest = longest.max(rolling);
            }
            longest
        };
        let calm = longest_roll(Motion::Calm);
        assert!(calm > 0, "calm still rolls");
        assert!(calm < 1_000, "{calm}ms");
        assert!(calm <= longest_roll(Motion::Full));
    }

    /// A roll touches a few columns at a time: ahead of them the old line still
    /// reads, behind them the new one.
    #[test]
    fn a_roll_is_a_narrow_wave() {
        let c = counts(4, 2, 6);
        let most = (FLAP_SPIN_MS.div_ceil(FLAP_STEP_MS)) as usize;
        for since in 0..roll_ms(c) {
            let spinning: usize = board_mood_at(c, FLAP_HALF_MS - roll_ms(c) + since)
                .iter()
                .filter(|s| s.tone == BoardTone::Dim)
                .flat_map(|s| s.text().chars())
                .filter(char::is_ascii_alphanumeric)
                .count();
            assert!(spinning <= most, "{spinning} columns at {since}ms");
        }
    }

    /// The capture instants `scripts/media.json` NAMES, in ms past the hour grid
    /// gen-media's clocks sit on: a still's own hour, a clip's `poster` second, a
    /// wasm still's `t0_ms + advance_ms`. Read from the manifest so a new poster
    /// time is covered the day it lands; `None` on a crates.io-packaged run, which
    /// ships no `scripts/`.
    fn committed_frame_offsets_ms() -> Option<Vec<u64>> {
        const MANIFEST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/media.json");
        let raw = std::fs::read_to_string(MANIFEST).ok()?;
        let jobs: serde_json::Value = serde_json::from_str(&raw).expect("media.json is JSON");
        let mut offsets = vec![0];
        for job in jobs.as_array().expect("media.json is an array") {
            let base = job["t0_ms"].as_u64().unwrap_or(0) % crate::anim::HOUR_MS;
            if let Some(poster_secs) = job["poster"].as_f64() {
                offsets.push(base + (poster_secs * 1000.0) as u64);
            }
            if let Some(advance_ms) = job["advance_ms"].as_u64() {
                offsets.push(base + advance_ms);
            }
        }
        assert!(
            offsets.len() > 1,
            "the manifest still names poster/advance times"
        );
        Some(offsets)
    }

    #[test]
    fn the_brand_carries_no_version_so_a_release_cannot_drift_committed_media() {
        assert_eq!(BOARD_BRAND, "pixtuoid");
        assert!(!BOARD_BRAND.contains(env!("CARGO_PKG_VERSION")));
        let b = build_board(
            counts(1, 0, 0),
            0,
            None,
            None,
            None,
            Motion::Full,
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(b.brand.text(), BOARD_BRAND);
    }

    #[test]
    fn mood_is_alert_over_running_over_calm_over_empty() {
        assert_eq!(
            OfficeMood::of(counts(3, 2, 5)),
            OfficeMood::Alert { requires_action: 2 }
        );
        assert_eq!(
            OfficeMood::of(counts(3, 0, 5)),
            OfficeMood::Running { running: 3 }
        );
        assert_eq!(OfficeMood::of(counts(0, 0, 5)), OfficeMood::Calm);
        assert_eq!(OfficeMood::of(counts(0, 0, 0)), OfficeMood::Empty);
        let walkout_only = StateCounts {
            exiting: 2,
            total: 2,
            ..StateCounts::default()
        };
        assert_eq!(
            OfficeMood::of(walkout_only),
            OfficeMood::Empty,
            "a walkout isn't the mood"
        );
    }

    #[test]
    fn l2_holds_the_tally_then_the_persona_and_rolls_only_between_them() {
        let c = counts(4, 2, 6);
        let mood = OfficeMood::of(c);
        // Each face as `ms` shows its requires-action lamp, which blinks underneath.
        let tally = |ms| board_mood_segments(c, lamp_lit(ms));
        let persona = |ms| board_persona_segments(mood, 0, lamp_lit(ms)).expect("fits");
        assert_ne!(tally(0), persona(0));
        let at = |ms| board_mood_at(c, ms);
        let roll_starts = FLAP_HALF_MS - roll_ms(c);
        assert_eq!(at(0), tally(0), "an even half OPENS on the settled tally");
        let held = roll_starts - 1;
        assert_eq!(at(held), tally(held), "held until the roll");
        let rolling = roll_starts + FLAP_TICK_MS;
        assert_ne!(at(rolling), tally(rolling), "rolling");
        let last = FLAP_HALF_MS - 1;
        assert_ne!(at(last), persona(last), "last column still rolling");
        assert_eq!(
            at(FLAP_HALF_MS),
            persona(FLAP_HALF_MS),
            "the roll ENDS on the hand-over"
        );
        let held = FLAP_HALF_MS + roll_starts - 1;
        assert_eq!(at(held), persona(held), "held until the roll");
        let last = 2 * FLAP_HALF_MS - 1;
        assert_ne!(at(last), tally(last), "last column still rolling back");
        assert_eq!(
            at(2 * FLAP_HALF_MS),
            tally(2 * FLAP_HALF_MS),
            "and the next pair opens settled"
        );
    }

    #[test]
    fn the_persona_pool_rotates_once_per_pair_of_halves() {
        let c = counts(4, 0, 6);
        let shown = |pair: u64| board_mood_at(c, (2 * pair + 1) * FLAP_HALF_MS);
        assert_eq!(
            shown(0),
            board_persona_segments(OfficeMood::of(c), 0, true).unwrap()
        );
        assert_eq!(
            shown(1),
            board_persona_segments(OfficeMood::of(c), 1, true).unwrap()
        );
        assert_ne!(shown(0), shown(1));
    }

    #[test]
    fn a_roll_settles_left_to_right_in_dim_and_never_outgrows_the_panel() {
        let c = counts(4, 2, 6);
        let persona = text_of(&persona_of(c));
        let mid = FLAP_HALF_MS - roll_ms(c) / 2;
        let cells: Vec<(char, BoardTone)> = board_mood_at(c, mid)
            .iter()
            .flat_map(|s| s.text().chars().map(move |ch| (ch, s.tone)))
            .collect();
        let settled = persona
            .chars()
            .zip(cells.iter())
            .take_while(|(want, (got, _))| want == got)
            .count();
        assert!(
            settled > 0 && settled < persona.chars().count(),
            "mid-roll the LEFT has landed and the right has not: {settled}"
        );
        let rolling = cells[settled..]
            .iter()
            .find(|(_, tone)| *tone == BoardTone::Dim)
            .expect("a rolling flap is dim");
        assert!(
            rolling.0.is_ascii_alphanumeric() || rolling.0 == ' ',
            "a rolling flap shows a drum glyph: {rolling:?}"
        );
        for ms in (0..2 * FLAP_HALF_MS).step_by(FLAP_TICK_MS as usize / 2) {
            let w = text_of(&board_mood_at(c, ms)).chars().count();
            assert!(
                w <= crate::layout::NEON_PANEL_INNER_W as usize,
                "{w} cols at {ms}ms"
            );
        }
    }

    #[test]
    fn the_last_flip_before_a_letter_lands_is_its_drum_predecessor() {
        let c = counts(0, 0, 3);
        let persona = text_of(&persona_of(c));
        let (col, target) = persona
            .chars()
            .enumerate()
            .find(|(_, ch)| ch.is_ascii_alphabetic())
            .expect("a persona line has a letter");
        let just_before = FLAP_HALF_MS - roll_ms(c) + flap_settle_ms(col) - 1;
        let shown = text_of(&board_mood_at(c, just_before))
            .chars()
            .nth(col)
            .expect("the column exists mid-roll");
        let predecessor = match target {
            'a' => 'z',
            'A' => 'Z',
            letter => char::from(letter as u8 - 1),
        };
        assert_eq!(shown, predecessor, "{target:?} lands after {predecessor:?}");
    }

    #[test]
    fn a_column_blank_on_both_sides_stays_blank_through_the_roll() {
        let c = counts(4, 2, 6);
        let tally = text_of(&board_mood_segments(c, true));
        let persona = text_of(&persona_of(c));
        let cell = |text: &str, col: usize| text.chars().nth(col).unwrap_or(' ');
        let cols = tally.chars().count().max(persona.chars().count());
        // Not the last column: a roll's trailing blanks are trimmed, which would
        // pass this vacuously.
        let col = (0..cols - 1)
            .find(|&col| cell(&tally, col) == ' ' && cell(&persona, col) == ' ')
            .expect("the fixture pair shares an interior blank column");
        let while_it_would_roll = FLAP_HALF_MS - roll_ms(c) + flap_settle_ms(col) / 2;
        let rolling = text_of(&board_mood_at(c, while_it_would_roll));
        assert_eq!(rolling.chars().nth(col), Some(' '));
    }

    #[test]
    fn a_persona_line_fits_the_panel_or_is_withheld() {
        for n in [1usize, 2, 999, usize::MAX] {
            for mood in [
                OfficeMood::Alert { requires_action: n },
                OfficeMood::Running { running: n },
                OfficeMood::Calm,
            ] {
                for pick in 0..8 {
                    let Some(line) = board_persona_segments(mood, pick, true) else {
                        continue;
                    };
                    let line = text_of(&line);
                    assert!(
                        line.chars().count() <= crate::layout::NEON_PANEL_INNER_W as usize,
                        "{mood:?}/{pick}: {line:?}"
                    );
                }
            }
        }
        assert!(board_persona_segments(OfficeMood::Running { running: 999 }, 1, true).is_some());
        let absurd = OfficeMood::Alert {
            requires_action: usize::MAX,
        };
        assert_eq!(
            board_persona_segments(absurd, 0, true),
            None,
            "withheld, not clipped"
        );
    }

    #[test]
    fn an_office_without_a_persona_never_leaves_the_tally() {
        let absurd = StateCounts {
            requires_action: usize::MAX,
            total: usize::MAX,
            ..StateCounts::default()
        };
        for c in [StateCounts::default(), absurd] {
            for ms in (0..2 * FLAP_HALF_MS).step_by(FLAP_TICK_MS as usize) {
                let tally = board_mood_segments(c, lamp_lit(ms));
                assert_eq!(board_mood_at(c, ms), tally, "{ms}ms");
            }
        }
    }

    #[test]
    fn a_counted_persona_line_reads_glyph_count_text() {
        let line = board_persona_segments(OfficeMood::Alert { requires_action: 3 }, 0, true)
            .expect("fits");
        assert_eq!(text_of(&line), "\u{25b2} 3 agents need you!");
        let line =
            board_persona_segments(OfficeMood::Running { running: 12 }, 1, true).expect("fits");
        assert_eq!(text_of(&line), "\u{25cf} 12 brains running");
    }

    #[test]
    fn one_agent_is_never_pluralised() {
        for pick in 0..8 {
            for mood in [
                OfficeMood::Alert { requires_action: 1 },
                OfficeMood::Running { running: 1 },
            ] {
                let line = text_of(&board_persona_segments(mood, pick, true).expect("fits"));
                assert!(!line.contains("1 "), "{mood:?}/{pick}: {line:?}");
            }
        }
    }

    #[test]
    fn no_committed_frame_catches_l2_mid_roll() {
        let Some(offsets) = committed_frame_offsets_ms() else {
            eprintln!("skipping: scripts/media.json not present (packaged build)");
            return;
        };
        let widest_roll = flap_roll_ms(crate::layout::NEON_PANEL_INNER_W as usize);
        for offset in offsets {
            let into_half = offset % FLAP_HALF_MS;
            assert!(
                into_half + widest_roll < FLAP_HALF_MS,
                "a frame at +{offset}ms lands {into_half}ms into a half — inside the roll"
            );
        }
        assert_eq!(
            board_mood_at(counts(4, 2, 6), 0),
            board_mood_segments(counts(4, 2, 6), true),
            "and a frame ON the hour grid shows the tally"
        );
    }

    #[test]
    fn uptime_is_the_oldest_in_scene_agent_in_whole_seconds() {
        use pixtuoid_core::state::{ActivityState, FloorDesk};
        use pixtuoid_core::{AgentId, AgentSlot};
        use std::path::PathBuf;
        use std::sync::Arc;
        use std::time::Duration;
        fn slot(secs: u64) -> AgentSlot {
            AgentSlot {
                agent_id: AgentId::from_transcript_path(&format!("/p/{secs}.jsonl")),
                source: Arc::from("claude-code"),
                session_id: Arc::from("s"),
                cwd: Arc::from(PathBuf::from("/p").as_path()),
                label: "l".into(),
                state: ActivityState::Idle,
                state_started_at: SystemTime::UNIX_EPOCH,
                last_event_at: SystemTime::UNIX_EPOCH,
                created_at: SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
                arrived_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
                exiting_at: None,
                desk: Some(FloorDesk::new(0, 0)),
                tool_call_count: 0,
                running_ms: 0,
                unknown_cwd: false,
                project: None,
                parent_id: None,
                pid: None,
                model: None,
                effort: None,
                ultracode: false,
                tokens_used: 0,
                last_usage: None,
            }
        }
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let mut scene = SceneState::uniform(16);
        for s in [slot(40), slot(10)] {
            scene.agents.insert(s.agent_id, s);
        }
        assert_eq!(scene_uptime_secs(&scene, now), 90);
        assert_eq!(scene_uptime_secs(&SceneState::uniform(16), now), 0);
    }

    #[test]
    fn mood_echoes_counts_with_requires_action_beacon_leading() {
        let c = StateCounts {
            running: 3,
            requires_action: 2,
            idle: 5,
            exiting: 1,
            total: 11,
        };
        let segs = board_mood_segments(c, true);
        let text = mood_text(c);
        assert!(
            text.contains("\u{25b2}2 req"),
            "requires-action beacon: {text}"
        );
        assert!(text.contains("\u{25cf}3 run"), "running: {text}");
        assert!(text.contains("\u{25cb}5 idle"), "idle: {text}");
        assert!(!text.contains("exit"), "no exiting on the mood: {text}");
        let w = text.find('\u{25b2}').unwrap();
        let a = text.find('\u{25cf}').unwrap();
        assert!(w < a, "requires-action leads running: {text}");
        let tone_of = |glyph: char| {
            segs.iter()
                .find(|s| s.text().starts_with(glyph))
                .map(|s| s.tone)
        };
        assert_eq!(tone_of('\u{25b2}'), Some(BoardTone::RequiresAction));
        assert_eq!(tone_of('\u{25cf}'), Some(BoardTone::Running));
        assert_eq!(tone_of('\u{25cb}'), Some(BoardTone::Idle));
    }

    /// A lamp re-inked mid-roll shows its new tone at once: a roll never
    /// holds a blink.
    #[test]
    fn a_lamp_blinks_through_a_roll() {
        let rolled = flap_roll(
            &[(Flap::Icon(Icon::Alert), BoardTone::RequiresAction)],
            &[(Flap::Icon(Icon::Alert), BoardTone::Dim)],
            0,
        );
        assert_eq!(rolled, [BoardSegment::icon(Icon::Alert, BoardTone::Dim)]);
    }

    /// The requires-action lamp blinks, dim while it is off; the others hold.
    #[test]
    fn the_requires_action_lamp_blinks() {
        let c = counts(1, 1, 1);
        let lamps = |ms| -> Vec<BoardTone> {
            board_mood_at(c, ms)
                .into_iter()
                .filter(|s| matches!(s.content, Content::Icon(_)))
                .map(|s| s.tone)
                .collect()
        };
        use BoardTone::{Dim, Idle, RequiresAction, Running};
        assert_eq!(lamps(0), [RequiresAction, Running, Idle]);
        assert_eq!(lamps(BLINK_HALF_MS), [Dim, Running, Idle]);
        assert_eq!(lamps(2 * BLINK_HALF_MS), [RequiresAction, Running, Idle]);
    }

    #[test]
    fn mood_calm_office_drops_the_beacon() {
        let c = StateCounts {
            running: 1,
            requires_action: 0,
            idle: 2,
            exiting: 0,
            total: 3,
        };
        let text = mood_text(c);
        assert!(
            !text.contains('\u{25b2}'),
            "no beacon when nobody waits: {text}"
        );
        assert!(text.contains("\u{25cf}1 run") && text.contains("\u{25cb}2 idle"));
    }

    #[test]
    fn mood_empty_office_reads_plainly_and_is_dim() {
        let segs = board_mood_segments(StateCounts::default(), true);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text(), "\u{2014} office empty \u{2014}");
        assert_eq!(segs[0].tone, BoardTone::Dim);
    }

    #[test]
    fn mood_big_office_abbreviates_to_fit_the_panel_interior() {
        let c = StateCounts {
            running: 150,
            requires_action: 150,
            idle: 150,
            exiting: 0,
            total: 450,
        };
        let text = mood_text(c);
        let width = text.chars().count();
        assert!(
            width <= crate::layout::NEON_PANEL_INNER_W as usize,
            "fits the panel interior: {text} = {width}"
        );
        assert!(text.contains("\u{25b2}150 rq"), "abbreviated big-N: {text}");
    }

    #[test]
    fn gateway_tone_mirrors_the_footer_severity_map() {
        assert_eq!(gateway_tone(DaemonState::Idle), BoardTone::Idle);
        assert_eq!(gateway_tone(DaemonState::Running), BoardTone::Running);
        assert_eq!(gateway_tone(DaemonState::Degraded), BoardTone::Warn);
        assert_eq!(gateway_tone(DaemonState::Down), BoardTone::Warn);
        assert_eq!(gateway_label(DaemonState::Idle), "ok");
        assert_eq!(gateway_label(DaemonState::Down), "down");
        let theme = crate::theme::theme_by_name("normal").expect("normal theme");
        for st in [
            DaemonState::Idle,
            DaemonState::Running,
            DaemonState::Degraded,
            DaemonState::Down,
        ] {
            assert_eq!(
                crate::footer::FooterTone::Gateway(st).rgb(theme),
                gateway_tone(st).rgb(theme),
                "board and footer must resolve the same gateway color for {st:?}"
            );
        }
    }

    #[test]
    fn build_board_assembles_all_three_rows() {
        let c = StateCounts {
            running: 2,
            requires_action: 0,
            idle: 1,
            exiting: 0,
            total: 3,
        };
        let b = build_board(
            c,
            3661,
            None,
            None,
            None,
            Motion::Full,
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(b.brand.tone, BoardTone::Brand);
        assert_eq!(
            b.mood,
            board_mood_segments(c, true),
            "the epoch is a whole hour"
        );
        assert_eq!(text_of(&b.star), "\u{2605} Star");
        assert!(b.star.iter().all(|s| s.tone == BoardTone::Star));
        assert_eq!(b.context.len(), 1);
        assert_eq!(b.context[0].text(), "up 1h1m");
        assert_eq!(b.context[0].tone, BoardTone::Dim);

        let b2 = build_board(
            c,
            30,
            Some((2, 3)),
            None,
            Some(DaemonState::Running),
            Motion::Full,
            SystemTime::UNIX_EPOCH,
        );
        let ctx: String = b2.context.iter().map(BoardSegment::text).collect();
        assert_eq!(ctx, "up <1m  F2/3  \u{2b22}gw run");
        let chip = b2.context.last().unwrap();
        assert_eq!(chip.tone, BoardTone::Running, "running gateway chip tone");
    }

    fn context_with(today: &str, gateway: Option<DaemonState>) -> Vec<BoardSegment> {
        build_board(
            counts(1, 0, 0),
            30,
            Some((2, 3)),
            Some(today),
            gateway,
            Motion::Full,
            SystemTime::UNIX_EPOCH,
        )
        .context
    }

    #[test]
    fn today_follows_the_floor_in_the_dim_of_its_neighbours() {
        let context = context_with("38 tool calls", None);
        assert_eq!(text_of(&context), "up <1m  F2/3  38 tool calls");
        let today = context.last().expect("a segment");
        assert_eq!(today.tone, BoardTone::Dim);
    }

    /// Both sides of the row's edge, from the panel's own width.
    #[test]
    fn today_drops_first_and_only_past_the_rows_edge() {
        let gateway = Some(DaemonState::Idle);
        let without = text_of(&context_with("", gateway)).replacen("    ", "  ", 1);
        let width = usize::from(crate::layout::NEON_PANEL_INNER_W);
        let taken = segs_cells(&context_with("", gateway)) - "  ".len();
        let room = width - taken - "  ".len();

        let fits = "x".repeat(room);
        let row = text_of(&context_with(&fits, gateway));
        assert!(row.contains(&format!("  {fits}  ")), "{row:?}");
        assert_eq!(segs_cells(&context_with(&fits, gateway)), width);

        let over = "x".repeat(room + 1);
        assert_eq!(text_of(&context_with(&over, gateway)), without);
    }

    fn board_of(today: Option<Today>) -> String {
        let mut scene = SceneState::uniform(16);
        scene.today = today;
        let board = wall_board(
            &crate::floor::project_floor_scene(&scene, 0),
            None,
            Motion::Full,
            SystemTime::UNIX_EPOCH,
        );
        text_of(&board.context)
    }

    #[test]
    fn the_wall_board_shows_todays_headline_and_needs_no_clock_of_its_own() {
        let day = jiff::civil::date(2027, 1, 15);
        let row = board_of(Some(Today::new(day, 1_200_000, 38)));
        assert_eq!(row, "up <1m  1.2M tokens");
        assert_eq!(board_of(None), "up <1m");
    }

    /// The briefing of two projects at noon: `signals` for each of its four agents.
    fn briefed(signals: [AgentSignals; 4], wins: Vec<Win>) -> [String; 3] {
        briefed_at(signals, wins, at_noon())
    }

    fn briefed_at(signals: [AgentSignals; 4], wins: Vec<Win>, now: SystemTime) -> [String; 3] {
        let mut scene = SceneState::uniform(4);
        for (n, signals) in signals.into_iter().enumerate() {
            let project = if n < 2 {
                "Daniel Dreamstead I"
            } else {
                "M2Core"
            };
            let mut slot = crate::character::test_support::make_slot_cwd(
                &format!("/{n}.jsonl"),
                &format!("/work/{project}"),
                false,
            );
            slot.project = Some(project.into());
            // One a floor: the briefing is of them all.
            slot.desk = Some(pixtuoid_core::state::FloorDesk::new(n, 0));
            std::sync::Arc::make_mut(&mut scene.signals)
                .agents
                .insert(slot.agent_id, signals);
            scene.agents.insert(slot.agent_id, slot);
        }
        std::sync::Arc::make_mut(&mut scene.signals).wins = wins;
        let drawn = crate::floor::project_floor_scene(&scene, 0);
        let board = wall_board(&drawn, None, Motion::Full, now);
        assert!(board.star.is_empty());
        let rows = [
            board.brand.text().to_owned(),
            text_of(&board.mood),
            text_of(&board.context),
        ];
        for row in &rows {
            assert!(
                row.chars().count() <= usize::from(crate::layout::NEON_PANEL_INNER_W),
                "{row:?}"
            );
        }
        rows
    }

    fn at_noon() -> SystemTime {
        crate::localclock::at_hour(12)
    }

    fn noon_less(minutes: u64) -> u64 {
        crate::anim::epoch_ms(at_noon()) - minutes * 60_000
    }

    fn waits(kind: WaitKind, minutes: u64, idle: bool) -> AgentSignals {
        AgentSignals {
            wait: Some(Wait {
                kind,
                since_ms: noon_less(minutes),
                idle,
            }),
            ..AgentSignals::default()
        }
    }

    #[test]
    fn a_briefing_says_who_needs_the_user_what_is_wrong_and_what_shipped() {
        let done = |minutes| AgentSignals {
            done_ms: Some(noon_less(minutes)),
            ..AgentSignals::default()
        };
        let failing = AgentSignals {
            failing: Some(Failing {
                times: 6,
                since_ms: noon_less(9),
            }),
            ..waits(WaitKind::Job, 1, false)
        };
        let win = |minutes| Win {
            id: minutes,
            project: "M2Core".to_owned(),
            kind: WinKind::Push,
            at_ms: noon_less(minutes),
            title: String::new(),
        };
        let works = || waits(WaitKind::Agent, 1, false);
        assert_eq!(
            briefed([works(), works(), works(), done(1)], Vec::new()),
            ["Nobody needs you", "3 working", "Nothing shipped today"]
        );
        // Yesterday's win is not today's.
        assert_eq!(
            briefed(
                [done(200), works(), done(5), failing.clone()],
                vec![win(13 * 60), win(90), win(12)]
            ),
            [
                "Daniel: your turn 3h 20m +1".to_owned(),
                "1 working  M2Core failing".to_owned(),
                "2 shipped, last 12m ago".to_owned()
            ]
        );
        let stuck = || waits(WaitKind::Agent, 30, true);
        assert_eq!(
            briefed(
                [stuck(), stuck(), waits(WaitKind::User, 3, false), failing],
                Vec::new()
            )[..2],
            ["M2Core asks you 3m", "0 work  2 stuck  1 failing"]
        );
    }

    /// The first line stays while the pages under it take turns, each held, and
    /// one task's text broken between words.
    #[test]
    fn a_briefing_pages_through_what_each_session_is_on() {
        let on = |task: &str| AgentSignals {
            task: Some(task.to_owned()),
            ..waits(WaitKind::Agent, 1, false)
        };
        let page = |nth: u64| {
            let start = crate::anim::epoch_ms(at_noon()).next_multiple_of(PAGE_MS * 3);
            let at = start + nth * PAGE_MS;
            let tasks = [
                on("Improve worlds, flight, landing, shooting and everything else"),
                waits(WaitKind::Agent, 1, false),
                on("Merge W3.5 with shop window fix"),
                waits(WaitKind::Agent, 1, false),
            ];
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(at);
            briefed_at(tasks, Vec::new(), at)
        };
        let top = "Nobody needs you";
        assert_eq!(page(0), [top, "4 working", "Nothing shipped today"]);
        let daniel = page(1);
        assert_eq!(daniel[0], top);
        assert!(daniel[1].starts_with("Daniel"), "{daniel:?}");
        assert!(daniel[2].ends_with('\u{2026}'), "{daniel:?}");
        assert_eq!(page(2), [top, "M2Core: Merge W3.5 with shop", "window fix"]);
        assert_eq!(page(3), page(0));
    }
}
