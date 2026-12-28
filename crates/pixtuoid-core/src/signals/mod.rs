//! What the agents of this machine are really doing, beyond the state a slot
//! holds: who waits for nothing, who wrote to whom, what fails, what builds and
//! what shipped. Read from the transcripts by a watcher of its own, so the
//! reducer never sees it.
//!
//! It holds text (messages, commands, titles), so it stays on this machine:
//! [`crate::remote::encode`] has no way to name it, and only `pixtuoid web`'s
//! loopback page is sent one, as an event of its own.
//!
//! Every time is epoch milliseconds, and every agent the id its slot has.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::AgentId;

#[cfg(feature = "native")]
mod commands;
#[cfg(feature = "native")]
mod day;
#[cfg(feature = "native")]
mod fold;
#[cfg(feature = "native")]
mod native;
#[cfg(feature = "native")]
mod omp;

#[cfg(feature = "native")]
pub use day::day;
#[cfg(feature = "native")]
pub use native::watch;

/// How many characters of a message, a command or a title are kept.
pub const TEXT_MAX: usize = 120;

/// The office's signals now. An agent, talk or run about somebody the scene
/// doesn't hold is ignored by whoever draws.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signals {
    /// Each agent with something to say beyond its slot.
    pub agents: BTreeMap<AgentId, AgentSignals>,
    /// The latest messages between agents, oldest first.
    pub talks: Vec<Talk>,
    /// The runs under way and those lately ended, oldest first.
    pub runs: Vec<Run>,
    /// What shipped lately, oldest first.
    pub wins: Vec<Win>,
    /// Each project worked on today, by the name its zone has.
    pub projects: BTreeMap<String, Project>,
}

/// One agent's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSignals {
    /// What it waits for, while it does.
    pub wait: Option<Wait>,
    /// For a session's first agent, since when all of it is done and only the
    /// user's next word goes on with it; `None` once left for hours.
    pub done_ms: Option<u64>,
    /// For a session's first agent, what it works on: its plan's item under way,
    /// else its session's title. One line of at most [`TEXT_MAX`] characters.
    pub task: Option<String>,
    /// What it lately did that others would get up for.
    pub deed: Option<Deed>,
    /// Its last calls failing one after the other.
    pub failing: Option<Failing>,
    /// How hard it works, 0 to 100: its calls and tokens of the last minutes.
    pub strain: u8,
}

/// Something an agent did, of the kinds worth showing by themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deed {
    /// Which.
    pub kind: DeedKind,
    /// When.
    pub at_ms: u64,
}

/// Which deed it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeedKind {
    /// It wrote its plan, or added to it.
    Plan,
    /// It searched the web.
    Research,
    /// It shipped something, a [`Win`].
    Ship,
}

/// A wait under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    /// What for.
    pub kind: WaitKind,
    /// Since when.
    pub since_ms: u64,
    /// Whether nothing is known that could end it: no job of its own runs, no
    /// answer is owed, no helper works.
    pub idle: bool,
}

/// What a wait is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    /// The user's answer or approval.
    User,
    /// A job or a service it started.
    Job,
    /// A helper it started, or another agent's message.
    Agent,
}

/// Calls failing one after the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failing {
    /// How many, at least 2.
    pub times: u32,
    /// Since the first of them.
    pub since_ms: u64,
}

/// One message from an agent to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Talk {
    /// The same for as long as it is named.
    pub id: u64,
    /// Who wrote it.
    pub from: AgentId,
    /// Who it reached.
    pub to: AgentId,
    /// When it reached them.
    pub at_ms: u64,
    /// Its start, one line of at most [`TEXT_MAX`] characters.
    pub text: String,
}

/// A build or a test run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// The same for as long as it is named.
    pub id: u64,
    /// Who runs it.
    pub agent: AgentId,
    /// Which.
    pub kind: RunKind,
    /// Since when.
    pub started_ms: u64,
    /// Its end; `None` while it runs.
    pub ended: Option<RunEnd>,
    /// What runs, one line of at most [`TEXT_MAX`] characters.
    pub label: String,
}

