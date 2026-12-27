use std::time::{Duration, SystemTime};

use pixtuoid_core::signals::{AgentSignals, Bug, Project, Signals, Wait, WaitKind};
use pixtuoid_core::state::{ActivityState, FloorDesk, MAX_FLOORS};

use super::ink::Rect;
use super::*;
use crate::character::test_support::make_slot_cwd;
use crate::theme::NORMAL;

const PX: (u16, u16) = (640, 360);

fn building() -> Building {
    Building::new(Arc::new(crate::pack::test_office()))
}

fn noon() -> SystemTime {
    crate::localclock::at_hour(12)
}

/// A company of `rooms`: each a floor, a project and its agents.
fn company(rooms: &[(usize, &str, usize)]) -> SceneState {
    let mut scene = SceneState::uniform(32);
    let mut taken = [0; MAX_FLOORS];
    for &(floor, project, agents) in rooms {
        for n in 0..agents {
            let cwd = format!("/work/{project}");
            let mut slot = make_slot_cwd(&format!("/{floor}/{project}/{n}.jsonl"), &cwd, false);
            slot.project = Some(project.into());
            slot.desk = Some(FloorDesk::new(floor, taken[floor]));
            taken[floor] += 1;
            scene.agents.insert(slot.agent_id, slot);
        }
    }
    scene
}

fn plan_of(scene: &SceneState, px: (u16, u16)) -> Plan {
    Plan::of(scene, &mut Seating::default(), &mut 0, px)
}

fn within(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x
        && inner.right() <= outer.right()
        && inner.y >= outer.y
        && inner.bottom() <= outer.bottom()
}

/// From one agent to ten floors past full, everybody has a desk inside their
/// room or is one of its `+N`, no two desks meet, and no room leaves its
/// storey, which keeps to the picture.
#[test]
fn every_agent_sits_in_their_room_or_is_counted_in_it() {
    let tower = |each: usize| -> Vec<(usize, &str, usize)> {
        (0..MAX_FLOORS)
            .flat_map(|floor| {
                [
                    (floor, "Jimboland", each),
                    (floor, "Daniel Dreamstead", each),
                ]
            })
            .collect()
    };
    let crowded = [(2, "a", 9), (2, "b", 1), (2, "c", 12), (2, "d", 4)];
    let companies = [vec![(0, "a", 1)], tower(3), tower(14), crowded.to_vec()];
    let mut counted = 0;
    for rooms in companies {
        let scene = company(&rooms);
        for px in [PX, (480, 270)] {
            let plan = plan_of(&scene, px);
            let picture = Rect::new(0, 0, i32::from(px.0), i32::from(px.1));
            let mut seen = std::collections::BTreeSet::new();
            for storey in &plan.storeys {
                assert!(within(storey.at, picture), "{px:?}: {storey:?}");
                for room in &storey.rooms {
                    assert!(within(room.at, storey.at), "{px:?}: {room:?}");
                    let mut free = room.at.x;
                    for (id, x) in room.sitters() {
                        assert!(x >= free, "{px:?}: a desk over its neighbour, {room:?}");
                        free = x + plan.fit.stature.step();
                        assert!(free <= room.at.right(), "{px:?}: a desk in the wall");
                        assert_eq!(scene.agents[&id].desk.map(|d| d.floor), Some(storey.floor));
                    }
                    for id in room.everyone() {
                        assert!(seen.insert(id), "{id:?} is twice in the building");
                        assert_eq!(scene.agents[&id].project, room.project);
                    }
                    counted += room.more.len();
                }
            }
            assert_eq!(seen.len(), scene.agents.len(), "{px:?}: {rooms:?}");
        }
    }
    assert!(counted > 0, "premise: a company too large to draw whole");
}

