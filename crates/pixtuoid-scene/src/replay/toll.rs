//! What the day's hours went to: work, waiting for the user, waiting for
//! nothing.

use std::collections::BTreeMap;

use pixtuoid_core::signals::{Day, Doing};

use super::time_map::TimeMap;

/// How many of those who lost the most the closing card names.
const NAMED: usize = 3;

/// Agents' time worked and lost, in ms. A wait for something is neither.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Toll {
    pub(crate) work: u64,
    pub(crate) user: u64,
    pub(crate) nothing: u64,
}

impl Toll {
    /// What was lost waiting for the user or for nothing.
    pub(crate) fn lost(&self) -> u64 {
        self.user + self.nothing
    }

    fn spend(&mut self, doing: Doing, ms: u64) {
        match doing {
            Doing::Work => self.work += ms,
            Doing::User => self.user += ms,
            Doing::Stuck => self.nothing += ms,
            Doing::Wait | Doing::Idle => {}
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
pub(crate) struct Loser {
    pub(crate) name: String,
    pub(crate) project: String,
    pub(crate) toll: Toll,
}

/// The day in numbers.
#[derive(Debug, Default)]
pub(crate) struct Summary {
    pub(crate) agents: usize,
    pub(crate) shipped: usize,
    pub(crate) total: Toll,
    pub(crate) projects: BTreeMap<String, Toll>,
    /// Those who lost the most, the most first.
    pub(crate) losers: Vec<Loser>,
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
            for span in &agent.spans {
                if let Some(within) = super::within(day, span) {
                    toll.spend(span.doing, within.end - within.start);
                }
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
    pub(crate) fn slowest(&self) -> Option<(&str, u64)> {
        (self.projects.iter())
            .map(|(name, toll)| (name.as_str(), toll.lost()))
            .filter(|&(_, lost)| lost > 0)
            .max_by_key(|&(_, lost)| lost)
    }
}

/// A stretch of the replay over which as many do the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mix {
    /// Its end, in seconds into the replay; it starts where the last one ended.
    pub(crate) until: f64,
    /// How many have something under way, wait for the user and wait for
    /// nothing.
    pub(crate) agents: [u32; 3],
}

/// Which of [`Mix::agents`] counts one `doing` so; `None` for one with nothing
/// to do.
fn counted(doing: Doing) -> Option<usize> {
    match doing {
        // A build or a helper it waits for is the office at work, not nobody.
        Doing::Work | Doing::Wait => Some(0),
        Doing::User => Some(1),
        Doing::Stuck => Some(2),
        Doing::Idle => None,
    }
}

/// What the office did over the whole of `day`, as `map` shows it.
pub(super) fn mixes(day: &Day, map: &TimeMap) -> Vec<Mix> {
    let mut turns: Vec<(u64, usize, bool)> = (day.agents.iter())
        .flat_map(|agent| &agent.spans)
        .filter_map(|span| Some((super::within(day, span)?, counted(span.doing)?)))
        .flat_map(|(span, of)| [(span.start, of, true), (span.end, of, false)])
        .collect();
    turns.sort_unstable_by_key(|&(at, ..)| at);
    let mut agents = [0u32; 3];
    let mut mixes: Vec<Mix> = Vec::new();
    for turn in turns.chunk_by(|a, b| a.0 == b.0) {
        let until = map.shown(turn[0].0).as_secs_f64();
        mixes.push(Mix { until, agents });
        // Beginnings first: an end of one this very moment began has to count.
        for &(_, of, _) in turn.iter().filter(|(.., begins)| *begins) {
            agents[of] += 1;
        }
        for &(_, of, _) in turn.iter().filter(|(.., begins)| !begins) {
            agents[of] -= 1;
        }
    }
    mixes
}
