//! A day of the office played back in about a minute: a [`Day`] turned, moment
//! by moment, into the [`SceneState`] a live office would have held, so every
//! painter draws it as it draws a live one, and a timeline over the picture.
//!
//! Two clocks run: the day's, squeezed by its `TimeMap`, says what happens
//! when, and the real one says when it began for whoever draws, so walks,
//! flights and loops play at their own speed.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pixtuoid_core::signals::{
    AgentSignals, Day, DayAgent, Doing, RunEnd, Span, Talk, Wait, WaitKind, WinKind,
};
use pixtuoid_core::state::reducer::EXIT_GRACE_WINDOW;
use pixtuoid_core::state::{ActivityState, MAX_FLOORS, SlotLabel};
use pixtuoid_core::{AgentId, AgentSlot, SceneState};

use crate::pack::OfficeArt;
use crate::signals::epoch_ms;
use crate::sprite::RgbBuffer;
use crate::theme::Theme;

mod inks;
mod time_map;
pub(crate) mod toll;

pub(crate) use inks::Inks;

use time_map::TimeMap;
use toll::{Mix, Summary};

#[cfg(test)]
mod tests;

/// The least an agent or a run is shown for, however short in the day: long
/// enough to be seen.
const SHOWN_AT_LEAST: Duration = Duration::from_millis(1_500);

/// The least an agent's state is held for: at a day a minute it could turn many
/// times a second, which would only flicker.
const STATE_HELD: Duration = Duration::from_millis(400);

/// How many messages may start on their way in a second.
const TALKS_A_SECOND: usize = 3;

/// How long a message stays among the signals: past any flight drawn of it.
const TOLD_FOR: Duration = Duration::from_secs(10);

/// How long a run that ended stays among them: enough for its rack to show how,
/// and too short for the sky, which would turn on it and snap back.
const RUN_TOLD_FOR: Duration = Duration::from_secs(3);

/// How many of the latest wins stay among the signals.
const WINS_KEPT: usize = 32;

/// The steps of the day a wait is told in: told anew every frame, it would seem
/// to begin at another time in each.
const WAIT_STEP: Duration = Duration::from_mins(5);

/// Something that happens in the day.
#[derive(Debug, Clone, Copy)]
enum Event {
    /// The agent of this index comes in.
    Comes(usize),
    Turns(AgentId, Turn),
    Leaves(AgentId),
    /// The talk, run or win of this index.
    Talk(usize),
    RunStarts(usize),
    RunEnds(usize, bool),
    Win(usize),
}

/// What an agent turns to.
#[derive(Debug, Clone, Copy)]
struct Turn {
    doing: Doing,
    /// Since when in the day.
    from_ms: u64,
    /// What a [`Doing::Wait`] is for, or a [`Doing::Stuck`] was.
    wait: WaitKind,
}

/// A wait on show.
#[derive(Debug)]
struct Waiting {
    kind: WaitKind,
    /// Whether it is for nothing.
    idle: bool,
    /// Since when in the day.
    from_ms: u64,
    /// Since when on the real clock.
    shown_ms: u64,
    /// How many [`WAIT_STEP`]s it was last told as; `None` before.
    told: Option<u64>,
}

/// A [`Day`] played back.
#[derive(Debug)]
pub struct Replay {
    pub(crate) day: Day,
    map: TimeMap,
    /// What happens, by how far into the replay.
    events: Vec<(Duration, Event)>,
    /// The first of `events` yet to happen.
    next: usize,
    pub(crate) length: Duration,
    pub(crate) elapsed: Duration,
    /// The real time `elapsed` was read at.
    read_at: SystemTime,
    pub(crate) paused: bool,
    scene: SceneState,
    waits: BTreeMap<AgentId, Waiting>,
    /// Who is to walk out, and when on the real clock.
    leaving: Vec<(SystemTime, AgentId)>,
    /// Whether somebody came or went since the last seating.
    unsettled: bool,
    pub(crate) summary: Summary,
    pub(crate) mixes: Vec<Mix>,
    /// When the day's releases show.
    pub(crate) releases: Vec<Duration>,
}