/// The names of a full tower's rooms keep cells enough to read.
#[test]
fn a_full_towers_rooms_keep_their_names() {
    let rooms: Vec<_> = (0..MAX_FLOORS)
        .flat_map(|floor| [(floor, "Jimboland", 3), (floor, "M2Core", 3)])
        .collect();
    let plan = plan_of(&company(&rooms), PX);
    for room in plan.storeys.iter().flat_map(|storey| &storey.rooms) {
        assert_eq!(Some(room.name.as_str()), room.project.as_deref());
        assert!(room.more.is_empty(), "{room:?}");
        assert!(room.at.h >= ink::LINE_H, "{room:?}");
    }
}

/// A floor too crowded to show whole hangs its names over its people where it
/// is tall enough, rather than give the names the desks' room.
#[test]
fn a_crowded_floor_shows_most_of_its_people() {
    let scene = company(&[(0, "Jimboland", 14), (0, "M2Core", 11), (0, "OStats", 4)]);
    let plan = plan_of(&scene, PX);
    let rooms = &plan.storeys[0].rooms;
    let shown: usize = rooms.iter().map(|room| room.sitters().count()).sum();
    assert!(shown * 2 > scene.agents.len(), "{shown} shown");
}

/// Somebody leaving moves nobody, and a newcomer takes the desk left.
#[test]
fn an_agent_keeps_its_place_as_others_come_and_go() {
    let mut scene = company(&[(0, "a", 4), (0, "b", 2)]);
    let (mut seating, mut span) = (Seating::default(), 0);
    let mut places = |scene: &SceneState| -> BTreeMap<AgentId, i32> {
        let plan = Plan::of(scene, &mut seating, &mut span, PX);
        (plan.storeys[0].rooms.iter())
            .flat_map(|room| room.sitters().collect::<Vec<_>>())
            .collect()
    };
    let before = places(&scene);
    let first = (scene.agents.values())
        .find(|a| a.desk == Some(FloorDesk::new(0, 0)))
        .map(|a| a.agent_id)
        .expect("somebody at the first desk");
    if let Some(slot) = scene.agents.get_mut(&first) {
        slot.exiting_at = Some(noon());
    }
    let mut after = before.clone();
    let left = after.remove(&first).expect("it sat");
    assert_eq!(places(&scene), after);

    let mut new = make_slot_cwd("/new.jsonl", "/work/a", false);
    new.project = Some("a".into());
    new.desk = Some(FloorDesk::new(0, 9));
    after.insert(new.agent_id, left);
    scene.agents.insert(new.agent_id, new);
    assert_eq!(places(&scene), after);
}

#[test]
fn steering_skips_empty_floors_and_stops_at_the_ends() {
    let mut scene = company(&[(1, "a", 1), (4, "b", 2), (7, "c", 1)]);
    for slot in scene.agents.values_mut() {
        if slot.desk.is_some_and(|desk| desk.floor == 7) {
            slot.exiting_at = Some(noon());
        }
    }
    let mut building = building();
    building.select(1);
    assert!(!building.steer(false, &scene));
    assert_eq!(building.selected(), 1);
    assert!(building.steer(true, &scene));
    assert_eq!(building.selected(), 4);
    assert!(!building.steer(true, &scene), "floor 7 is on its way out");
    assert_eq!(building.selected(), 4);
    assert!(!building.steer(true, &SceneState::uniform(8)));
}

/// A storey emptied under the selection hands it to the nearest one shown.
#[test]
fn the_selection_never_stays_on_a_storey_not_drawn() {
    let mut building = building();
    building.select(6);
    building.draw(&company(&[(1, "a", 1), (5, "b", 1)]), &NORMAL, noon(), PX);
    assert_eq!(building.selected(), 5);
}

