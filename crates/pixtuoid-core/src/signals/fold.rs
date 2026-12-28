//! What the [`Note`]s of every transcript come to: notes and the time in,
//! [`Signals`] out. It reads no clock and no file.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use super::commands::{Act, MAIN, Pushed, Ran, Step};
use super::omp::{Call, End, Job, JobState, Key, Note, Outcome, Tool, Verdict, What, key};
use super::{
    AgentSignals, Bug, Deed, DeedKind, Doing, Failing, Project, Run, RunEnd, Signals, Talk, Wait,
    WaitKind, Win, WinKind, one_line,
};
use crate::id::{AgentId, fnv1a};
use crate::state::reducer::ProjectAt;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;

/// How long a talk is shown.
const TALK_SHOWN: u64 = 10 * MINUTE;
/// How long a run is shown past its end, and a bug past its defeat.
const RUN_SHOWN: u64 = 10 * MINUTE;
/// How long a win is.
const WIN_SHOWN: u64 = 24 * HOUR;
/// How long a silent agent is remembered.
pub(super) const REMEMBERED: u64 = 24 * HOUR;

/// How long a wait for nothing lasts before it is called one: OMP itself ends a
/// wait nobody answers within minutes, and a quick one is no news.
const IDLE_AFTER: u64 = 5 * MINUTE;
/// The same for a helper whose lead works: the lead can have told it to stand
/// by, which no message says it owes.
const STANDING_BY: u64 = 20 * MINUTE;
/// How long an agent on the move can be silent, thinking, before it is taken
/// for one whose process is gone.
const THINKING: u64 = 15 * MINUTE;
/// The same with a call or a job of its own under way.
const GONE: u64 = 3 * HOUR;
/// How long an answer from outside its session is waited for.
const OUTSIDE_ANSWER: u64 = 30 * MINUTE;

/// How long what somebody did is told of.
const DEED_SHOWN: u64 = 2 * MINUTE;

/// How long a session that is done is the user's to go on with: left for
/// longer, it was left for good.
const DONE_SHOWN: u64 = 4 * HOUR;

/// How old a failure can be and still count with the next.
const FAILING_WINDOW: u64 = 15 * MINUTE;
/// The failures in a row that show.
const FAILING_FROM: usize = 2;

/// The time [`AgentSignals::strain`] looks back on, and what is all an agent
/// can do in it: the busiest twentieth of a day's turns.
const STRAIN_WINDOW: u64 = 5 * MINUTE;
const STRAIN_CALLS: u64 = 50;
const STRAIN_TOKENS: u64 = 35_000;
/// The steps strain moves by, so that it doesn't change with every call.
const STRAIN_STEP: u64 = 10;

/// How long a merge waits for the push that ships it.
const MERGE_WAITS: u64 = HOUR;

/// The failures of one bug that show it, and the time they count together.
const BUG_FROM: usize = 3;
const BUG_WINDOW: u64 = 4 * HOUR;

/// The ended calls remembered, for a turn written after its calls began.
const ENDED_KEPT: usize = 64;

/// The longest a word a title is filed under gets, its icon included.
const FILED_MAX: usize = 16;

/// The name of a session's first agent, to its helpers.
const LEAD: &str = "Main";

/// Who an agent is, from its transcript's place.
#[derive(Debug, Clone)]
pub(super) struct Who {
    pub(super) id: AgentId,
    /// The session's first agent, itself for one.
    pub(super) lead: AgentId,
    pub(super) parent: Option<AgentId>,
    /// What the others of its session call it.
    pub(super) name: String,
    /// Its slot's label until a title names it.
    pub(super) label: String,
}

/// Everyone's state, and what the office is told of it.
#[derive(Debug)]
pub(super) struct Fold {
    project_at: ProjectAt,
    /// Keep everything, for a replay.
    keeps_all: bool,
    agents: BTreeMap<AgentId, Agent>,
    pub(super) talks: Vec<Talk>,
    pub(super) runs: Vec<Run>,
    pub(super) wins: Vec<Win>,
    bugs: HashMap<Arc<str>, Vec<Track>>,
    projects: BTreeMap<String, Project>,
}

#[derive(Debug)]
pub(super) struct Agent {
    pub(super) who: Who,
    pub(super) cwd: String,
    project: Option<Arc<str>>,
    /// Its latest note.
    pub(super) heard_ms: u64,
    pub(super) exited: bool,
    /// Its session's title, less the word it is filed under.
    title: Option<String>,
    /// Its plan's item under way.
    doing: Option<String>,
    deed: Option<Deed>,
    /// When it ended its turn, nothing having come since.
    rested_ms: Option<u64>,
    open: HashMap<Key, Open>,
    ended: VecDeque<Key>,
    /// What it left running: the helper that does it, when one does.
    jobs: HashMap<Key, Option<String>>,
    services: HashSet<Key>,
    waits: Option<Waits>,
    approval: Option<(Key, u64)>,
    failures: Vec<(String, u64)>,
    turns: VecDeque<(u64, u64, u64)>,
    /// Who wrote to it and has had no word since.
    owes: HashSet<AgentId>,
    /// When it last wrote to someone who isn't of its session.
    asked_outside: Option<u64>,
    commit: Option<String>,
    merged: Option<(String, u64)>,
    tagged: Option<(String, u64)>,
}

