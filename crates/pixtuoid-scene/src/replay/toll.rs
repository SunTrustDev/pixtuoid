//! What the day's hours went to: work, waiting for the user, waiting for
//! nothing.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Duration;

use pixtuoid_core::signals::{Day, Doing, Span};

use super::time_map::TimeMap;

/// A wait longer than this waited for nothing: a job, a helper or an answer
/// that was coming would have come.
pub(super) const LONG_WAIT: Duration = Duration::from_mins(5);

/// How many of those who lost the most the closing card names.
const NAMED: usize = 3;

/// What a stretch of an agent's day went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    /// Work, a short wait for some of it included.
    Work,
    /// Waiting for the user.
    User,
    /// Waiting for nothing.
    Nothing,
}

impl Use {
    /// `span`'s; `None` for one with nothing to do, which costs nobody.
    pub(super) fn of(span: &Span) -> Option<Self> {
        match span.doing {
            Doing::Work => Some(Self::Work),
            Doing::Wait if is_long(span.to_ms.saturating_sub(span.from_ms)) => Some(Self::Nothing),
            Doing::Wait => Some(Self::Work),
            Doing::User => Some(Self::User),
            Doing::Idle => None,
        }
    }
}

/// Whether a wait of `ms` is past [`LONG_WAIT`].
fn is_long(ms: u64) -> bool {
    Duration::from_millis(ms) > LONG_WAIT
}

/// Agents' time by its [`Use`], in ms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Toll {
    pub(super) work: u64,
    pub(super) user: u64,
    pub(super) nothing: u64,
}

impl Toll {
    /// What wasn't worked.
    pub(super) fn lost(&self) -> u64 {
        self.user + self.nothing
    }

    fn part(&mut self, of: Use) -> &mut u64 {
        match of {
            Use::Work => &mut self.work,
            Use::User => &mut self.user,
            Use::Nothing => &mut self.nothing,
        }
    }

    fn add(&mut self, other: &Self) {
        self.work += other.work;
        self.user += other.user;
        self.nothing += other.nothing;
    }
}

/// Someone who lost time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Loser {
    pub(super) name: String,
    pub(super) project: String,
    pub(super) toll: Toll,
}

/// The day in numbers.
#[derive(Debug, Default)]
pub(super) struct Summary {
    pub(super) agents: usize,
    pub(super) shipped: usize,
    pub(super) total: Toll,
    pub(super) projects: BTreeMap<String, Toll>,
    /// Those who lost the most, the most first.
    pub(super) losers: Vec<Loser>,
}

impl Summary {
    /// `day`'s.
    pub(super) fn of(day: &Day) -> Self {
        let mut summary = Self {
            shipped: day.wins.len(),
            ..Self::default()
        };
        for agent in day.agents.iter().filter(|a| super::stay(day, a).is_some()) {
            let mut toll = Toll::default();
            for (what, span) in uses(day, &agent.spans) {
                *toll.part(what) += span.end - span.start;
            }
            summary.agents += 1;
            summary.total.add(&toll);
            (summary.projects.entry(agent.project.clone()).or_default()).add(&toll);
            if toll.lost() > 0 {
                summary.losers.push(Loser {
                    name: agent.name.clone(),
                    project: agent.project.clone(),
                    toll,
                });
            }
        }
        (summary.losers).sort_by_key(|loser| std::cmp::Reverse(loser.toll.lost()));
        summary.losers.truncate(NAMED);
        summary
    }

    /// The project that lost the most, if any lost some.
    pub(super) fn slowest(&self) -> Option<(&str, u64)> {
        (self.projects.iter())
            .map(|(name, toll)| (name.as_str(), toll.lost()))
            .filter(|&(_, lost)| lost > 0)
            .max_by_key(|&(_, lost)| lost)
    }
}

/// Each of `spans` within `day` and what it went to.
fn uses<'a>(day: &'a Day, spans: &'a [Span]) -> impl Iterator<Item = (Use, Range<u64>)> + 'a {
    spans.iter().filter_map(|span| {
        let within = super::within(day, span)?;
        Some((Use::of(span)?, within))
    })
}

/// A stretch of the replay over which as many do the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Mix {
    /// Its end, in seconds into the replay; it starts where the last one ended.
    pub(super) until: f64,
    /// How many work, wait for the user and wait for nothing.
    pub(super) agents: [u32; 3],
}

/// What the office did over the whole of `day`, as `map` shows it.
pub(super) fn mixes(day: &Day, map: &TimeMap) -> Vec<Mix> {
    let mut turns: Vec<(u64, Use, bool)> = (day.agents.iter())
        .flat_map(|agent| uses(day, &agent.spans))
        .flat_map(|(what, span)| [(span.start, what, true), (span.end, what, false)])
        .collect();
    turns.sort_unstable_by_key(|&(at, ..)| at);
    let mut agents = [0u32; 3];
    let mut mixes: Vec<Mix> = Vec::new();
    for turn in turns.chunk_by(|a, b| a.0 == b.0) {
        let until = map.shown(turn[0].0).as_secs_f64();
        mixes.push(Mix { until, agents });
        for &(_, what, begins) in turn {
            let of = &mut agents[what as usize];
            *of = if begins {
                *of + 1
            } else {
                of.saturating_sub(1)
            };
        }
    }
    mixes
}