impl Replay {
    /// `day` played in `length` from the real time `started`, in an office with
    /// `capacities` desks a floor. A day nobody was there on is over at once.
    pub fn new(
        day: Day,
        capacities: [usize; MAX_FLOORS],
        started: SystemTime,
        length: Duration,
    ) -> Self {
        let stays: BTreeMap<AgentId, Range<u64>> = (day.agents.iter())
            .filter_map(|agent| Some((agent.id, stay(&day, agent)?)))
            .collect();
        let map = TimeMap::new(day.from_ms..day.to_ms, busy(&day, &stays), length);
        let events = events(&day, &stays, &map, length);
        let summary = Summary::of(&day);
        let mixes = toll::mixes(&day, &map);
        let releases = (day.wins.iter())
            .filter(|win| win.kind == WinKind::Release)
            .map(|win| map.shown(win.at_ms))
            .collect();
        Self {
            map,
            events,
            next: 0,
            length,
            elapsed: if stays.is_empty() {
                length
            } else {
                Duration::ZERO
            },
            read_at: started,
            paused: false,
            scene: SceneState::new(capacities),
            waits: BTreeMap::new(),
            leaving: Vec::new(),
            unsettled: false,
            summary,
            mixes,
            releases,
            day,
        }
    }

    /// Moves to real time `now` and returns the office to draw at it.
    pub fn advance(&mut self, now: SystemTime) -> &SceneState {
        self.read_clock(now);
        self.play(now);
        self.see_out(now);
        self.seat(now);
        self.tell(now);
        &self.scene
    }

    /// The office as [`Self::advance`] last left it.
    pub fn scene(&self) -> &SceneState {
        &self.scene
    }

    /// Takes a new layout, as [`SceneState::set_capacities`].
    pub fn set_capacities(&mut self, capacities: [usize; MAX_FLOORS], now: SystemTime) {
        self.scene.set_capacities(capacities, now);
    }

    /// Holds the day where it is, or goes on. The office stays alive meanwhile.
    pub fn pause(&mut self, paused: bool, now: SystemTime) {
        self.read_clock(now);
        self.paused = paused;
    }

    /// Jumps by a share of the whole, -1.0..=1.0: the office is at once as it
    /// was then, whoever is there both before and after at the same desk.
    pub fn seek(&mut self, by: f32, now: SystemTime) {
        if self.nobody_came() || by.is_nan() {
            return;
        }
        self.read_clock(now);
        let whole = self.length.as_secs_f64();
        let to = self.elapsed.as_secs_f64() + f64::from(by) * whole;
        self.elapsed = Duration::from_secs_f64(to.clamp(0.0, whole));

        let mut before = std::mem::take(&mut self.scene.agents);
        self.scene.signals = Arc::default();
        self.waits.clear();
        self.leaving.clear();
        self.next = 0;
        self.play(now);
        for (_, id) in std::mem::take(&mut self.leaving) {
            self.forget(id);
        }
        // A plane sent before the jump would cross an office it wasn't sent in.
        Arc::make_mut(&mut self.scene.signals).talks.clear();

        let mut seated_at_once = Vec::new();
        for slot in self.scene.agents.values_mut() {
            match before.remove(&slot.agent_id) {
                Some(old) if old.exiting_at.is_none() && old.desk.is_some() => {
                    slot.desk = old.desk;
                    slot.arrived_at = old.arrived_at;
                    slot.created_at = old.created_at;
                    if slot.state == old.state {
                        slot.state_started_at = old.state_started_at;
                    }
                }
                _ => seated_at_once.push(slot.agent_id),
            }
        }
        self.unsettled = true;
        self.seat(now);
        for id in seated_at_once {
            if let Some(slot) = self.scene.agents.get_mut(&id) {
                slot.arrived_at = None;
            }
        }
        self.tell(now);
    }

    /// Whether the whole day was shown.
    pub fn over(&self) -> bool {
        self.elapsed >= self.length
    }

    /// The day's moment showing, epoch ms.
    pub fn moment(&self) -> u64 {
        self.map.day(self.elapsed)
    }

    /// The timeline, or the closing card, over a finished frame.
    pub fn paint(&self, buf: &mut RgbBuffer, theme: &Theme, pack: &OfficeArt, now: SystemTime) {
        self.lay(buf, Inks::of(theme), pack, now);
    }

    pub(crate) fn nobody_came(&self) -> bool {
        self.summary.agents == 0
    }

    fn read_clock(&mut self, now: SystemTime) {
        if !self.paused {
            let since = now.duration_since(self.read_at).unwrap_or_default();
            self.elapsed = (self.elapsed + since).min(self.length);
        }
        self.read_at = now;
    }