/// Selecting a storey changes pixels only at its own rows, give or take its
/// frame, and in the elevator's shaft: where the picture shows it is where
/// `floor_at` finds it.
#[test]
fn a_pixel_is_found_on_the_storey_drawn_there() {
    let scene = company(&[(0, "a", 3), (2, "b", 3), (3, "c", 3)]);
    let mut building = building();
    assert_eq!(building.floor_at(320, 200), None, "nothing drawn yet");
    let bright = |picture: &RgbBuffer, y: u16| {
        let white = crate::composite::WHITE;
        (0..PX.0).filter(|&x| picture.get(x, y) == white).count() > usize::from(PX.0) / 3
    };
    let mut found = std::collections::BTreeSet::new();
    for floor in [0, 2, 3] {
        building.select(floor);
        let picture = building.draw(&scene, &NORMAL, noon(), PX).clone();
        let framed: Vec<u16> = (0..PX.1).filter(|&y| bright(&picture, y)).collect();
        let (Some(&top), Some(&foot)) = (framed.first(), framed.last()) else {
            panic!("storey {floor} has no frame");
        };
        for y in top + 3..foot - 3 {
            assert_eq!(building.floor_at(PX.0 / 2, y), Some(floor), "row {y}");
        }
        found.insert(floor);
    }
    assert_eq!(building.floor_at(0, 200), None, "beside the tower");
    assert_eq!(building.floor_at(PX.0 / 2, 0), None, "over it");
    assert_eq!(building.floor_at(PX.0 / 2, PX.1 - 1), None, "under it");
}

/// Nobody in, and pictures of any size: it draws.
#[test]
fn an_empty_company_draws_at_any_size() {
    let mut building = building();
    for px in [PX, (1, 1), (100, 60), (333, 91), (1280, 720)] {
        let picture = building.draw(&SceneState::uniform(8), &NORMAL, noon(), px);
        assert_eq!((picture.width(), picture.height()), px);
    }
    let crowd = company(&[(0, "a", 30), (9, "b", 2)]);
    for px in [(1, 1), (100, 60), (333, 91)] {
        building.draw(&crowd, &NORMAL, noon(), px);
    }
}

/// Whoever waits for the user lights their room, by their slot's state or by
/// their signal, at a desk or among the `+N`; one waiting for a job doesn't.
const EPOCH_S: u64 = 1_800_000_000;
const MINUTE_MS: u64 = 60_000;

/// `scene` with `signals` of its agents.
fn told(scene: &SceneState, signals: &[(AgentId, AgentSignals)]) -> SceneState {
    let mut scene = scene.clone();
    scene.signals = Arc::new(Signals {
        agents: signals.iter().cloned().collect(),
        ..Signals::default()
    });
    scene
}

fn waits(kind: WaitKind) -> AgentSignals {
    AgentSignals {
        wait: Some(Wait {
            kind,
            since_ms: EPOCH_S * 1_000 - MINUTE_MS,
            idle: false,
        }),
        ..AgentSignals::default()
    }
}

fn done(minutes: u64) -> AgentSignals {
    AgentSignals {
        done_ms: Some(EPOCH_S * 1_000 - minutes * MINUTE_MS),
        ..AgentSignals::default()
    }
}

/// Two sessions of one project and one of another share a floor: the light over
/// one that waits for the user leaves the others' desks as they were.
#[test]
fn a_call_lights_the_callers_desk_and_nobody_elses() {
    let quiet = company(&[(0, "a", 2), (0, "b", 1)]);
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(EPOCH_S);
    let plan = plan_of(&quiet, PX);
    let desks: Vec<(AgentId, Rect)> = (plan.storeys[0].rooms.iter())
        .flat_map(|room| (room.sitters()).map(|(id, x)| (id, room.bay(x, plan.fit))))
        .collect();
    assert_eq!(desks.len(), 3);
    let lit = |signals: AgentSignals| -> Vec<bool> {
        let mut building = building();
        let was = building.draw(&quiet, &NORMAL, at, PX).clone();
        let is = building.draw(&told(&quiet, &[(desks[1].0, signals)]), &NORMAL, at, PX);
        (desks.iter())
            .map(|(_, bay)| {
                let columns =
                    (bay.x..bay.right()).flat_map(|x| (bay.y..bay.bottom()).map(move |y| (x, y)));
                let differ = columns.filter(|&(x, y)| {
                    let (x, y) = (u16::try_from(x).unwrap_or(0), u16::try_from(y).unwrap_or(0));
                    was.get(x, y) != is.get(x, y)
                });
                differ.count() > 0
            })
            .collect()
    };
    let only_it = vec![false, true, false];
    assert_eq!(lit(waits(WaitKind::User)), only_it);
    assert_eq!(lit(done(30)), only_it);
    assert_eq!(lit(done(1)), vec![false; 3], "the user is still reading");
}