/// A call under way.
#[derive(Debug)]
struct Open {
    at_ms: u64,
    tool: Tool,
    /// The run it is, once known for one.
    run: Option<u64>,
    /// The job it goes on as.
    job: Option<Key>,
}

/// A wait, or several with nothing between them that came to nothing.
#[derive(Debug, Clone, Copy)]
struct Waits {
    since_ms: u64,
}

/// A failure met by a project's runs.
#[derive(Debug)]
struct Track {
    id: u64,
    title: String,
    tries: Vec<u64>,
    /// The latest failing run's.
    words: Vec<String>,
    beaten_ms: Option<u64>,
}

impl Agent {
    fn new(who: Who) -> Self {
        Self {
            who,
            cwd: String::new(),
            project: None,
            heard_ms: 0,
            exited: false,
            title: None,
            doing: None,
            deed: None,
            rested_ms: None,
            open: HashMap::new(),
            ended: VecDeque::new(),
            jobs: HashMap::new(),
            services: HashSet::new(),
            waits: None,
            approval: None,
            failures: Vec::new(),
            turns: VecDeque::new(),
            owes: HashSet::new(),
            asked_outside: None,
            commit: None,
            merged: None,
            tagged: None,
        }
    }

    /// Since when it waits for the user.
    fn asks_user(&self) -> Option<u64> {
        let asks = self.open.values().filter(|open| open.tool == Tool::Ask);
        asks.map(|open| open.at_ms)
            .chain(self.approval.map(|(_, at)| at))
            .min()
    }

    /// Since when it waits, for anything but the user.
    pub(super) fn waits_since(&self) -> Option<u64> {
        self.waits.map(|waits| waits.since_ms)
    }

    /// What it does, for a replay, which tells apart the waits for nothing.
    pub(super) fn doing(&self) -> Doing {
        if self.exited {
            Doing::Idle
        } else if self.asks_user().is_some() {
            Doing::User
        } else if self.waits.is_some() {
            Doing::Wait
        } else if self.rested_ms.is_none() {
            Doing::Work
        } else if self.jobs.is_empty() {
            Doing::Idle
        } else {
            Doing::Wait
        }
    }

    /// Whether a call or a job of its own runs, or it waits for the user:
    /// silence means nothing then.
    pub(super) fn is_occupied(&self) -> bool {
        !self.open.is_empty() || !self.jobs.is_empty() || self.approval.is_some()
    }

    /// Whether it is still there, as far as its transcript tells.
    pub(super) fn is_there(&self, now: u64) -> bool {
        let silent = now.saturating_sub(self.heard_ms);
        !self.exited && silent < if self.is_occupied() { GONE } else { THINKING }
    }

    fn strain(&self, now: u64) -> u8 {
        let (calls, tokens) = (self.turns.iter())
            .filter(|(at, ..)| now.saturating_sub(*at) < STRAIN_WINDOW)
            .fold((0, 0), |(calls, tokens), (_, c, t)| (calls + c, tokens + t));
        let half = |did: u64, all: u64| did.min(all) * 50 / all;
        let strain = half(calls, STRAIN_CALLS) + half(tokens, STRAIN_TOKENS);
        u8::try_from(strain / STRAIN_STEP * STRAIN_STEP).unwrap_or(u8::MAX)
    }

    fn failing(&self, now: u64) -> Option<Failing> {
        let (_, last) = self.failures.last()?;
        let shows = self.failures.len() >= FAILING_FROM
            && !self.exited
            // Done, it fails at nothing any more.
            && self.rested_ms.is_none()
            && now.saturating_sub(*last) < FAILING_WINDOW;
        shows.then(|| Failing {
            times: u32::try_from(self.failures.len()).unwrap_or(u32::MAX),
            since_ms: self.failures[0].1,
        })
    }

    fn close(&mut self, call: Key) -> Option<Open> {
        if self.ended.len() == ENDED_KEPT {
            self.ended.pop_front();
        }
        self.ended.push_back(call);
        if self.approval.is_some_and(|(asked, _)| asked == call) {
            self.approval = None;
        }
        self.open.remove(&call)
    }
}