    /// Let what is due by now happen.
    fn play(&mut self, now: SystemTime) {
        while let Some(&(at, event)) = self.events.get(self.next)
            && at <= self.elapsed
        {
            self.next += 1;
            let real = now.checked_sub(self.elapsed - at).unwrap_or(now);
            self.happen(event, real);
        }
    }

    fn happen(&mut self, event: Event, at: SystemTime) {
        let at_ms = epoch_ms(at);
        match event {
            Event::Comes(agent) => {
                let slot = slot(&self.day.agents[agent], at);
                self.scene.agents.insert(slot.agent_id, slot);
                self.unsettled = true;
            }
            Event::Turns(id, turn) => {
                // One seen out keeps the state it left in.
                let Some(slot) =
                    (self.scene.agents.get_mut(&id)).filter(|slot| slot.exiting_at.is_none())
                else {
                    return;
                };
                let state = match turn.doing {
                    Doing::Work | Doing::Wait | Doing::Stuck => {
                        ActivityState::Running { item: None }
                    }
                    Doing::User => ActivityState::RequiresAction { reason: None },
                    Doing::Idle => ActivityState::Idle,
                };
                if slot.state != state {
                    slot.state = state;
                    slot.state_started_at = at;
                }
                slot.last_event_at = at;
                let kind = match turn.doing {
                    Doing::Wait | Doing::Stuck => Some(turn.wait),
                    Doing::User => Some(WaitKind::User),
                    Doing::Work | Doing::Idle => None,
                };
                // A wait that comes to be for nothing began when it did.
                let (from_ms, shown_ms) = (self.waits.get(&id))
                    .filter(|before| before.kind != WaitKind::User && turn.doing != Doing::User)
                    .map_or((turn.from_ms, at_ms), |before| {
                        (before.from_ms, before.shown_ms)
                    });
                self.stop_waiting(id);
                if let Some(kind) = kind {
                    let wait = Waiting {
                        kind,
                        idle: turn.doing == Doing::Stuck,
                        from_ms,
                        shown_ms,
                        told: None,
                    };
                    self.waits.insert(id, wait);
                }
            }
            Event::Leaves(id) => {
                if let Some(slot) = self.scene.agents.get(&id) {
                    let due = at.max(slot.created_at + SHOWN_AT_LEAST);
                    self.leaving.push((due, id));
                }
            }
            Event::Talk(n) => {
                let talk = Talk {
                    at_ms,
                    ..self.day.talks[n].clone()
                };
                Arc::make_mut(&mut self.scene.signals).talks.push(talk);
            }
            Event::RunStarts(n) => {
                let mut run = self.day.runs[n].clone();
                (run.started_ms, run.ended) = (at_ms, None);
                Arc::make_mut(&mut self.scene.signals).runs.push(run);
            }
            Event::RunEnds(n, passed) => {
                let id = self.day.runs[n].id;
                let signals = Arc::make_mut(&mut self.scene.signals);
                if let Some(run) = signals.runs.iter_mut().rfind(|run| run.id == id) {
                    run.ended = Some(RunEnd { at_ms, passed });
                }
            }
            Event::Win(n) => {
                let mut win = self.day.wins[n].clone();
                win.at_ms = at_ms;
                let wins = &mut Arc::make_mut(&mut self.scene.signals).wins;
                wins.push(win);
                let extra = wins.len().saturating_sub(WINS_KEPT);
                wins.drain(..extra);
            }
        }
    }

    /// Start whoever is due on the way out, and drop whoever has walked it.
    fn see_out(&mut self, now: SystemTime) {
        let (due, later) = std::mem::take(&mut self.leaving)
            .into_iter()
            .partition(|&(at, _)| at <= now);
        self.leaving = later;
        for (at, id) in due {
            self.stop_waiting(id);
            if let Some(slot) = self.scene.agents.get_mut(&id) {
                slot.exiting_at = Some(at);
            }
        }
        let here = self.scene.agents.len();
        self.scene.agents.retain(|_, slot| {
            slot.exiting_at
                .is_none_or(|at| now.duration_since(at).unwrap_or_default() <= EXIT_GRACE_WINDOW)
        });
        self.unsettled |= self.scene.agents.len() != here;
    }

    fn seat(&mut self, now: SystemTime) {
        if std::mem::take(&mut self.unsettled) {
            let capacities = *self.scene.floor_capacities();
            self.scene.set_capacities(capacities, now);
        }
    }

    fn forget(&mut self, id: AgentId) {
        self.stop_waiting(id);
        self.scene.agents.remove(&id);
    }

