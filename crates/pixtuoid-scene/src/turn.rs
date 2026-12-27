//! Whose session waits for the user: to answer it, or to say what comes next.

use std::time::SystemTime;

use pixtuoid_core::signals::{AgentSignals, WaitKind};
use pixtuoid_core::state::ActivityState;
use pixtuoid_core::{AgentId, AgentSlot, SceneState};

use crate::anim::epoch_ms;
use crate::nameplate::Nameplate;

/// How long a session is done before it calls: the user is often still reading
/// what it said.
const CALLS_AFTER_MS: u64 = 2 * 60_000;
/// How long until it calls as loud as it gets.
const LOUDEST_AFTER_MS: u64 = 60 * 60_000;
/// How loud it starts.
const FIRST_CALL: f32 = 0.35;

/// One agent the user is awaited by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub(crate) id: AgentId,
    /// It asked something, rather than being done.
    pub(crate) asks: bool,
    pub(crate) since_ms: u64,
}

impl Turn {
    /// `agent`'s, however lately it began: see [`due`](Self::due).
    pub(crate) fn of(agent: &AgentSlot, signals: Option<&AgentSignals>) -> Option<Self> {
        let id = agent.agent_id;
        let asked = (signals.and_then(|s| s.wait.as_ref()))
            .filter(|wait| wait.kind == WaitKind::User)
            .map(|wait| wait.since_ms)
            .or_else(|| {
                matches!(agent.state, ActivityState::RequiresAction { .. })
                    .then(|| epoch_ms(agent.state_started_at))
            });
        if let Some(since_ms) = asked {
            return Some(Self {
                id,
                asks: true,
                since_ms,
            });
        }
        let idle = matches!(agent.state, ActivityState::Idle);
        let since_ms = signals?.done_ms.filter(|_| idle)?;
        Some(Self {
            id,
            asks: false,
            since_ms,
        })
    }

    pub(crate) fn for_ms(self, ms: u64) -> u64 {
        ms.saturating_sub(self.since_ms)
    }

    /// Whether it calls by `ms`: one just done leaves the user time to read.
    pub(crate) fn due(self, ms: u64) -> bool {
        self.asks || self.for_ms(ms) >= CALLS_AFTER_MS
    }

    /// `project`'s call as a sign says it in `cells`, the name cut to what the
    /// rest leaves.
    pub(crate) fn says(self, project: &str, ms: u64, cells: usize) -> String {
        let mut says = String::from(if self.asks {
            " asks you"
        } else {
            ": your turn"
        });
        let for_ms = self.for_ms(ms);
        if for_ms >= 60_000 {
            says.push(' ');
            says.push_str(&crate::brief::spent(for_ms));
        }
        let left = cells.saturating_sub(says.len());
        let name = Nameplate::bare(project);
        let name = name.fit(u16::try_from(left).unwrap_or(u16::MAX));
        format!("{}{says}", name.trim_end())
    }

    /// How loud it calls, up to 1.
    pub(crate) fn loudness(self, ms: u64) -> f32 {
        if self.asks {
            return 1.0;
        }
        let share = self.for_ms(ms) as f32 / LOUDEST_AFTER_MS as f32;
        FIRST_CALL + (1.0 - FIRST_CALL) * share.min(1.0)
    }
}

/// Everyone who waits for the user, or will once it is [`due`](Turn::due), whom
/// to see to first at the front: questions before sessions done, then the
/// longest wait.
pub(crate) fn turns(scene: &SceneState) -> Vec<Turn> {
    let mut turns: Vec<Turn> = (scene.agents.values())
        .filter(|agent| agent.exiting_at.is_none())
        .filter_map(|agent| Turn::of(agent, scene.signals.agents.get(&agent.agent_id)))
        .collect();
    turns.sort_by_key(|turn| (!turn.asks, turn.since_ms, turn.id));
    turns
}

/// The agent of `scene` who waits for the user and is to be seen to first.
pub fn first_in_line(scene: &SceneState, now: SystemTime) -> Option<AgentId> {
    let ms = epoch_ms(now);
    (turns(scene).into_iter())
        .find(|turn| turn.due(ms))
        .map(|turn| turn.id)
}
