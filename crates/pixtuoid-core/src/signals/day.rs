//! A stretch of time replayed from the transcripts: [`Day`], built when asked.

use std::collections::HashMap;
use std::path::PathBuf;

use super::fold::{Agent, Fold};
use super::native::{find, gather, now_ms, omp_roots};
use super::omp::Note;
use super::{Day, DayAgent, Doing, Run, Span};
use crate::id::AgentId;
use crate::state::reducer::ProjectAt;

const MINUTE: u64 = 60 * 1000;
const DAY: u64 = 24 * 60 * MINUTE;

/// The furthest back a replay goes, whatever is asked.
const LONGEST: u64 = 7 * DAY;

/// The shortest stretch told apart: a breath between two calls is none.
const SPAN_MIN: u64 = 5 * 1000;

/// The most stretches one agent has; past it shorter ones are joined.
const SPANS_MAX: usize = 300;

/// How long one that has nothing to do can sit there before it is taken for gone.
const SITTING: u64 = 3 * 60 * MINUTE;

/// How long an agent at work can say nothing before it is taken for one that
/// stopped.
const SILENT: u64 = 30 * MINUTE;

/// How often it is looked who waits for nothing, which comes with time alone.
const LOOK: u64 = MINUTE;

/// What this machine's omp agents did since `since_ms`, or in the last day.
/// `project_at` names a folder's project, as the scene's zones do. It reads
/// every transcript of that time, so it blocks for seconds.
#[must_use]
pub fn day(project_at: ProjectAt, since_ms: Option<u64>) -> Day {
    let now = now_ms();
    let from = since_ms.unwrap_or(now.saturating_sub(DAY));
    day_of(&omp_roots(), project_at, from, now)
}

fn day_of(roots: &[PathBuf], project_at: ProjectAt, from: u64, now: u64) -> Day {
    let from = from.clamp(now.saturating_sub(LONGEST), now);
    let mut fold = Fold::keeping_all(project_at);
    let (notes, files) = gather(&find(roots, from), from);
    for file in files {
        file.introduce(&mut fold);
    }
    let mut days = stretches(&mut fold, notes, from, now);
    let mut agents: Vec<DayAgent> = fold
        .agents()
        .filter_map(|agent| {
            let id = agent.who.id;
            let sits = agent.doing() == Doing::Idle && now.saturating_sub(agent.heard_ms) < SITTING;
            let here = !agent.exited && (sits || agent.is_there(now));
            let end = if here { now } else { agent.heard_ms.min(now) };
            let spans = days.remove(&id)?.finish(end);
            Some(DayAgent {
                id,
                parent: agent.who.parent,
                name: agent.who.label.clone(),
                cwd: agent.cwd.clone(),
                project: fold.project_of(id)?.to_string(),
                spans,
            })
        })
        .filter(|agent| !agent.spans.is_empty())
        .collect();
    agents.sort_by_key(|agent| agent.spans[0].from_ms);
    // The fold takes them in as they end; a replay plays them as they begin.
    fold.runs.sort_by_key(|run| run.started_ms);
    // One whose agent went with it never ended.
    let runs = std::mem::take(&mut fold.runs);
    let is_told = |run: &Run| {
        run.ended.is_some()
            || fold
                .agent(run.agent)
                .is_some_and(|agent| agent.is_there(now))
    };
    let runs = runs.into_iter().filter(is_told).collect();
    Day {
        from_ms: from,
        to_ms: now,
        agents,
        talks: fold.talks,
        runs,
        wins: fold.wins,
    }
}

