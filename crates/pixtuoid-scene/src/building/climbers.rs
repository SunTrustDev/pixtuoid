//! The bugs that keep coming back: each the monster its project's office has,
//! holding on to the tower's wall beside that project's storey.

use std::collections::BTreeSet;
use std::time::SystemTime;

use pixtuoid_core::SceneState;
use pixtuoid_core::signals::{Bug, RunKind};

use super::ink::{Rect, stamp};
use super::plan::{Plan, Storey};
use crate::anim::Motion;
use crate::signals::monster::{Clinging, cling};
use crate::sprite::RgbBuffer;

/// How far its claw reaches over the wall, short of the storeys' numbers.
const GRIP_W: i32 = 3;

/// A wall of the tower.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    West,
    East,
}

/// Every monster, and the storey it hangs beside: the highest of its project's.
fn bugs<'a>(scene: &'a SceneState, plan: &'a Plan) -> Vec<(&'a Storey, &'a str, &'a Bug)> {
    let mut seen = BTreeSet::new();
    (plan.storeys.iter())
        .flat_map(|storey| storey.rooms.iter().map(move |room| (storey, room)))
        .filter_map(|(storey, room)| {
            let project = room.project.as_deref()?;
            let bug = scene.signals.projects.get(project)?.bug.as_ref()?;
            seen.insert(project).then_some((storey, project, bug))
        })
        .collect()
}

/// The monsters at `now`: each on the west wall, or on the east one where
/// another hangs there already.
pub(super) fn draw(buf: &mut RgbBuffer, plan: &Plan, scene: &SceneState, now: SystemTime) {
    let timing = Motion::Full.timing(now);
    let mut hung: Vec<(Side, i32, i32)> = Vec::new();
    for (storey, project, bug) in bugs(scene, plan) {
        let tests = scene.signals.runs.iter().filter(|run| {
            run.kind == RunKind::Test
                && (scene.agents.get(&run.agent))
                    .and_then(|agent| scene.project_of(agent))
                    .is_some_and(|of| &*of == project)
        });
        let Some(it) = cling(bug, tests.clone(), timing, true) else {
            continue;
        };
        let h = i32::from(it.body.height());
        let top = storey.at.y + (storey.at.h - h) / 2;
        let top = top.min(plan.street() - h).max(0);
        let free = |side: Side| {
            (hung.iter()).all(|&(on, from, to)| on != side || top + h <= from || to <= top)
        };
        let east = !free(Side::West) && free(Side::East);
        let (side, it) = if east {
            (Side::East, cling(bug, tests, timing, false).unwrap_or(it))
        } else {
            (Side::West, it)
        };
        hung.push((side, top, top + h));
        hang(buf, plan, &it, (side, top));
    }
}

/// `it` on `side`, its top at row `top`: before the wall where the sky beside it
/// is wide enough, else looking out from behind it.
fn hang(buf: &mut RgbBuffer, plan: &Plan, it: &Clinging, (side, top): (Side, i32)) {
    let tower = plan.tower;
    let w = i32::from(it.body.width());
    let sky = match side {
        Side::West => Rect::new(0, 0, tower.x, plan.street()),
        Side::East => Rect::new(tower.right(), 0, plan.size.0 - tower.right(), plan.street()),
    };
    let before = w - GRIP_W <= sky.w;
    let x = match (side, before) {
        (Side::West, true) => tower.x - w + GRIP_W,
        (Side::West, false) => 0,
        (Side::East, true) => tower.right() - GRIP_W,
        (Side::East, false) => plan.size.0 - w,
    };
    // It drops until the street hides it.
    let fallen = (it.fallen * (plan.street() - top) as f32) as i32;
    let at = (x + it.aside, top - it.up + fallen);
    let shown = if before {
        Rect {
            x: 0,
            w: plan.size.0,
            ..sky
        }
    } else {
        sky
    };
    let cut = |from: i32, to: i32| {
        let px = |v: i32| u16::try_from(v.max(0)).unwrap_or(0);
        px(from)..px(to)
    };
    let clip = (cut(shown.x, shown.right()), cut(shown.y, shown.bottom()));
    buf.with_clip(clip, |buf| {
        stamp(buf, &it.body, at);
        stamp(buf, &it.eyes, at);
    });
}
