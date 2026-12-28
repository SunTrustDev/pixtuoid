use std::sync::Arc;
use std::time::Duration;

use pixtuoid_core::SceneState;
use pixtuoid_core::signals::{Project, RunEnd, Signals};
use pixtuoid_core::state::reducer::Reducer;

use super::*;
use crate::anim::Motion;
use crate::demo::Actor;
use crate::display::Office;
use crate::floor::{Conditions, FloorInputs, FloorSession, PetInputs, SteppedFloor, floor_seed};
use crate::layout::{Bounds, FixtureKind, Viewport};
use crate::pack::OfficeArt;
use crate::render_scale::RenderScale;

const TV: Viewport = Viewport::full(160, 90);
/// The bug's project, and another beside it.
const PROJECTS: [&str; 2] = ["Jimboland", "M2Core"];
const BORN: Duration = Duration::from_secs(1_700_000_000);
/// Long enough for everybody to sit down.
const SETTLED: Duration = Duration::from_secs(25);

/// Floor `seed` with `crews` agents in each of [`PROJECTS`], all at their desks.
struct Floor {
    pack: OfficeArt,
    stepped: SteppedFloor,
    now: SystemTime,
}

impl Floor {
    fn new(seed: usize, crews: [usize; 2]) -> Self {
        let mut session = FloorSession::new(Arc::new(crate::pack::test_office()))
            .with_floor_seed(floor_seed(seed));
        let mut scene = SceneState::uniform(session.capacity(TV));
        let mut reducer = Reducer::new()
            .by_project(|cwd| Some(Arc::from(cwd.file_name()?.to_string_lossy().as_ref())));
        let born = SystemTime::UNIX_EPOCH + BORN;
        for (project, crew) in PROJECTS.into_iter().zip(crews) {
            let source = pixtuoid_core::source::omp::SOURCE_NAME;
            let lead = Actor::new(source, project, format!("/work/{project}"));
            let helpers = (1..crew).map(|n| lead.subagent(format!("{project}-{n}")));
            for actor in std::iter::once(lead.clone()).chain(helpers).take(crew) {
                (actor.start(Duration::ZERO)).land(born, &mut reducer, &mut scene);
            }
        }
        let mut stepped = None;
        let mut now = born;
        while now <= born + SETTLED {
            let world = FloorInputs {
                scene: &scene,
                now,
                conditions: Conditions::default(),
                pets: PetInputs::default(),
            };
            stepped = session.step(world, TV);
            now += Duration::from_millis(100);
        }
        Self {
            pack: crate::pack::test_office(),
            stepped: stepped.expect("lays out"),
            now,
        }
    }

    fn ms(&self) -> u64 {
        epoch_ms(self.now)
    }

    fn hold(&mut self, bug: Option<Bug>, runs: Vec<Run>) {
        let project = Project {
            bug,
            ..Project::default()
        };
        self.stepped.frame.signals = Arc::new(Signals {
            projects: [(PROJECTS[0].to_owned(), project)].into(),
            runs,
            ..Signals::default()
        });
    }

    fn drawn(&self, now: SystemTime) -> Vec<(Span, PieceKind)> {
        let view = View {
            frame: &self.stepped.frame,
            office: Office {
                layout: &self.stepped.layout,
                pack: &self.pack,
                theme: &crate::theme::NORMAL,
                scale: RenderScale::from(self.pack.max_density_variant()),
            },
            timing: Motion::Full.timing(now),
        };
        let mut order = Vec::new();
        push(&view, &mut order);
        order
    }

    /// Where its monster is drawn, its shadow and its bar aside.
    fn body(&self) -> Option<Bounds> {
        let drawn = self.drawn(self.now);
        let bodies = drawn.iter().filter(|(s, _)| s.layer == Layer::Creature);
        bodies.map(|(span, _)| span.bounds()).reduce(Bounds::union)
    }

    /// A test one of the bug's agents started `ago` ms before now.
    fn test(&self, ago: u64, ended: Option<(u64, bool)>) -> Run {
        let frame = &self.stepped.frame;
        let own = (frame.agents.iter()).find(|a| sits_in(a, &frame.zones[0]));
        Run {
            id: 1,
            agent: own.expect("a crew").agent_id,
            kind: RunKind::Test,
            started_ms: self.ms() - ago,
            ended: ended.map(|(ago, passed)| RunEnd {
                at_ms: self.ms() - ago,
                passed,
            }),
            label: "cargo test".to_owned(),
        }
    }