impl Fold {
    pub(super) fn new(project_at: ProjectAt) -> Self {
        Self {
            project_at,
            keeps_all: false,
            agents: BTreeMap::new(),
            talks: Vec::new(),
            runs: Vec::new(),
            wins: Vec::new(),
            bugs: HashMap::new(),
            projects: BTreeMap::new(),
        }
    }

    /// One that forgets nothing, for a replay.
    pub(super) fn keeping_all(project_at: ProjectAt) -> Self {
        Self {
            keeps_all: true,
            ..Self::new(project_at)
        }
    }

    /// Learn of an agent, before any note of its own.
    pub(super) fn meet(&mut self, who: Who) {
        self.agents.entry(who.id).or_insert_with(|| Agent::new(who));
    }

    pub(super) fn agents(&self) -> impl Iterator<Item = &Agent> {
        self.agents.values()
    }

    pub(super) fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.get(&id)
    }

    /// Set how far a project's office has grown; `grown_ms` for one that grew
    /// while watched.
    pub(super) fn grow(&mut self, project: &str, level: u8, grown_ms: Option<u64>) {
        let held = self.projects.entry(project.to_owned()).or_default();
        // It never shrinks within a day, whatever was deleted.
        if level > held.level {
            held.level = level;
            held.grown_ms = grown_ms;
        }
    }

    /// The agent's project: its lead's, else its own.
    pub(super) fn project_of(&self, id: AgentId) -> Option<Arc<str>> {
        let agent = self.agents.get(&id)?;
        let lead = self.agents.get(&agent.who.lead);
        lead.and_then(|lead| lead.project.clone())
            .or_else(|| agent.project.clone())
    }

    /// Who of `id`'s session is called `name`.
    fn called(&self, id: AgentId, name: &str) -> Option<AgentId> {
        let lead = self.agents.get(&id)?.who.lead;
        if name == LEAD {
            return Some(lead);
        }
        (self.agents.values())
            .find(|a| {
                a.who.lead == lead && a.who.id != lead && a.who.name.eq_ignore_ascii_case(name)
            })
            .map(|a| a.who.id)
    }

    /// Take in one note of `id`'s; notes of all agents come in the order of
    /// their times.
    pub(super) fn apply(&mut self, id: AgentId, note: Note) {
        let Note {
            at_ms: at,
            id: entry,
            what,
        } = note;
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        agent.heard_ms = agent.heard_ms.max(at);
        match what {
            What::Opened { cwd } => {
                agent.project = (self.project_at)(Path::new(&cwd));
                agent.cwd = cwd;
            }
            What::Titled(label) => {
                // A helper keeps the name it was given.
                if agent.who.parent.is_none() {
                    agent.title = Some(one_line(unfiled(&label)));
                    agent.who.label = label;
                }
            }
            What::Resumed => {
                agent.exited = false;
                self.stop(id);
            }
            What::Exited => {
                agent.exited = true;
                self.stop(id);
            }
            What::Prompted => agent.wake(),
            What::Turn {
                calls,
                tokens,
                rests,
            } => {
                agent.exited = false;
                agent.rested_ms = rests.then_some(at);
                agent.turns.push_back((at, calls.len() as u64, tokens));
                while (agent.turns.front())
                    .is_some_and(|(t, ..)| at.saturating_sub(*t) > STRAIN_WINDOW)
                {
                    agent.turns.pop_front();
                }
                if !calls.iter().any(|call| call.tool == Tool::Wait) {
                    agent.waits = None;
                }
                // The calls of a turn end before the next begins, so one still
                // open lost its result with its process.
                let lost: Vec<Key> = (agent.open.iter())
                    .filter(|(held, open)| {
                        open.job.is_none() && !calls.iter().any(|call| call.key == **held)
                    })
                    .map(|(held, _)| *held)
                    .collect();
                for call in lost {
                    self.lose(id, call);
                }
                // A wait beside other calls is for them.
                let (waits, works): (Vec<_>, Vec<_>) =
                    (calls.into_iter()).partition(|call| call.tool == Tool::Wait);
                for call in works.into_iter().chain(waits) {
                    self.begin(id, call, at, entry);
                }
            }
            What::Began(call) => self.begin(id, call, at, entry),
            What::Ended { call, end } => self.end(id, call, end, at, entry),
            What::Settled { call, verdict } => {
                if let Some(job) = agent.open.get(&call).and_then(|open| open.job) {
                    agent.jobs.remove(&job);
                }
                if let Some(open) = agent.close(call) {
                    self.conclude(id, &open, *verdict, at, entry);
                }
            }
            What::Jobs(jobs) => {
                agent.wake();
                self.jobs(id, jobs, at, entry);
            }
            What::ServicesEnded(ended) => {
                agent.wake();
                for service in ended {
                    agent.services.remove(&service);
                }
            }
            What::Heard { from, text } => {
                agent.wake();
                self.hear(id, &from, text, at, entry);
            }
            What::Approval { call, asked } => {
                agent.approval = asked.then_some((call, at));
            }
        }
    }

    /// `id`'s process is over, and all it ran with it.
    fn stop(&mut self, id: AgentId) {
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        agent.waits = None;
        agent.jobs.clear();
        agent.services.clear();
        agent.owes.clear();
        agent.approval = None;
        agent.failures.clear();
        for call in agent.open.keys().copied().collect::<Vec<_>>() {
            self.lose(id, call);
        }
    }

    /// `call` of `id`'s will never say how it went.
    fn lose(&mut self, id: AgentId, call: Key) {
        let run = (self.agents.get_mut(&id))
            .and_then(|agent| agent.close(call))
            .and_then(|open| open.run);
        self.drop_run(run);
    }

    fn drop_run(&mut self, run: Option<u64>) {
        if let Some(run) = run {
            self.runs.retain(|held| held.id != run);
        }
    }

    fn begin(&mut self, id: AgentId, call: Call, at: u64, entry: u64) {
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        // omp can write a turn once its calls have begun, or even ended.
        if agent.ended.contains(&call.key) {
            return;
        }
        let known = agent.open.get(&call.key);
        // Whichever line comes second can only add the script's text.
        if known.is_some() && call.tool == Tool::Script(None) {
            return;
        }
        let new = known.is_none();
        let at = known.map_or(at, |open| open.at_ms);
        let held = known.and_then(|open| open.run);
        let job = known.and_then(|open| open.job);
        if new {
            agent.rested_ms = None;
            match &call.tool {
                Tool::Wait => {
                    agent.waits.get_or_insert(Waits { since_ms: at });
                }
                Tool::Tell(_)
                | Tool::Ask
                | Tool::Script(_)
                | Tool::Plan
                | Tool::Research
                | Tool::Other => agent.waits = None,
            }
            let kind = match &call.tool {
                Tool::Plan => Some(DeedKind::Plan),
                Tool::Research => Some(DeedKind::Research),
                _ => None,
            };
            if let Some(kind) = kind {
                agent.deed = Some(Deed { kind, at_ms: at });
            }
        }
        let run = held.or_else(|| {
            let run = ran(&call.tool).next()?;
            let run = Run {
                id: fnv1a([entry, call.key]),
                agent: id,
                kind: run.kind,
                started_ms: at,
                ended: None,
                label: run.label.clone(),
            };
            let run_id = run.id;
            self.runs.push(run);
            Some(run_id)
        });
        let told = match &call.tool {
            Tool::Tell(to) if new => Some(to.clone()),
            _ => None,
        };
        agent.open.insert(
            call.key,
            Open {
                at_ms: at,
                tool: call.tool,
                run,
                job,
            },
        );
        if let Some(to) = told {
            self.tell(id, &to, at);
        }
    }

    /// `id` writes to `to`, who owes it a word now, and it `to` none.
    fn tell(&mut self, id: AgentId, to: &str, at: u64) {
        let reader = self.called(id, to).filter(|reader| *reader != id);
        if let Some(agent) = self.agents.get_mut(&id) {
            match reader {
                Some(reader) => {
                    agent.owes.remove(&reader);
                }
                None => agent.asked_outside = Some(at),
            }
        }
        if let Some(reader) = reader.and_then(|reader| self.agents.get_mut(&reader)) {
            reader.owes.insert(id);
        }
    }

    /// `from`'s message reached `id`.
    fn hear(&mut self, id: AgentId, from: &str, text: String, at: u64, entry: u64) {
        let Some(from) = self.called(id, from) else {
            // Somebody of another session, whom only omp can name.
            if let Some(agent) = self.agents.get_mut(&id) {
                agent.asked_outside = None;
            }
            return;
        };
        if let Some(writer) = self.agents.get_mut(&from) {
            writer.owes.remove(&id);
        }
        if from != id {
            self.talks.push(Talk {
                id: fnv1a([entry, id.raw()]),
                from,
                to: id,
                at_ms: at,
                text,
            });
        }
    }

    fn end(&mut self, id: AgentId, call: Key, end: End, at: u64, entry: u64) {
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        match end {
            End::Background(jobs) => {
                if let Some(open) = agent.open.get_mut(&call) {
                    open.job = jobs.first().map(|job| job.key);
                }
                agent
                    .jobs
                    .extend(jobs.into_iter().map(|job| (job.key, job.helper)));
            }
            End::Service(service) => {
                agent.services.insert(service);
                self.lose(id, call);
            }
            End::Planned(now) => {
                agent.close(call);
                agent.doing = now.map(|item| one_line(&item));
            }
            End::Waited { idle, jobs } => {
                agent.close(call);
                if idle {
                    // It lists all that runs, so any other is over.
                    agent
                        .jobs
                        .retain(|held, _| jobs.iter().any(|job| job.key == *held));
                } else {
                    agent.waits = None;
                }
                self.jobs(id, jobs, at, entry);
            }
            End::Done(verdict) => {
                if let Some(open) = agent.close(call) {
                    self.conclude(id, &open, *verdict, at, entry);
                }
            }
        }
    }

    fn jobs(&mut self, id: AgentId, jobs: Vec<Job>, at: u64, entry: u64) {
        for job in jobs {
            let Some(agent) = self.agents.get_mut(&id) else {
                return;
            };
            if job.state == JobState::Running {
                agent.jobs.entry(job.key).or_insert(job.helper);
                continue;
            }
            agent.jobs.remove(&job.key);
            // Its own record comes first, when there is one.
            let call = (agent.open.iter()).find(|(_, open)| open.job == Some(job.key));
            let Some(open) = call
                .map(|(call, _)| *call)
                .and_then(|call| agent.close(call))
            else {
                continue;
            };
            let verdict = Verdict {
                outcome: match job.state {
                    JobState::Completed => Outcome::Passed,
                    JobState::Failed => Outcome::Failed,
                    JobState::Running | JobState::Cancelled => Outcome::Unknown,
                },
                ..Verdict::default()
            };
            self.conclude(id, &open, verdict, at, entry);
        }
    }

    /// `open` is over, as `verdict` says.
    fn conclude(&mut self, id: AgentId, open: &Open, verdict: Verdict, at: u64, entry: u64) {
        let outcome = verdict.outcome;
        let asked = match &open.tool {
            Tool::Script(Some(steps)) => steps.as_slice(),
            _ => &[],
        };
        let steps: Vec<(&Step, bool)> = match &verdict.ran {
            Some(ran) => ran.iter().map(|(step, passed)| (step, *passed)).collect(),
            None => (asked.iter())
                .map(|step| (step, outcome == Outcome::Passed))
                .collect(),
        };
        self.end_run(id, open, &steps, &verdict, at, entry);
        if verdict.ran.is_some() || outcome == Outcome::Passed {
            self.win(id, &steps, &verdict, at, entry);
        }
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        let clears = |agent: &mut Agent, program: &str| {
            agent.failures.retain(|(failed, _)| failed != program);
        };
        for (step, passed) in &steps {
            if *passed {
                clears(agent, &step.program);
            }
        }
        // A run that failed counts whatever the script made of it.
        let failed = steps.iter().rev().find(|(step, passed)| {
            !passed && (outcome == Outcome::Failed || matches!(step.act, Some(Act::Run(_))))
        });
        let failed = match (failed, &verdict.tool) {
            (_, Some(tool)) => match outcome {
                Outcome::Failed => Some(tool.as_str()),
                Outcome::Passed => {
                    clears(agent, tool);
                    None
                }
                Outcome::Unknown => None,
            },
            _ if outcome == Outcome::Unknown => None,
            (Some((step, _)), None) => (!step.looks).then_some(step.program.as_str()),
            (None, None) => None,
        };
        if let Some(failed) = failed {
            let stale = (agent.failures.last())
                .is_some_and(|(_, last)| at.saturating_sub(*last) >= FAILING_WINDOW);
            if stale {
                agent.failures.clear();
            }
            agent.failures.push((failed.to_owned(), at));
        }
    }

    fn end_run(
        &mut self,
        id: AgentId,
        open: &Open,
        steps: &[(&Step, bool)],
        verdict: &Verdict,
        at: u64,
        entry: u64,
    ) {
        let runs: Vec<(&Ran, bool)> = steps
            .iter()
            .filter_map(|(step, passed)| match &step.act {
                Some(Act::Run(run)) => Some((run, *passed)),
                _ => None,
            })
            .collect();
        let Some((first, _)) = runs.first().filter(|_| verdict.outcome != Outcome::Unknown) else {
            // Refused, stopped, or never reached.
            self.drop_run(open.run);
            return;
        };
        let passed = runs.iter().all(|(_, passed)| *passed);
        let end = Some(RunEnd { at_ms: at, passed });
        let held = (self.runs.iter_mut().rev()).find(|run| Some(run.id) == open.run);
        if let Some(run) = held {
            run.ended = end;
        } else {
            self.runs.push(Run {
                id: fnv1a([entry, open.at_ms]),
                agent: id,
                kind: first.kind,
                started_ms: open.at_ms,
                ended: end,
                label: first.label.clone(),
            });
        }
        let Some(project) = self.project_of(id) else {
            return;
        };
        let tracks = self.bugs.entry(project.clone()).or_default();
        for (run, passed) in runs {
            if passed {
                beat(tracks, run, at);
            } else if let Some(error) = &verdict.error {
                meet_bug(tracks, &project, run, error, at);
            }
        }
    }

    /// Note what of `steps` shipped, as the one win a script is.
    fn win(
        &mut self,
        id: AgentId,
        steps: &[(&Step, bool)],
        verdict: &Verdict,
        at: u64,
        entry: u64,
    ) {
        let Some(project) = self.project_of(id) else {
            return;
        };
        let Some(agent) = self.agents.get_mut(&id) else {
            return;
        };
        let mut won: Option<(WinKind, String)> = None;
        let rank = |kind: WinKind| match kind {
            WinKind::Release => 2,
            WinKind::Merge => 1,
            WinKind::Push => 0,
        };
        let done = steps.iter().filter(|(_, passed)| *passed);
        for act in done.filter_map(|(step, _)| step.act.as_ref()) {
            let shipped = match act {
                Act::Run(_) => continue,
                Act::Commit(subject) => {
                    // One the shell was still to fill in says nothing.
                    if !subject.contains('$') {
                        agent.commit = Some(subject.clone());
                    }
                    continue;
                }
                Act::Merge(branch) => {
                    agent.merged = Some((branch.clone(), at));
                    continue;
                }
                Act::Tag(tag) => {
                    agent.tagged = Some((tag.clone(), at));
                    continue;
                }
                Act::MergeRequest(which) => (
                    WinKind::Merge,
                    format!("PR {}", which.rsplit('/').next().unwrap_or(which))
                        .trim()
                        .to_owned(),
                ),
                Act::Release(what) => (WinKind::Release, what.clone()),
                Act::Push(_) if verdict.nothing_pushed => continue,
                Act::Push(pushed) => agent.shipped(pushed, verdict.on_main, at),
            };
            if (won.as_ref()).is_none_or(|(held, _)| rank(shipped.0) >= rank(*held)) {
                won = Some(shipped);
            }
        }
        let Some((kind, title)) = won else {
            return;
        };
        // A forked session's copy of the entry tells of the same win.
        if self.wins.iter().any(|win| win.id == entry) {
            return;
        }
        if let Some(agent) = self.agents.get_mut(&id) {
            agent.deed = Some(Deed {
                kind: DeedKind::Ship,
                at_ms: at,
            });
        }
        self.wins.push(Win {
            id: entry,
            project: project.to_string(),
            kind,
            at_ms: at,
            title: one_line(&title),
        });
    }

    /// Who, of those not on the move, still has something to come: a job, an
    /// answer, a helper's word. Someone who waits for one of these does too.
    fn expecting(&self, now: u64) -> HashSet<AgentId> {
        let mut out: HashSet<AgentId> = (self.agents.values())
            .filter(|agent| agent.is_there(now) && self.expects_alone(agent, now))
            .map(|agent| agent.who.id)
            .collect();
        loop {
            let mut found = Vec::new();
            for id in &out {
                let agent = &self.agents[id];
                found.extend(agent.who.parent);
                found.extend(agent.owes.iter().copied());
            }
            let before = out.len();
            out.extend(found.into_iter().filter(|id| self.agents.contains_key(id)));
            if out.len() == before {
                return out;
            }
        }
    }

    /// [`Self::expecting`], by what `agent` does itself.
    fn expects_alone(&self, agent: &Agent, now: u64) -> bool {
        let moves = agent.waits.is_none() && agent.rested_ms.is_none();
        let unknown_helper = |helper: &Option<String>| match helper {
            // One it can be seen working by its own transcript.
            Some(name) => self.called(agent.who.id, name).is_none(),
            None => true,
        };
        moves
            || agent.asks_user().is_some()
            || !agent.services.is_empty()
            || agent.jobs.values().any(unknown_helper)
            || (agent.asked_outside).is_some_and(|at| now.saturating_sub(at) < OUTSIDE_ANSWER)
    }

    fn wait_of(&self, agent: &Agent, expecting: &HashSet<AgentId>, now: u64) -> Option<Wait> {
        if agent.exited {
            return None;
        }
        if let Some(since_ms) = agent.asks_user() {
            return Some(Wait {
                kind: WaitKind::User,
                since_ms,
                idle: false,
            });
        }
        let since_ms = agent.waits?.since_ms;
        if !agent.is_there(now) {
            return None;
        }
        let own = agent.who.id;
        let word_to_come = (self.agents.values()).any(|other| {
            expecting.contains(&other.who.id)
                && (other.owes.contains(&own) || other.who.parent == Some(own))
        });
        // A service seldom ends, so it is waited for only when nobody else is.
        let is_job = agent.jobs.values().any(Option::is_none)
            || (!agent.services.is_empty() && !word_to_come);
        let lead_works = agent
            .who
            .parent
            .is_some_and(|lead| expecting.contains(&lead));
        let patience = if lead_works { STANDING_BY } else { IDLE_AFTER };
        Some(Wait {
            kind: if is_job {
                WaitKind::Job
            } else {
                WaitKind::Agent
            },
            since_ms,
            idle: !expecting.contains(&own) && now.saturating_sub(since_ms) >= patience,
        })
    }

    /// Since when `lead`'s session waits for the user's next word, as
    /// [`AgentSignals::done_ms`] tells it.
    fn done_since(&self, lead: &Agent, now: u64) -> Option<u64> {
        let rested = lead.rested_ms?;
        // A service runs on whether or not anybody works.
        let more_to_come = lead.exited
            || lead.who.parent.is_some()
            || lead.asks_user().is_some()
            || !lead.jobs.is_empty()
            || (lead.asked_outside).is_some_and(|at| now.saturating_sub(at) < OUTSIDE_ANSWER);
        if more_to_come {
            return None;
        }
        let mut since = rested;
        let own = lead.who.id;
        for helper in (self.agents.values()).filter(|a| a.who.lead == own && a.who.id != own) {
            if helper.rested_ms.is_none() && helper.is_there(now) {
                return None;
            }
            since = since.max(helper.heard_ms);
        }
        (now.saturating_sub(since) < DONE_SHOWN).then_some(since)
    }

    /// Who waits for nothing at `now`, as [`Wait::idle`] marks it.
    pub(super) fn stuck(&self, now: u64) -> HashSet<AgentId> {
        if self.agents.values().all(|agent| agent.waits.is_none()) {
            return HashSet::new();
        }
        let expecting = self.expecting(now);
        (self.agents.values())
            .filter(|agent| {
                self.wait_of(agent, &expecting, now)
                    .is_some_and(|wait| wait.idle)
            })
            .map(|agent| agent.who.id)
            .collect()
    }

    /// Forget what is past showing.
    fn forget(&mut self, now: u64) {
        let past = |at: u64, shown: u64| now.saturating_sub(at) >= shown;
        self.talks.retain(|talk| !past(talk.at_ms, TALK_SHOWN));
        self.wins.retain(|win| !past(win.at_ms, WIN_SHOWN));
        let gone: Vec<AgentId> = (self.agents.values())
            .filter(|agent| past(agent.heard_ms, REMEMBERED))
            // A lead names its helpers' project.
            .filter(|agent| {
                let lead = agent.who.id;
                !(self.agents.values())
                    .any(|other| other.who.lead == lead && !past(other.heard_ms, REMEMBERED))
            })
            .map(|agent| agent.who.id)
            .collect();
        for id in gone {
            self.agents.remove(&id);
        }
        let agents = &self.agents;
        self.runs.retain(|run| match run.ended {
            Some(end) => !past(end.at_ms, RUN_SHOWN),
            None => agents
                .get(&run.agent)
                .is_some_and(|agent| agent.is_there(now)),
        });
        for tracks in self.bugs.values_mut() {
            tracks.retain(|track| match track.beaten_ms {
                Some(beaten) => !past(beaten, RUN_SHOWN),
                None => track
                    .tries
                    .last()
                    .is_some_and(|last| !past(*last, BUG_WINDOW)),
            });
        }
    }

    /// The office's signals at `now`.
    pub(super) fn signals(&mut self, now: u64) -> Signals {
        debug_assert!(!self.keeps_all, "a replay's fold tells of the past");
        self.forget(now);
        let expecting = self.expecting(now);
        let agents = (self.agents.values())
            .filter_map(|agent| {
                let signals = AgentSignals {
                    wait: self.wait_of(agent, &expecting, now),
                    done_ms: self.done_since(agent, now),
                    task: agent.task(),
                    deed: agent
                        .deed
                        .filter(|deed| now.saturating_sub(deed.at_ms) < DEED_SHOWN),
                    failing: agent.failing(now),
                    strain: if agent.exited { 0 } else { agent.strain(now) },
                };
                (signals != AgentSignals::default()).then_some((agent.who.id, signals))
            })
            .collect();
        let mut projects = BTreeMap::new();
        for agent in self.agents.values().filter(|agent| agent.heard_ms > 0) {
            let Some(name) = self.project_of(agent.who.id) else {
                continue;
            };
            if projects.contains_key(&*name) {
                continue;
            }
            let mut project = self.projects.get(&*name).cloned().unwrap_or_default();
            project.bug = self.bugs.get(&name).and_then(|tracks| shown_bug(tracks));
            projects.insert(name.to_string(), project);
        }
        Signals {
            agents,
            talks: self.talks.clone(),
            runs: self.runs.clone(),
            wins: self.wins.clone(),
            projects,
        }
    }
}