/// What everyone did from `from` to `now`, as `notes` tell `fold`.
fn stretches(
    fold: &mut Fold,
    notes: Vec<(AgentId, Note)>,
    from: u64,
    now: u64,
) -> HashMap<AgentId, Stretches> {
    let mut days: HashMap<AgentId, Stretches> = HashMap::new();
    let mut looks = from;
    for (id, note) in notes {
        let at = note.at_ms.min(now);
        while looks < at {
            look(fold, &mut days, looks);
            looks += LOOK;
        }
        let Some(silent_from) = fold.agent(id).map(silent_from) else {
            continue;
        };
        let day = days.entry(id).or_insert_with(|| Stretches::from(at));
        // Whoever stopped without a word did nothing till now.
        if let Some(stopped) = silent_from
            && at.saturating_sub(stopped) > SILENT
        {
            day.turn_to(Doing::Idle, stopped);
        }
        fold.apply(id, note);
        if let Some(agent) = fold.agent(id) {
            // Another wait for nothing right after one is more of the same.
            let still = day.doing == Doing::Stuck && agent.waits_since() == day.stuck_since;
            if !(still && agent.doing() == Doing::Wait) {
                day.turn_to(agent.doing(), at);
            }
        }
    }
    while looks < now {
        look(fold, &mut days, looks);
        looks += LOOK;
    }
    days
}

/// Tell the waits for nothing at `at` from the honest ones.
fn look(fold: &Fold, days: &mut HashMap<AgentId, Stretches>, at: u64) {
    let stuck = fold.stuck(at);
    for (id, day) in days {
        match day.doing {
            Doing::Wait if stuck.contains(id) => {
                day.turn_to(Doing::Stuck, at);
                day.stuck_since = fold.agent(*id).and_then(Agent::waits_since);
            }
            // Of one whose process went, nothing more is told.
            Doing::Stuck
                if !stuck.contains(id) && fold.agent(*id).is_some_and(|a| a.is_there(at)) =>
            {
                day.turn_to(Doing::Wait, at);
            }
            _ => {}
        }
    }
}

/// Since when an agent at work has said nothing; `None` for one that waits for
/// something, whose silence is no stop.
fn silent_from(agent: &Agent) -> Option<u64> {
    (agent.heard_ms > 0 && agent.doing() == Doing::Work && !agent.is_occupied())
        .then_some(agent.heard_ms)
}

/// One agent's day as it goes.
struct Stretches {
    done: Vec<Span>,
    doing: Doing,
    since: u64,
    /// Since when it waits, for one waiting for nothing.
    stuck_since: Option<u64>,
}

impl Stretches {
    fn from(at: u64) -> Self {
        Self {
            done: Vec::new(),
            doing: Doing::Work,
            since: at,
            stuck_since: None,
        }
    }

    fn turn_to(&mut self, doing: Doing, at: u64) {
        if doing == self.doing {
            return;
        }
        self.close(at);
        self.doing = doing;
        self.since = at.max(self.since);
    }

    fn close(&mut self, at: u64) {
        if at > self.since {
            self.done.push(Span {
                from_ms: self.since,
                to_ms: at,
                doing: self.doing,
            });
        }
    }

    fn finish(mut self, end: u64) -> Vec<Span> {
        self.close(end);
        let mut spans = self.done;
        // It can have been seen waiting past the last sign of it.
        spans.retain(|span| span.from_ms < end);
        if let Some(last) = spans.last_mut() {
            last.to_ms = last.to_ms.min(end);
        }
        let mut least = SPAN_MIN;
        loop {
            spans = joined(&spans, least);
            if spans.len() <= SPANS_MAX {
                return spans;
            }
            least *= 2;
        }
    }
}