    fn stop_waiting(&mut self, id: AgentId) {
        if self.waits.remove(&id).is_some() && self.scene.signals.agents.contains_key(&id) {
            Arc::make_mut(&mut self.scene.signals).agents.remove(&id);
        }
    }

    /// Bring the signals up to `now`: how long each waits, and what is no
    /// longer news.
    fn tell(&mut self, now: SystemTime) {
        let now_ms = epoch_ms(now);
        let since = |at_ms: u64| Duration::from_millis(now_ms.saturating_sub(at_ms));
        let news = |at_ms: u64| since(at_ms) <= TOLD_FOR;
        let recent = |at_ms: u64| since(at_ms) <= RUN_TOLD_FOR;
        let ended = |run: &pixtuoid_core::signals::Run| run.ended.map_or(now_ms, |end| end.at_ms);
        let signals = &mut self.scene.signals;
        if !(signals.talks.iter().all(|talk| news(talk.at_ms))
            && signals.runs.iter().all(|run| recent(ended(run))))
        {
            let signals = Arc::make_mut(signals);
            signals.talks.retain(|talk| news(talk.at_ms));
            signals.runs.retain(|run| recent(ended(run)));
        }

        let moment = self.map.day(self.elapsed);
        let step = u64::try_from(WAIT_STEP.as_millis()).unwrap_or(u64::MAX);
        for (id, wait) in &mut self.waits {
            let steps = moment.saturating_sub(wait.from_ms) / step;
            if wait.told.replace(steps) == Some(steps) {
                continue;
            }
            let wait = Wait {
                kind: wait.kind,
                // As long ago as it waited in the day: what a wait looks like
                // grows with the hours, not with the seconds they show in.
                since_ms: wait.shown_ms.saturating_sub(steps * step),
                idle: wait.idle,
            };
            let told = AgentSignals {
                wait: Some(wait),
                ..AgentSignals::default()
            };
            Arc::make_mut(signals).agents.insert(*id, told);
        }
    }
}

/// `span` as far as it lies within `day`; `None` when nothing of it does.
fn within(day: &Day, span: &Span) -> Option<Range<u64>> {
    let (from, to) = (span.from_ms.max(day.from_ms), span.to_ms.min(day.to_ms));
    (from < to).then_some(from..to)
}

/// When `agent` is there within `day`; `None` when it never is.
fn stay(day: &Day, agent: &DayAgent) -> Option<Range<u64>> {
    let mut spans = agent.spans.iter().filter_map(|span| within(day, span));
    let first = spans.next()?;
    Some(first.start..spans.next_back().map_or(first.end, |last| last.end))
}

/// When something goes on. A session left open with nothing to do is as good as
/// nobody there, or the first one left open overnight would show the whole
/// night; on a day of nothing else, being there is what goes on.
fn busy(day: &Day, stays: &BTreeMap<AgentId, Range<u64>>) -> Vec<Range<u64>> {
    let busy: Vec<Range<u64>> = (day.agents.iter())
        .flat_map(|agent| &agent.spans)
        .filter(|span| span.doing != Doing::Idle)
        .filter_map(|span| within(day, span))
        .collect();
    if busy.is_empty() {
        stays.values().cloned().collect()
    } else {
        busy
    }
}

fn events(
    day: &Day,
    stays: &BTreeMap<AgentId, Range<u64>>,
    map: &TimeMap,
    length: Duration,
) -> Vec<(Duration, Event)> {
    let mut events = Vec::new();
    for (n, agent) in day.agents.iter().enumerate() {
        let Some(stay) = stays.get(&agent.id) else {
            continue;
        };
        events.push((map.shown(stay.start), Event::Comes(n)));
        let turns = turns(day, agent, map);
        events.extend(turns.map(|(at, turn)| (at, Event::Turns(agent.id, turn))));
        events.push((map.shown(stay.end), Event::Leaves(agent.id)));
    }
    let talks = heard(day, stays, map);
    events.extend(talks.into_iter().map(|(at, n)| (at, Event::Talk(n))));
    for (n, run) in day.runs.iter().enumerate() {
        let starts = map.shown(run.started_ms);
        events.push((starts, Event::RunStarts(n)));
        if let Some(end) = run.ended {
            let ends = map.shown(end.at_ms).max(starts + SHOWN_AT_LEAST);
            events.push((ends.min(length), Event::RunEnds(n, end.passed)));
        }
    }
    let wins = day.wins.iter().enumerate();
    events.extend(wins.map(|(n, win)| (map.shown(win.at_ms), Event::Win(n))));
    // Stable, so what happens at once keeps the order it was pushed in.
    events.sort_by_key(|&(at, _)| at);
    events
}