impl Agent {
    fn task(&self) -> Option<String> {
        let leads = self.who.parent.is_none() && !self.exited;
        let task = self.doing.as_ref().or(self.title.as_ref());
        task.filter(|task| leads && !task.is_empty()).cloned()
    }

    /// Something came for it to act on.
    fn wake(&mut self) {
        self.exited = false;
        self.rested_ms = None;
        self.waits = None;
    }

    /// What a push of this agent's ships.
    fn shipped(&mut self, pushed: &Pushed, on_main: bool, at: u64) -> (WinKind, String) {
        let lately = |held: &Option<(String, u64)>| {
            (held.as_ref())
                .filter(|(_, since)| at.saturating_sub(*since) < MERGE_WAITS)
                .map(|(name, _)| name.clone())
        };
        let version = (pushed.version.clone())
            .or_else(|| pushed.tags.then(|| lately(&self.tagged)).flatten());
        if let Some(version) = version {
            self.tagged = None;
            return (WinKind::Release, version);
        }
        let main = match &pushed.branch {
            Some(branch) => MAIN.contains(&branch.as_str()),
            None => on_main,
        };
        if main && let Some(branch) = lately(&self.merged) {
            self.merged = None;
            return (WinKind::Merge, branch);
        }
        let title = (self.commit.clone())
            .or_else(|| pushed.branch.clone())
            .unwrap_or_else(|| "git push".to_owned());
        (WinKind::Push, title)
    }
}

