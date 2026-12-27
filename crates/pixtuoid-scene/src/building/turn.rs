//! Whose session waits for the user: to answer it, or to say what comes next.

use std::time::SystemTime;

use pixtuoid_core::signals::{AgentSignals, WaitKind};
use pixtuoid_core::state::ActivityState;
use pixtuoid_core::{AgentId, AgentSlot, SceneState};

use super::plan::present;
use crate::anim::epoch_ms;

/// How long a session is done before it calls: the user is often still reading
/// what it said.
const CALLS_AFTER_MS: u64 = 2 * 60_000;
/// How long until it calls as loud as it gets.
const LOUDEST_AFTER_MS: u64 = 60 * 60_000;
/// How loud it starts.
const FIRST_CALL: f32 = 0.35;

/// One agent the user is awaited by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Turn {
    pub(super) id: AgentId,
    /// It asked something, rather than being done.
    pub(super) asks: bool,
    pub(super) for_ms: u64,
}

impl Turn {
    pub(super) fn of(agent: &AgentSlot, signals: Option<&AgentSignals>, ms: u64) -> Option<Self> {
        let id = agent.agent_id;
        let asked = (signals.and_then(|s| s.wait.as_ref()))
            .filter(|wait| wait.kind == WaitKind::User)
            .map(|wait| wait.since_ms)
            .or_else(|| {
                matches!(agent.state, ActivityState::RequiresAction { .. })
                    .then(|| epoch_ms(agent.state_started_at))
            });
        if let Some(since) = asked {
            return Some(Self {
                id,
                asks: true,
                for_ms: ms.saturating_sub(since),
            });
        }
        let idle = matches!(agent.state, ActivityState::Idle);
        let since = signals?.done_ms.filter(|_| idle)?;
        let for_ms = ms.saturating_sub(since);
        (for_ms >= CALLS_AFTER_MS).then_some(Self {
            id,
            asks: false,
            for_ms,
        })
    }

    /// How loud it calls, up to 1.
    pub(super) fn loudness(self) -> f32 {
        if self.asks {
            return 1.0;
        }
        let share = self.for_ms as f32 / LOUDEST_AFTER_MS as f32;
        FIRST_CALL + (1.0 - FIRST_CALL) * share.min(1.0)
    }
}

/// Everyone in the building who waits for the user, whom to see to first at the
/// front: questions before sessions done, then the longest wait.
pub(super) fn turns(scene: &SceneState, ms: u64) -> Vec<Turn> {
    let mut turns: Vec<Turn> = present(scene)
        .filter_map(|agent| Turn::of(agent, scene.signals.agents.get(&agent.agent_id), ms))
        .collect();
    turns.sort_by_key(|turn| (!turn.asks, std::cmp::Reverse(turn.for_ms), turn.id));
    turns
}

/// The agent of `scene` who waits for the user and is to be seen to first.
pub fn first_in_line(scene: &SceneState, now: SystemTime) -> Option<AgentId> {
    turns(scene, epoch_ms(now)).first().map(|turn| turn.id)
}