/// What `agent` turns to, each held for [`STATE_HELD`] at least: what is over
/// by then is never shown.
fn turns<'a>(
    day: &'a Day,
    agent: &'a DayAgent,
    map: &'a TimeMap,
) -> impl Iterator<Item = (Duration, Turn)> + 'a {
    let mut held_until = Duration::ZERO;
    let mut spans = (agent.spans.iter())
        .filter_map(|span| Some((within(day, span)?, span.doing)))
        .peekable();
    let mut last = None;
    std::iter::from_fn(move || {
        loop {
            let (span, doing) = spans.next()?;
            let ends = map.shown(span.end);
            if ends <= held_until && spans.peek().is_some() {
                continue;
            }
            let at = map.shown(span.start).max(held_until);
            if last.replace(doing) == Some(doing) {
                continue;
            }
            held_until = at + STATE_HELD;
            let runs = matches!(doing, Doing::Wait | Doing::Stuck)
                && (day.runs.iter()).any(|run| {
                    run.agent == agent.id
                        && run.started_ms < span.end
                        && run.ended.is_none_or(|end| end.at_ms > span.start)
                });
            let wait = if runs { WaitKind::Job } else { WaitKind::Agent };
            let from_ms = span.start;
            return Some((
                at,
                Turn {
                    doing,
                    from_ms,
                    wait,
                },
            ));
        }
    })
}

/// The talks to show, by when: those between two agents who are there, no more
/// than [`TALKS_A_SECOND`], as many different people's as can be.
fn heard(
    day: &Day,
    stays: &BTreeMap<AgentId, Range<u64>>,
    map: &TimeMap,
) -> Vec<(Duration, usize)> {
    let there = |id: &AgentId, at: u64| {
        (stays.get(id)).is_some_and(|stay| (stay.start..=stay.end).contains(&at))
    };
    let mut talks: Vec<(Duration, usize)> = (day.talks.iter().enumerate())
        .filter(|(_, talk)| talk.from != talk.to)
        .filter(|(_, talk)| there(&talk.from, talk.at_ms) && there(&talk.to, talk.at_ms))
        .map(|(n, talk)| (map.shown(talk.at_ms), n))
        .collect();
    talks.sort_unstable();
    let mut heard: Vec<(Duration, usize)> = Vec::new();
    for second in talks.chunk_by(|a, b| a.0.as_secs() == b.0.as_secs()) {
        let first = heard.len();
        let strangers = |talk: &Talk, shown: &Talk| {
            ![shown.from, shown.to].contains(&talk.from)
                && ![shown.from, shown.to].contains(&talk.to)
        };
        let another_pair =
            |talk: &Talk, shown: &Talk| (talk.from, talk.to) != (shown.from, shown.to);
        let any = |_: &Talk, _: &Talk| true;
        for differs in [
            &strangers as &dyn Fn(&Talk, &Talk) -> bool,
            &another_pair,
            &any,
        ] {
            for &(at, n) in second {
                let shown = &heard[first..];
                if shown.len() == TALKS_A_SECOND {
                    break;
                }
                if shown
                    .iter()
                    .all(|&(_, m)| m != n && differs(&day.talks[n], &day.talks[m]))
                {
                    heard.push((at, n));
                }
            }
        }
    }
    heard
}

/// The slot of `agent`, just come in at `at`.
fn slot(agent: &DayAgent, at: SystemTime) -> AgentSlot {
    AgentSlot {
        agent_id: agent.id,
        source: Arc::from(pixtuoid_core::source::omp::SOURCE_NAME),
        session_id: Arc::from(""),
        cwd: Arc::from(Path::new(&agent.cwd)),
        label: SlotLabel::from(agent.name.as_str()),
        state: ActivityState::Idle,
        state_started_at: at,
        last_event_at: at,
        created_at: at,
        arrived_at: None,
        exiting_at: None,
        desk: None,
        tool_call_count: 0,
        running_ms: 0,
        unknown_cwd: agent.cwd.is_empty(),
        project: Some(Arc::from(agent.project.as_str())),
        parent_id: agent.parent,
        pid: None,
        model: None,
        effort: None,
        ultracode: false,
        tokens_used: 0,
        last_usage: None,
    }
}