    /// Where its monsters' bars are.
    fn bars(&self) -> Vec<Bounds> {
        let units = |px: u16| px.div_ceil(DENSITY);
        let (w, h) = art::BAR_SIZE;
        (self.drawn(self.now).iter())
            .map(|(span, _)| span.bounds())
            .filter(|at| (at.width, at.height) == (units(w), units(h)))
            .collect()
    }

    /// Give the first zone's last pod to a project of its own; who sits there.
    fn split(&mut self) -> pixtuoid_core::AgentId {
        let frame = &mut self.stepped.frame;
        let pod = frame.zones[0].pods.pop().expect("a pod");
        let n = frame.zones.len();
        let zone = Zone {
            project: format!("Split{n}").into(),
            hue: n,
            pods: vec![pod],
        };
        let sitter = (frame.agents.iter()).find(|a| sits_in(a, &zone));
        let sitter = sitter.expect("a taken pod").agent_id;
        frame.zones.push(zone);
        sitter
    }

    fn act(&self) -> Option<Act> {
        bosses(&self.stepped.frame, self.ms())
            .first()
            .map(|b| b.act)
    }
}

fn bug(tries: u32, beaten_ms: Option<u64>) -> Option<Bug> {
    Some(Bug {
        id: 7,
        title: "WalksAMinuteOverAPole timed out".to_owned(),
        tries,
        since_ms: 1,
        beaten_ms,
    })
}

#[test]
fn no_bug_no_monster() {
    let mut floor = Floor::new(0, [5, 2]);
    assert!(floor.drawn(floor.now).is_empty(), "no signal at all");
    floor.hold(None, vec![floor.test(500, None)]);
    assert!(floor.drawn(floor.now).is_empty(), "a project without a bug");
    assert!(!moves(&floor.stepped.frame, floor.now));
    floor.hold(bug(3, None), Vec::new());
    assert!(!floor.drawn(floor.now).is_empty(), "premise: a bug shows");
}

/// On every floor, however full, and at every size.
#[test]
fn it_stands_on_no_desk_and_on_nobody() {
    for seed in 0..4 {
        for crews in [[5, 2], [2, 1], [8, 1], [12, 1]] {
            let mut floor = Floor::new(seed, crews);
            for tries in [3, 6, 12] {
                floor.hold(bug(tries, None), Vec::new());
                let case = format!("floor {seed}, crews {crews:?}, {tries} tries");
                let body = floor.body().unwrap_or_else(|| panic!("{case}: none"));
                let bars = floor.bars();
                assert_eq!(bars.len(), 1, "{case}: {bars:?}");
                let bar = bars[0];
                let SteppedFloor { layout, frame } = &floor.stepped;
                for c in &frame.characters {
                    let at = Bounds {
                        x: c.top_left.x,
                        y: c.top_left.y,
                        width: crate::layout::CHARACTER_SPRITE_W,
                        height: crate::layout::CHARACTER_SPRITE_H,
                    };
                    assert!(
                        c.seat_desk.is_none() || !(body.overlaps(at) || bar.overlaps(at)),
                        "{case}: {body:?} and {bar:?} on somebody at {at:?}"
                    );
                }
                let feet = Bounds {
                    y: body.bottom() - 2,
                    height: 2,
                    ..body
                };
                for f in layout.fixtures() {
                    let FixtureKind::Desk(i) = f.kind else {
                        continue;
                    };
                    let held = (frame.agents.iter()).any(|a| a.desk.is_some_and(|d| d.index == i));
                    let top = Bounds {
                        height: crate::layout::DESK_SURFACE_ROWS,
                        ..f.visual
                    };
                    assert!(!feet.overlaps(f.visual), "{case}: {body:?} on desk {i:?}");
                    assert!(
                        !held || !(body.overlaps(top) || bar.overlaps(top)),
                        "{case}: {body:?} and {bar:?} over desk {i:?}"
                    );
                }
            }
        }
    }
}

/// It keeps its place while it lives, whatever it goes through there.
#[test]
fn it_grows_where_it_stands() {
    let mut floor = Floor::new(0, [5, 2]);
    let foot = |floor: &Floor| {
        let b = floor.body().expect("a monster");
        (b.x + b.width / 2, b.bottom())
    };
    floor.hold(bug(3, None), Vec::new());
    let first = foot(&floor);
    for tries in [6, 12] {
        floor.hold(bug(tries, None), Vec::new());
        assert_eq!(foot(&floor), first, "{tries} tries");
    }
}