/// `title` less the word omp files it under, `UNITY: ` say, which its name tag
/// shows.
fn unfiled(title: &str) -> &str {
    let is_word = |word: &str| {
        let word = word.rsplit(|c: char| !c.is_alphanumeric()).next();
        word.is_some_and(|w| !w.is_empty() && !w.chars().any(char::is_lowercase))
    };
    match title.split_once(": ") {
        Some((word, rest)) if word.chars().count() <= FILED_MAX && is_word(word) => rest,
        _ => title,
    }
}

/// The runs among what `tool` was asked.
fn ran(tool: &Tool) -> impl Iterator<Item = &Ran> {
    let steps = match tool {
        Tool::Script(Some(steps)) => steps.as_slice(),
        _ => &[],
    };
    steps.iter().filter_map(|step| match &step.act {
        Some(Act::Run(run)) => Some(run),
        _ => None,
    })
}

/// The bug `tracks` show: one that stands before one lately beaten, then the
/// latest met.
fn shown_bug(tracks: &[Track]) -> Option<Bug> {
    let track = (tracks.iter())
        .filter(|track| track.tries.len() >= BUG_FROM)
        .max_by_key(|track| (track.beaten_ms.is_none(), track.tries.last().copied()))?;
    Some(Bug {
        id: track.id,
        title: track.title.clone(),
        tries: u32::try_from(track.tries.len()).unwrap_or(u32::MAX),
        since_ms: *track.tries.first()?,
        beaten_ms: track.beaten_ms,
    })
}