#[test]
fn a_question_goes_before_the_longest_done() {
    let scene = company(&[(0, "a", 3), (1, "b", 1)]);
    let ids: Vec<AgentId> = scene.agents.keys().copied().collect();
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(EPOCH_S);
    let first = |signals: &[(AgentId, AgentSignals)]| first_in_line(&told(&scene, signals), at);
    assert_eq!(first(&[(ids[0], waits(WaitKind::Job))]), None);
    let sat = [(ids[0], done(5)), (ids[1], done(90))];
    assert_eq!(first(&sat), Some(ids[1]));
    let asked = [
        sat[0].clone(),
        sat[1].clone(),
        (ids[2], waits(WaitKind::User)),
    ];
    assert_eq!(first(&asked), Some(ids[2]));
    let mut slot_asks = told(&scene, &sat);
    if let Some(slot) = slot_asks.agents.get_mut(&ids[3]) {
        slot.state = ActivityState::RequiresAction { reason: None };
    }
    assert_eq!(first_in_line(&slot_asks, at), Some(ids[3]));
}

/// The sky painted a piece a frame ends as the one painted at once.
#[test]
fn a_sky_painted_over_frames_is_the_one_painted_whole() {
    /// More frames than a painting has pieces.
    const FRAMES: usize = 60;
    let scene = company(&[(0, "a", 2)]);
    let mut paced = building();
    let was = paced.draw(&scene, &NORMAL, noon(), PX).clone();
    let later = noon() + Duration::from_secs(30);
    for _ in 0..FRAMES {
        paced.draw(&scene, &NORMAL, later, PX);
    }
    let mut whole = building();
    let whole = whole.draw(&scene, &NORMAL, later, PX).as_slice();
    assert!(was.as_slice() != whole, "premise: the sky moves");
    assert!(paced.picture.as_slice() == whole);
}

/// A bug's monster hangs in the sky beside its project's storey whatever its
/// size and the tower's width, reaches over the wall no further than its claw,
/// and is gone once beaten and fallen.
#[test]
fn a_bug_hangs_on_the_wall_beside_its_project_until_it_is_beaten() {
    let now = noon();
    let ms = crate::anim::epoch_ms(now);
    let mut building = building();
    for crew in [3, 11] {
        let mut scene = company(&[(0, "a", crew), (1, "b", 1), (2, "c", 1)]);
        let bare = building.draw(&scene, &NORMAL, now, PX).clone();
        let plan = building.plan.clone().expect("drawn");
        let storey = plan.storey(1).expect("b's storey").at;
        let mut with = |tries, beaten_ms| {
            let bug = Bug {
                id: 1,
                title: String::new(),
                tries,
                since_ms: 0,
                beaten_ms,
            };
            let project = Project {
                bug: Some(bug),
                ..Project::default()
            };
            scene.signals = Arc::new(Signals {
                projects: [("b".to_owned(), project)].into(),
                ..Signals::default()
            });
            let picture = building.draw(&scene, &NORMAL, now, PX);
            (0..PX.1)
                .flat_map(|y| (0..PX.0).map(move |x| (x, y)))
                .filter(|&(x, y)| picture.get(x, y) != bare.get(x, y))
                .map(|(x, y)| (i32::from(x), i32::from(y)))
                .collect::<Vec<_>>()
        };
        for tries in [3, 7, 14] {
            let monster = with(tries, None);
            assert!(
                (monster.iter()).any(|&(x, y)| x < storey.x && storey.holds(storey.x, y)),
                "{crew} at work, {tries} tries: nothing beside the storey"
            );
            let reach = monster.iter().map(|&(x, _)| x).max();
            assert!(
                reach.is_some_and(|x| x < storey.x + 8),
                "{crew} at work, {tries} tries: over the wall to {reach:?}"
            );
        }
        assert!(with(14, Some(ms - 60_000)).is_empty(), "it has fallen");
    }
}