/// Which run it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// It compiles or packages.
    Build,
    /// It tests.
    Test,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEnd {
    /// When.
    pub at_ms: u64,
    /// Whether it passed.
    pub passed: bool,
}

/// Something that shipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Win {
    /// The same for as long as it is named.
    pub id: u64,
    /// Whose project, as [`Signals::projects`] names it.
    pub project: String,
    /// Which.
    pub kind: WinKind,
    /// When.
    pub at_ms: u64,
    /// What, one line of at most [`TEXT_MAX`] characters.
    pub title: String,
}

/// What kind of thing shipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WinKind {
    /// A release or a version tag: the office celebrates it.
    Release,
    /// Work merged into the main branch.
    Merge,
    /// Commits pushed.
    Push,
}

/// One project's day.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    /// How far its office has grown, 0 to [`Project::TOP_LEVEL`], from the
    /// work done on it over the last week. It never drops within a day.
    pub level: u8,
    /// When it reached its level, while watched; `None` for one it had from the start.
    pub grown_ms: Option<u64>,
    /// The bug that keeps coming back.
    pub bug: Option<Bug>,
}

impl Project {
    /// The highest [`level`](Self::level).
    pub const TOP_LEVEL: u8 = 4;
}

/// One failure met again and again by a project's agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bug {
    /// The same for as long as it is the same failure.
    pub id: u64,
    /// What fails, one line of at most [`TEXT_MAX`] characters.
    pub title: String,
    /// The tries that failed on it, at least 3.
    pub tries: u32,
    /// Since the first of them.
    pub since_ms: u64,
    /// When it was beaten; `None` while it stands.
    pub beaten_ms: Option<u64>,
}

/// A stretch of time worked, for a replay: who was there and what they did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Its first moment.
    pub from_ms: u64,
    /// Its last.
    pub to_ms: u64,
    /// Everyone who worked in it, by when they came.
    pub agents: Vec<DayAgent>,
    /// Every message, run and win in it, oldest first.
    pub talks: Vec<Talk>,
    /// As [`talks`](Self::talks).
    pub runs: Vec<Run>,
    /// As [`talks`](Self::talks).
    pub wins: Vec<Win>,
}

/// One agent's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayAgent {
    /// Who.
    pub id: AgentId,
    /// Its lead, for a helper.
    pub parent: Option<AgentId>,
    /// Its name, as its slot's label.
    pub name: String,
    /// The folder it works in, which its project is found from.
    pub cwd: String,
    /// The project, as [`Signals::projects`] names it.
    pub project: String,
    /// What it did, one after the other, with no two alike in a row. Before the
    /// first and after the last it isn't there.
    pub spans: Vec<Span>,
}

/// A stretch of one agent's day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// Its start.
    pub from_ms: u64,
    /// Its end.
    pub to_ms: u64,
    /// What it did.
    pub doing: Doing,
}

/// What an agent does over a [`Span`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Doing {
    /// It works.
    Work,
    /// It waits for a job, a helper or a message.
    Wait,
    /// It waits for nothing: what [`Wait::idle`] marks live.
    Stuck,
    /// It waits for the user.
    User,
    /// It has nothing to do.
    Idle,
}

/// `text` as the one line a signal keeps of it.
#[cfg(feature = "native")]
fn one_line(text: &str) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        // One past the cut shows that there is one.
        line.extend(word.chars().filter(|c| !c.is_control()).take(TEXT_MAX + 1));
        // Past any cut the rest needn't be read.
        if line.len() > TEXT_MAX * char::MAX_LEN_UTF8 {
            break;
        }
    }
    if line.chars().count() > TEXT_MAX {
        line = crate::source::decoder::ellipsize(&line, TEXT_MAX - 1);
    }
    line
}