fn meet_bug(tracks: &mut Vec<Track>, project: &str, run: &Ran, error: &str, at: u64) {
    let id = key(&format!("{project}\n{}", same_failure(error)));
    let index = tracks
        .iter()
        .position(|track| track.id == id)
        .unwrap_or_else(|| {
            tracks.push(Track {
                id,
                title: error.to_owned(),
                tries: Vec::new(),
                words: Vec::new(),
                beaten_ms: None,
            });
            tracks.len() - 1
        });
    let track = &mut tracks[index];
    // Back after its defeat, it starts over.
    if track.beaten_ms.take().is_some() {
        track.tries.clear();
    }
    track
        .tries
        .retain(|tried| at.saturating_sub(*tried) < BUG_WINDOW);
    track.tries.push(at);
    track.words.clone_from(&run.words);
}

/// `run` passed, and with it whatever it had failed on.
fn beat(tracks: &mut Vec<Track>, run: &Ran, at: u64) {
    // It covers what failed when it is no narrower: every word it adds names
    // the failure itself.
    let covers = |track: &Track| {
        run.words.first() == track.words.first()
            && (run.words.iter())
                .all(|word| track.words.contains(word) || track.title.contains(word.as_str()))
    };
    tracks.retain_mut(|track| {
        if track.beaten_ms.is_none() && covers(track) {
            track.beaten_ms = Some(at);
            return track.tries.len() >= BUG_FROM;
        }
        true
    });
}

/// `error` without what changes from one try to the next: numbers, and the
/// folders of a path.
fn same_failure(error: &str) -> String {
    let mut out = String::new();
    for word in error.split_whitespace() {
        let word = word.rsplit(['/', '\\']).next().unwrap_or(word);
        for c in word.chars() {
            if !c.is_ascii_digit() {
                out.extend(c.to_lowercase());
            } else if !out.ends_with('#') {
                out.push('#');
            }
        }
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests;