/// `spans` with those shorter than `least` joined to the one before, or the
/// first to the one after.
fn joined(spans: &[Span], least: u64) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut lead_in = None;
    for span in spans {
        let short = span.to_ms - span.from_ms < least;
        match out.last_mut() {
            Some(last) if short || last.doing == span.doing => last.to_ms = span.to_ms,
            Some(_) => out.push(*span),
            None if short && spans.len() > 1 => {
                lead_in.get_or_insert(span.from_ms);
            }
            None => out.push(Span {
                from_ms: lead_in.unwrap_or(span.from_ms),
                ..*span
            }),
        }
    }
    // Nothing but short ones: what it did last stands for them all.
    if out.is_empty()
        && let (Some(from_ms), Some(last)) = (lead_in, spans.last())
    {
        out.push(Span { from_ms, ..*last });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signals::fold::Who;
    use crate::signals::omp::{Call, End, Job, JobState, Tool, What};

    fn span(from: u64, to: u64, doing: Doing) -> Span {
        Span {
            from_ms: from,
            to_ms: to,
            doing,
        }
    }

    /// Whole, gapless, and no two alike in a row, however much is joined.
    #[test]
    fn a_busy_day_is_told_in_a_few_hundred_stretches() {
        let mut day = Stretches::from(1000);
        for step in 1..5000u64 {
            let doing = if step % 2 == 0 {
                Doing::Work
            } else {
                Doing::Wait
            };
            day.turn_to(doing, 1000 + step * 7000);
        }
        let spans = day.finish(40_000_000);
        assert!(spans.len() <= SPANS_MAX, "{}", spans.len());
        assert_eq!(spans.first().map(|s| s.from_ms), Some(1000));
        assert_eq!(spans.last().map(|s| s.to_ms), Some(40_000_000));
        for pair in spans.windows(2) {
            assert_eq!(pair[0].to_ms, pair[1].from_ms);
            assert_ne!(pair[0].doing, pair[1].doing);
        }
    }

    #[test]
    fn a_breath_is_no_stretch_of_its_own() {
        let spans = [
            span(0, 1000, Doing::Idle),
            span(1000, 60_000, Doing::Work),
            span(60_000, 61_000, Doing::Wait),
            span(61_000, 90_000, Doing::Work),
            span(90_000, 200_000, Doing::User),
        ];
        assert_eq!(
            joined(&spans, SPAN_MIN),
            [
                span(0, 90_000, Doing::Work),
                span(90_000, 200_000, Doing::User)
            ]
        );
        assert_eq!(joined(&spans[..1], SPAN_MIN), [span(0, 1000, Doing::Idle)]);
    }

    /// The same wait, once with a build under way and once with nothing.
    #[test]
    fn a_wait_for_nothing_is_told_from_an_honest_one() {
        let id = AgentId::from_parts("omp", "s");
        let told = |job: bool| {
            let mut fold = Fold::keeping_all(|_| None);
            fold.meet(Who {
                id,
                lead: id,
                parent: None,
                name: "s".into(),
                label: "s".into(),
            });
            let begins = |key: u64, tool: Tool| What::Began(Call { key, tool });
            let runs = vec![Job {
                key: 9,
                state: JobState::Running,
                helper: None,
            }];
            let mut whats = vec![(0, begins(1, Tool::Other))];
            if job {
                let end = End::Background(runs.clone());
                whats.push((1, What::Ended { call: 1, end }));
            }
            whats.push((2, begins(2, Tool::Wait)));
            // It gives up, and at once waits again.
            let jobs = if job { runs } else { Vec::new() };
            let end = End::Waited { idle: true, jobs };
            whats.push((20, What::Ended { call: 2, end }));
            whats.push((20, begins(3, Tool::Wait)));
            whats.push((40, What::Prompted));
            let notes = whats.into_iter().map(|(minute, what)| {
                let at_ms = minute * MINUTE;
                (
                    id,
                    Note {
                        at_ms,
                        id: at_ms,
                        what,
                    },
                )
            });
            let now = 45 * MINUTE;
            let mut days = stretches(&mut fold, notes.collect(), 0, now);
            let spans = days.remove(&id).expect("a day").finish(now);
            spans
                .iter()
                .map(|span| (span.doing, span.to_ms / MINUTE))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            told(true),
            [(Doing::Work, 2), (Doing::Wait, 40), (Doing::Work, 45)]
        );
        assert_eq!(
            told(false),
            [
                (Doing::Work, 2),
                (Doing::Wait, 7),
                (Doing::Stuck, 40),
                (Doing::Work, 45)
            ]
        );
    }
}