#[test]
fn it_dies_by_itself() {
    let mut floor = Floor::new(0, [5, 2]);
    let ago = |floor: &Floor, ms: u64| bug(12, Some(floor.ms() - ms));
    floor.hold(ago(&floor, 100), Vec::new());
    assert_eq!(floor.act(), Some(Act::Falls { ms: 100 }));
    assert!(moves(&floor.stepped.frame, floor.now));
    // Whoever first looks later finds the stone alone.
    floor.hold(ago(&floor, DEFEAT_MS + 1), Vec::new());
    assert_eq!(floor.act(), Some(Act::Buried));
    assert!(!moves(&floor.stepped.frame, floor.now));
    let drawn = floor.drawn(floor.now).len();
    assert_eq!(drawn, 2, "a stone and its shadow");
    floor.hold(ago(&floor, DEFEAT_MS + GRAVE_MS), Vec::new());
    assert!(floor.drawn(floor.now).is_empty());
}

#[test]
fn it_moves_off_the_beat_only_in_a_fight() {
    let mut floor = Floor::new(0, [5, 2]);
    let moving = |floor: &Floor| moves(&floor.stepped.frame, floor.now);
    floor.hold(bug(3, None), Vec::new());
    assert!(!moving(&floor), "at rest");
    floor.hold(bug(3, None), vec![floor.test(BLOW_EVERY_MS + 1, None)]);
    assert!(moving(&floor), "struck");
    let between = 2 * BLOW_EVERY_MS - 1;
    floor.hold(bug(3, None), vec![floor.test(between, None)]);
    assert!(!moving(&floor), "between two blows");
    let failed = Some((HEAL_MS + 1, false));
    floor.hold(bug(3, None), vec![floor.test(60_000, failed)]);
    assert!(!moving(&floor), "healed");
}

/// A blow takes health, a failed test gives it back with a laugh, and another
/// project's test is none of its business.
#[test]
fn a_test_wounds_it_and_a_failed_one_heals_it() {
    let mut floor = Floor::new(0, [5, 2]);
    floor.hold(bug(3, None), vec![floor.test(3 * BLOW_EVERY_MS, None)]);
    let Some(Act::Fights { health, .. }) = floor.act() else {
        panic!("{:?}", floor.act());
    };
    assert_eq!(health, FULL_HEALTH - 3 * BLOW);
    let failed = Some((10, false));
    floor.hold(bug(3, None), vec![floor.test(5_000, failed)]);
    assert!(matches!(floor.act(), Some(Act::Heals { gloats: true, .. })));

    let id = floor.split();
    let mut run = floor.test(3 * BLOW_EVERY_MS, None);
    run.agent = id;
    floor.hold(bug(3, None), vec![run]);
    assert_eq!(floor.act(), Some(Act::Stands));
}

/// Every zone of `floor` with a bug.
fn infested(floor: &mut Floor) {
    let zones = floor.stepped.frame.zones.iter();
    let bugs = zones.map(|zone| {
        let bug = bug(3, None);
        (
            zone.project.to_string(),
            Project {
                bug,
                ..Project::default()
            },
        )
    });
    floor.stepped.frame.signals = Arc::new(Signals {
        projects: bugs.collect(),
        ..Signals::default()
    });
}

#[test]
fn two_monsters_at_most() {
    let mut floor = Floor::new(0, [12, 1]);
    floor.split();
    floor.split();
    infested(&mut floor);
    assert_eq!(floor.stepped.frame.zones.len(), 3, "premise");
    assert_eq!(bosses(&floor.stepped.frame, floor.ms()).len(), MOST);
}

#[test]
fn two_monsters_stand_apart() {
    let mut floor = Floor::new(0, [8, 1]);
    floor.split();
    infested(&mut floor);
    let bars = floor.bars();
    let [one, other] = bars.as_slice() else {
        panic!("{} bars", bars.len());
    };
    assert!(!one.overlaps(*other), "{one:?} on {other:?}");
}

/// Printed by `--ignored --nocapture`: what a frame of it costs.
#[test]
#[ignore = "a measurement"]
fn cost_of_a_frame() {
    let mut floor = Floor::new(0, [12, 1]);
    floor.hold(bug(12, Some(floor.ms() - BURSTS_AT - 100)), Vec::new());
    let first = std::time::Instant::now();
    floor.drawn(floor.now);
    let first = first.elapsed();
    const FRAMES: u32 = 1_000;
    let rest = std::time::Instant::now();
    for _ in 0..FRAMES {
        std::hint::black_box(floor.drawn(floor.now));
    }
    eprintln!("first {first:?}, then {:?} each", rest.elapsed() / FRAMES);
}
