//! What the whole office comes to, in the few words a sign has: who waits for
//! the user, who works and who is in trouble, and what shipped.

use std::sync::Arc;
use std::time::SystemTime;

use pixtuoid_core::SceneState;
use pixtuoid_core::signals::Signals;
use pixtuoid_core::state::ActivityState;

use crate::anim::{epoch_ms, from_epoch_ms};
use crate::display::zone_hue;
use crate::neon_sign::OfficeMood;
use crate::sprite::Rgb;
use crate::turn::{Turn, turns};

/// The calls failed in a row that make one lost: it won't get out by itself.
pub(crate) const LOST_FROM: u32 = 4;

/// What keeps an agent from getting on, short of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It waits for what nothing known can end.
    Stuck,
    /// Its calls fail one after the other.
    Failing,
}

/// The office's, of the moment its signals were taken.
#[derive(Debug, Clone, Default)]
pub(crate) struct Brief {
    /// Whose turn it is with the user, first the first, and their projects.
    turns: Vec<(Turn, Option<Arc<str>>)>,
    pub(crate) working: usize,
    troubles: Vec<(Trouble, Option<Arc<str>>)>,
    /// What each session is on, by its project.
    pub(crate) tasks: Vec<Task>,
}

/// What one session is on.
#[derive(Debug, Clone)]
pub(crate) struct Task {
    pub(crate) project: String,
    pub(crate) hue: Rgb,
    pub(crate) says: String,
}

impl Brief {
    pub(crate) fn of(scene: &SceneState) -> Self {
        let project = |id| scene.project_of(scene.agents.get(&id)?);
        let mut brief = Self {
            turns: (turns(scene).into_iter())
                .map(|turn| (turn, project(turn.id)))
                .collect(),
            ..Self::default()
        };
        let present = scene.agents.values().filter(|a| a.exiting_at.is_none());
        for agent in present {
            let signals = scene.signals.agents.get(&agent.agent_id);
            if let Some(says) = signals.and_then(|s| s.task.clone()) {
                let project = scene.project_of(agent);
                brief.tasks.push(Task {
                    hue: hue_of(scene, project.as_deref()),
                    project: name_of(project.as_ref()).to_owned(),
                    says,
                });
            }
            if Turn::of(agent, signals).is_some() {
                continue;
            }
            let wait = signals.and_then(|s| s.wait.as_ref());
            let failing = signals.and_then(|s| s.failing.as_ref());
            let trouble = if wait.is_some_and(|wait| wait.idle) {
                Trouble::Stuck
            } else if failing.is_some_and(|failing| failing.times >= LOST_FROM) {
                Trouble::Failing
            } else {
                let works = wait.is_some() || !matches!(agent.state, ActivityState::Idle);
                brief.working += usize::from(works);
                continue;
            };
            brief.troubles.push((trouble, scene.project_of(agent)));
        }
        brief.tasks.sort_by(|a, b| a.project.cmp(&b.project));
        brief
    }

    /// It with the tasks of the projects on `floor` alone: words beside a room are
    /// taken to be about it.
    pub(crate) fn with_tasks_of(mut self, floor: &SceneState) -> Self {
        let here: Vec<_> = (floor.agents.values())
            .map(|agent| floor.project_of(agent))
            .collect();
        self.tasks.retain(|task| {
            here.iter()
                .any(|project| name_of(project.as_ref()) == task.project)
        });
        self
    }

    /// Whom the user is to see to first by `ms`, their project, and how many
    /// wait after them.
    pub(crate) fn next(&self, ms: u64) -> Option<(Turn, &str, usize)> {
        let mut due = self.turns.iter().filter(|(turn, _)| turn.due(ms));
        let (turn, project) = due.next()?;
        Some((*turn, name_of(project.as_ref()), due.count()))
    }

    /// The office's mood by `ms`: whoever waits for the user is not of one floor.
    pub(crate) fn mood(&self, ms: u64) -> OfficeMood {
        match self.next(ms) {
            Some((.., others)) => OfficeMood::Alert {
                requires_action: others + 1,
            },
            None if self.working > 0 => OfficeMood::Running {
                running: self.working,
            },
            None => OfficeMood::Calm,
        }
    }

    pub(crate) fn count(&self, of: Trouble) -> usize {
        (self.troubles.iter())
            .filter(|(trouble, _)| *trouble == of)
            .count()
    }

    /// The one in trouble, where it is only one, and its project.
    pub(crate) fn only_trouble(&self) -> Option<(Trouble, &str)> {
        match &self.troubles[..] {
            [(trouble, project)] => Some((*trouble, name_of(project.as_ref()))),
            _ => None,
        }
    }
}

/// What a sign calls `project`.
pub(crate) fn name_of(project: Option<&Arc<str>>) -> &str {
    project.map_or("Agents", |name| name)
}

/// The colour of whoever works on no project a zone holds.
const NO_ZONE_HUE: Rgb = Rgb::from_u32(0x8a_90a4);

/// The colour of `project`'s zone.
pub(crate) fn hue_of(scene: &SceneState, project: Option<&str>) -> Rgb {
    (scene.zones().iter())
        .find(|zone| Some(&*zone.project) == project)
        .map_or(NO_ZONE_HUE, |zone| zone_hue(zone.hue))
}

/// How much shipped on `now`'s day, and how long ago the last did.
pub(crate) fn shipped(signals: &Signals, now: SystemTime) -> Option<(usize, u64)> {
    let today = crate::tally::local_day(now);
    let wins = (signals.wins.iter())
        .filter(|win| crate::tally::local_day(from_epoch_ms(win.at_ms as f64)) == today);
    let last = wins.clone().map(|win| win.at_ms).max()?;
    Some((wins.count(), epoch_ms(now).saturating_sub(last)))
}

const MINUTE_MS: u64 = 60_000;
const HOUR_MINS: u64 = 60;

/// `ms` as hours and minutes, or minutes alone under an hour.
pub(crate) fn spent(ms: u64) -> String {
    let mins = ms / MINUTE_MS;
    match (mins / HOUR_MINS, mins % HOUR_MINS) {
        (0, mins) => format!("{mins}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, mins) => format!("{hours}h {mins}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_spent_reads_in_hours_and_minutes() {
        let mins = |n: u64| spent(n * MINUTE_MS);
        assert_eq!(
            [mins(0), mins(42), mins(120), mins(200)],
            ["0m", "42m", "2h", "3h 20m"]
        );
    }
}
