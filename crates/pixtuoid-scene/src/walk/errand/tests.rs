use super::*;
use crate::anim::{Motion, PAINT_FRAME, frames_in};
use crate::character::test_support::make_slot;
use crate::floor::{Conditions, FloorInputs, FloorSession, PetInputs};
use crate::layout::{Viewport, WALKING_Y_OFF};
use crate::physics::{OCTILE_STRAIGHT_COST, SPEED_MULT_MAX, V_CRUISE_SNAPBACK};
use crate::pose::Pose;
use crate::sim::SimFrame;
use pixtuoid_core::state::{FloorDesk, SceneState};
use std::sync::Arc;

/// A TV's office.
const TV: (u16, u16) = (160, 90);

fn id(name: &str) -> AgentId {
    AgentId::from_transcript_path(&format!("/errand/{name}.jsonl"))
}

fn t0() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

/// The furthest a figure's sprite moves between two paints: the fastest
/// walker's ground, the breath, and a pixel of rounding.
fn longest_step() -> i32 {
    let octile = V_CRUISE_SNAPBACK * SPEED_MULT_MAX * PAINT_FRAME.as_millis() as f32;
    (octile / OCTILE_STRAIGHT_COST as f32).ceil() as i32 + 2
}

/// A lead and its helpers at work on one floor, stepped a paint at a time;
/// every paint checks that nobody jumps.
struct Room {
    scene: SceneState,
    session: FloorSession,
    size: (u16, u16),
    motion: Motion,
    now: SystemTime,
    layout: Option<Arc<SceneLayout>>,
    drawn: HashMap<AgentId, Point>,
    talks: u64,
}

impl Room {
    fn new(helpers: &[&str], state: ActivityState) -> Self {
        Self::sized(TV, helpers, state)
    }

    fn sized(size: (u16, u16), helpers: &[&str], state: ActivityState) -> Self {
        let mut scene = SceneState::uniform(16);
        let long_ago = t0() - Duration::from_secs(600);
        for (desk, name) in ["lead"].iter().chain(helpers).enumerate() {
            let slot = AgentSlot {
                desk: Some(FloorDesk::new(0, desk)),
                parent_id: (desk > 0).then(|| id("lead")),
                created_at: long_ago,
                arrived_at: Some(long_ago),
                state_started_at: long_ago,
                last_event_at: long_ago,
                ..make_slot(id(name), state.clone())
            };
            scene.agents.insert(slot.agent_id, slot);
        }
        let mut room = Self {
            scene,
            session: FloorSession::new(Arc::new(crate::pack::test_office())),
            size,
            motion: Motion::Full,
            now: t0(),
            layout: None,
            drawn: HashMap::new(),
            talks: 0,
        };
        room.run(1);
        room
    }

    fn slot(&mut self, name: &str) -> &mut AgentSlot {
        self.scene.agents.get_mut(&id(name)).expect("in the room")
    }

    fn write(&mut self, from: &str, to: &str, text: &str) {
        self.talks += 1;
        let talk = Talk {
            id: self.talks,
            from: id(from),
            to: id(to),
            at_ms: epoch_ms(self.now),
            text: text.to_owned(),
        };
        Arc::make_mut(&mut self.scene.signals).talks.push(talk);
    }

    fn paint(&mut self) -> SimFrame {
        let stepped = self
            .session
            .step(
                FloorInputs {
                    scene: &self.scene,
                    now: self.now,
                    conditions: Conditions::default().with_motion(self.motion),
                    pets: PetInputs::default(),
                },
                Viewport::full(self.size.0, self.size.1),
            )
            .expect("lays out");
        self.now += PAINT_FRAME;
        self.layout = Some(stepped.layout);
        let frame = stepped.frame;
        let drawn: HashMap<AgentId, Point> = (frame.characters.iter())
            .map(|c| (frame.agents[c.agent_idx].agent_id, c.top_left))
            .collect();
        for (who, at) in &drawn {
            let Some(was) = self.drawn.get(who) else {
                continue;
            };
            let step = (at.x.abs_diff(was.x)).max(at.y.abs_diff(was.y));
            assert!(
                i32::from(step) <= longest_step() || self.motion == Motion::Still,
                "{who:?} jumped {step} px, from {was:?} to {at:?}"
            );
        }
        self.drawn = drawn;
        frame
    }

    /// Paint for `secs`, and the last frame.
    fn run(&mut self, secs: u64) -> SimFrame {
        let paints = frames_in(Duration::from_secs(secs)).max(1);
        (0..paints).map(|_| self.paint()).last().expect("a paint")
    }

    /// Paint until `met`, for `secs` at most.
    fn until(&mut self, secs: u64, met: impl Fn(&SimFrame) -> bool) -> Option<SimFrame> {
        (0..frames_in(Duration::from_secs(secs)))
            .map(|_| self.paint())
            .find(met)
    }

    fn layout(&self) -> &SceneLayout {
        self.layout.as_ref().expect("painted")
    }

    fn seat_of(&self, name: &str) -> Point {
        let desk = (self.layout())
            .home_desk_of(&self.scene.agents[&id(name)])
            .expect("a desk");
        desk_walk_anchor_facing(desk.at, desk.facing, self.layout().inner)
    }

    fn feet(&self, name: &str) -> Point {
        let at = self.drawn[&id(name)];
        Point {
            x: at.x + CHARACTER_SPRITE_W / 2,
            y: at.y + WALKING_Y_OFF,
        }
    }
}

fn pose(frame: &SimFrame, name: &str) -> Pose {
    frame.poses[&id(name)].expect("drawn")
}

fn stands(name: &'static str) -> impl Fn(&SimFrame) -> bool {
    move |frame| matches!(pose(frame, name), Pose::AimlessAt { .. })
}

fn types(name: &'static str) -> impl Fn(&SimFrame) -> bool {
    move |frame| pose(frame, name) == Pose::SeatedTyping
}

fn meets(frame: &SimFrame, name: &str) -> Option<WaypointKind> {
    match pose(frame, name) {
        Pose::AtWaypoint { kind, .. } => Some(kind),
        _ => None,
    }
}

fn said(frame: &SimFrame) -> Vec<(AgentId, String)> {
    (frame.chitchat_bubbles.iter())
        .map(|b| (b.speaker, b.text.lines().collect::<Vec<_>>().join(" ")))
        .collect()
}

fn working() -> ActivityState {
    ActivityState::Running { item: None }
}

#[test]
fn a_working_lead_walks_to_its_helper_says_it_and_types_again() {
    let mut room = Room::new(&["a", "b"], working());
    room.write("lead", "b", "Ship it.");
    let walking = |f: &SimFrame| matches!(pose(f, "lead"), Pose::Walking { .. });
    let set_off = room.until(5, walking).expect("it gets up");
    assert!(said(&set_off).is_empty(), "it speaks once there");

    let there = room.until(15, stands("lead")).expect("it stands there");
    assert_eq!(said(&there), [(id("lead"), "Ship it.".to_owned())]);
    let (feet, host) = (room.feet("lead"), room.seat_of("b"));
    assert!(
        feet.x.abs_diff(host.x) > CHARACTER_SPRITE_W
            && feet.x.abs_diff(host.x) <= *BESIDE_DX.end()
            && feet.y.abs_diff(host.y) <= BESIDE_DY.unsigned_abs() + 1,
        "beside its helper, not on it: {feet:?} by {host:?}"
    );
    assert_eq!(pose(&there, "b"), Pose::SeatedTyping, "its helper works on");

    let arrived = room.now;
    let left = room.until(10, walking).expect("it walks back");
    let stayed = elapsed_ms(room.now, arrived);
    assert!(
        stayed.abs_diff(VISIT_STAY_MS) < 200,
        "it stayed {stayed} ms"
    );
    assert!(said(&left).is_empty());
    room.until(15, types("lead")).expect("it types again");
    let home = room.feet("lead");
    assert_eq!(home.x, room.seat_of("lead").x, "in its own chair");
}

#[test]
fn a_helper_walks_to_its_lead_and_not_to_another_helper() {
    let mut room = Room::new(&["a", "b"], working());
    room.write("a", "b", "psst");
    room.write("b", "lead", "Done.");
    let there = room.until(15, stands("b")).expect("it stands there");
    assert_eq!(said(&there), [(id("b"), "Done.".to_owned())]);
    assert_eq!(pose(&there, "a"), Pose::SeatedTyping);
    assert!(room.feet("b").x.abs_diff(room.seat_of("lead").x) <= *BESIDE_DX.end());
}

/// An idle lead may be anywhere when it writes, and its helper about to wander
/// off: it walks from where it stands, and who it speaks to stays.
#[test]
fn idle_people_walk_over_too_and_the_host_waits() {
    for warm in [1, 7, 13, 19, 25] {
        let mut room = Room::new(&["a"], ActivityState::Idle);
        // Longer, and they would sit on a sofa.
        for name in ["lead", "a"] {
            room.slot(name).state_started_at = t0();
        }
        room.run(warm);
        room.write("lead", "a", "Look at this.");
        let Some(there) = room.until(TALK_FRESH_MS / 1_000, stands("lead")) else {
            continue;
        };
        if said(&there).is_empty() {
            continue;
        }
        for _ in 0..frames_in(Duration::from_secs(5)) {
            let frame = room.paint();
            assert_eq!(pose(&frame, "a"), Pose::SeatedIdle, "warm {warm}");
        }
        return;
    }
    panic!("no idle lead ever walked over");
}

#[test]
fn of_two_talks_in_a_row_the_newest_is_walked_and_the_next_waits_a_minute() {
    let mut room = Room::new(&["a", "b"], working());
    room.write("lead", "a", "First.");
    room.write("lead", "b", "Second.");
    let there = room.until(15, stands("lead")).expect("it stands there");
    assert_eq!(said(&there), [(id("lead"), "Second.".to_owned())]);

    room.write("lead", "a", "Third.");
    room.until(20, types("lead")).expect("home");
    let home = room.now;
    assert!(
        room.until(REST_MS / 1_000 - 5, |f| !types("lead")(f))
            .is_none(),
        "nobody crosses the floor twice in a minute"
    );
    room.write("lead", "a", "Fourth.");
    let again = room.until(25, stands("lead")).expect("it goes again");
    assert_eq!(said(&again), [(id("lead"), "Fourth.".to_owned())]);
    assert!(elapsed_ms(room.now, home) >= REST_MS);
}

#[test]
fn a_talk_with_another_floor_moves_nobody() {
    let mut room = Room::new(&["a"], working());
    room.slot("a").desk = Some(FloorDesk::new(1, 0));
    room.run(1);
    room.write("lead", "a", "Upstairs?");
    room.write("lead", "gone", "Anyone?");
    assert!(room.until(20, |f| !types("lead")(f)).is_none());
}

#[test]
fn reduced_motion_starts_no_errand_and_ends_one_under_way() {
    let mut room = Room::new(&["a"], working());
    room.motion = Motion::Still;
    room.write("lead", "a", "Hello?");
    assert!(room.until(10, |f| !types("lead")(f)).is_none());

    let mut room = Room::new(&["a"], working());
    room.write("lead", "a", "Hello.");
    room.until(15, stands("lead")).expect("it stands there");
    room.motion = Motion::Still;
    assert_eq!(pose(&room.paint(), "lead"), Pose::SeatedTyping);
}

/// At every stage of an errand, whatever ends it early walks its agent on from
/// where it is: [`Room::paint`] fails on a jump.
#[test]
fn an_errand_cut_short_never_jumps() {
    // Going, about to arrive, standing, and on the way back.
    for paints in [75, 90, 110, 130, 200, 300, 360, 390] {
        for cut in 0..4 {
            let mut room = Room::new(&["a", "b", "c", "d"], working());
            room.write("lead", "d", "One thing.");
            for _ in 0..paints {
                room.paint();
            }
            let now = room.now;
            let lead = room.slot("lead");
            match cut {
                0 => {
                    lead.state = ActivityState::RequiresAction { reason: None };
                    lead.state_started_at = now;
                }
                1 => lead.exiting_at = Some(now),
                2 => {
                    let wait = pixtuoid_core::signals::AgentSignals {
                        wait: Some(pixtuoid_core::signals::Wait {
                            kind: WaitKind::User,
                            since_ms: epoch_ms(now),
                            idle: false,
                        }),
                        ..Default::default()
                    };
                    let signals = Arc::make_mut(&mut room.scene.signals);
                    signals.agents.insert(id("lead"), wait);
                }
                _ => room.slot("d").exiting_at = Some(now),
            }
            let frame = room.run(1);
            assert!(
                said(&frame).is_empty(),
                "{paints}/{cut}: it says nothing more"
            );
            let frame = room.run(8);
            match cut {
                1 => assert!(frame.poses[&id("lead")].is_none(), "{paints}: it left"),
                // To the door, home first where it was on its way.
                0 | 2 => assert!(
                    !matches!(pose(&frame, "lead"), Pose::AtWaypoint { .. }),
                    "{paints}"
                ),
                _ => assert_eq!(pose(&frame, "lead"), Pose::SeatedTyping, "{paints}/{cut}"),
            }
        }
    }
}

#[test]
fn a_pointer_takes_an_agent_off_its_errand() {
    let mut room = Room::new(&["a"], working());
    room.write("lead", "a", "Hello.");
    room.until(15, stands("lead")).expect("it stands there");
    let at = room.feet("lead");
    let grip = &mut room.session.floor_mut();
    grip.grip(&crate::interact::Gesture::Lift {
        figure: crate::interact::Figure::Agent(id("lead")),
        at,
    });
    let frame = room.paint();
    assert_eq!(pose(&frame, "lead"), Pose::Held { at });
    assert!(said(&frame).is_empty());
    (room.session.floor_mut()).grip(&crate::interact::Gesture::Drop(at));
    room.until(10, types("lead")).expect("home");
}

/// From every desk to every other, in offices of every shape: nobody jumps, and
/// nobody stands on anybody.
#[test]
fn every_visit_is_walked_and_stands_clear() {
    let helpers = ["a", "b", "c", "d", "e", "f"];
    let mut visits = 0;
    for size in [TV, (160, 96), (120, 96), (200, 120)] {
        for host in helpers {
            let mut room = Room::sized(size, &helpers, working());
            if room.layout().home_desks.len() <= helpers.len() {
                continue;
            }
            room.write("lead", host, "Over here.");
            if room.until(15, stands("lead")).is_none() {
                continue;
            }
            visits += 1;
            let lead = room.feet("lead");
            for other in helpers {
                let at = room.feet(other);
                assert!(
                    lead.x.abs_diff(at.x) >= CHARACTER_SPRITE_W
                        || lead.y.abs_diff(at.y) >= CHARACTER_SPRITE_H - 1,
                    "{size:?}: by {host} at {lead:?} it stands on {other} at {at:?}"
                );
            }
            room.until(25, types("lead")).expect("home");
        }
    }
    assert!(visits >= 20, "most desks take a visitor: {visits}");
}

fn all_meet(names: &'static [&'static str]) -> impl Fn(&SimFrame) -> bool {
    move |frame| names.iter().all(|name| meets(frame, name).is_some())
}

#[test]
fn a_broadcast_becomes_a_meeting_and_ends_after_the_last_word() {
    let mut room = Room::new(&["a", "b", "c", "d"], working());
    for to in ["a", "b", "c"] {
        room.write("lead", to, "Freeze main.");
    }
    let last = room.now;
    let met = room
        .until(20, all_meet(&["lead", "a", "b", "c"]))
        .expect("they meet");
    assert_eq!(meets(&met, "lead"), Some(WaypointKind::MeetingChair));
    assert_eq!(said(&met), [(id("lead"), "Freeze main.".to_owned())]);
    assert_eq!(pose(&met, "d"), Pose::SeatedTyping, "it wasn't written to");

    let anybody_up = |f: &SimFrame| {
        ["lead", "a", "b", "c"]
            .iter()
            .any(|n| meets(f, n).is_none())
    };
    room.until(60, anybody_up).expect("it ends");
    let lasted = elapsed_ms(room.now, last);
    assert!(lasted.abs_diff(MEETING_QUIET_MS) < 200, "{lasted} ms");
    room.until(20, |f| ["lead", "a", "b", "c"].iter().all(|&n| types(n)(f)))
        .expect("back at work");
    assert!(
        room.until(60, |f| !types("lead")(f)).is_none(),
        "one broadcast, one meeting"
    );
}

/// The words over the table are the newest, over whoever wrote them, and a
/// group that never stops talking still goes back to work.
#[test]
fn a_meeting_follows_the_talk_and_ends_at_two_minutes() {
    let mut room = Room::new(&["a", "b", "c"], working());
    for to in ["a", "b", "c"] {
        room.write("lead", to, "Plans?");
    }
    let everybody = all_meet(&["lead", "a", "b", "c"]);
    room.until(20, &everybody).expect("they meet");
    let mut met_for = 0;
    while met_for < 200 {
        room.write("b", "lead", "Mine is ready.");
        let frame = room.run(5);
        if !everybody(&frame) {
            break;
        }
        assert_eq!(said(&frame), [(id("b"), "Mine is ready.".to_owned())]);
        met_for += 5;
    }
    assert!((90..=120).contains(&met_for), "it lasted {met_for} s");
}

/// Everybody's words went round; a lead that merely wrote to two starts none.
#[test]
fn an_exchange_among_three_meets_and_a_word_to_two_does_not() {
    let mut room = Room::new(&["a", "b"], working());
    room.write("lead", "a", "You first.");
    room.write("a", "b", "Then you.");
    room.write("b", "lead", "Then you.");
    room.until(20, all_meet(&["lead", "a", "b"]))
        .expect("they meet");

    let mut room = Room::new(&["a", "b"], working());
    room.write("lead", "a", "Do this.");
    room.write("lead", "b", "Do that.");
    let met = |f: &SimFrame| ["lead", "a", "b"].iter().any(|n| meets(f, n).is_some());
    assert!(room.until(20, met).is_none());
}

#[test]
fn without_a_meeting_room_nobody_gets_up() {
    let helpers = ["a", "b", "c"];
    let bare = (60..160)
        .step_by(4)
        .flat_map(|w| (40..100).step_by(4).map(move |h| (w, h)))
        .find(|&(w, h)| {
            SceneLayout::compute(Viewport::full(w, h), None, 0).is_some_and(|l| {
                l.home_desks.len() > helpers.len()
                    && l.waypoints.iter().all(|w| w.room_id.is_none())
            })
        })
        .expect("an office without a meeting room");
    let mut room = Room::sized(bare, &helpers, working());
    for to in helpers {
        room.write("lead", to, "Meet?");
    }
    let up = |f: &SimFrame| ["lead", "a", "b", "c"].iter().any(|&n| !types(n)(f));
    assert!(room.until(30, up).is_none());
}

#[test]
fn one_sequence_of_inputs_plays_one_way() {
    let play = || {
        let mut room = Room::new(&["a", "b", "c", "d"], ActivityState::Idle);
        room.run(3);
        room.write("lead", "a", "One.");
        room.run(12);
        for to in ["a", "b", "c"] {
            room.write("d", to, "Two.");
        }
        (0..frames_in(Duration::from_secs(40)))
            .map(|_| {
                let frame = room.paint();
                let mut poses: Vec<_> = frame.poses.iter().map(|(id, p)| (*id, *p)).collect();
                poses.sort_by_key(|(id, _)| *id);
                (poses, said(&frame))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(play(), play());
}

/// Closer together than two badges are wide, everybody still reads: no name or
/// word at a meeting or a visit covers another name.
#[test]
fn names_and_words_of_a_gathering_never_cover_a_name() {
    use crate::display::compose::{run_box, tests::list_at};
    use crate::display::{TextRole, pen::Pen};
    use crate::look::{Look, LookKind, WorldText};

    let pack = crate::pack::test_office();
    let theme = crate::theme::theme_by_name("normal").expect("normal theme");
    let fit = crate::render_scale::PixelFit::at_least_density(
        1,
        pack.max_density_variant(),
        crate::layout::Size { w: 640, h: 360 },
    );
    let (Look::Classic { scale, .. } | Look::Cutaway { scale, .. }) =
        fit.look(LookKind::Cutaway, WorldText::Baked);
    let pen = Pen::for_pack(scale, &pack);
    for (readers, gathered) in [(&["a", "b", "c", "d"][..], 5), (&["b"][..], 1)] {
        let mut room = Room::new(&["a", "b", "c", "d"], working());
        for to in readers {
            room.write("lead", to, "Everybody rebases on main tonight.");
        }
        room.until(20, |f| f.gathered.len() == gathered)
            .expect("they gather");
        let frame = room.run(3);
        let office = crate::display::Office {
            layout: room.layout(),
            pack: &pack,
            theme,
            scale,
        };
        let list = list_at(&frame, office, 12);
        let boxes = |of: fn(&TextRole) -> bool| -> Vec<_> {
            (list.texts())
                .filter(|run| of(&run.role))
                .map(|run| run_box(run, pen))
                .collect()
        };
        let names = boxes(|role| matches!(role, TextRole::Badge(_)));
        let words = boxes(|role| matches!(role, TextRole::Bubble(_)));
        assert_eq!((names.len(), words.len()), (5, 2));
        for (i, name) in names.iter().enumerate() {
            assert!(
                (names[i + 1..].iter().chain(&words)).all(|other| !name.overlaps(*other)),
                "{name:?} is covered: names {names:?}, words {words:?}"
            );
        }
    }
}

/// Twelve at close desks, each name as long as a tag gets: all are read whole.
#[test]
fn a_full_close_floor_covers_no_name() {
    use crate::display::compose::{run_box, tests::list_in};
    use crate::display::{TextRole, pen::Pen};
    use crate::look::WorldText;

    let pack = crate::pack::test_office();
    let theme = crate::theme::theme_by_name("normal").expect("normal theme");
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"];
    let mut room = Room::sized(CLOSE, &names, working());
    for (slot, letter) in room.scene.agents.values_mut().zip('A'..) {
        slot.label = format!("{letter}onumentsModern").into();
    }
    let frame = room.run(2);
    let scale = crate::render_scale::RenderScale::from(pack.max_density_variant());
    let office = crate::display::Office {
        layout: room.layout(),
        pack: &pack,
        theme,
        scale,
    };
    let list = list_in(&frame, office, 12, WorldText::BakedLarge);
    let tags: Vec<_> = (list.texts())
        .filter(|run| matches!(run.role, TextRole::Badge(_)))
        .map(|run| run_box(run, Pen::for_pack(scale, &pack)))
        .collect();
    assert_eq!(tags.len(), 12);
    for (i, tag) in tags.iter().enumerate() {
        assert!(
            tags[i + 1..].iter().all(|other| !tag.overlaps(*other)),
            "{tag:?} is covered: {tags:?}"
        );
    }
}

impl Room {
    fn tell(&mut self, name: &str, own: pixtuoid_core::signals::AgentSignals) {
        (Arc::make_mut(&mut self.scene.signals).agents).insert(id(name), own);
    }

    /// The post `name` is at.
    fn post(&self, name: &str) -> Option<Post> {
        let errand = self.session.walks().get(&id(name))?.errand.as_ref()?;
        errand.post().filter(|_| errand.is_there())
    }

    fn until_post(&mut self, name: &str, post: Option<Post>) -> bool {
        (0..frames_in(Duration::from_secs(40))).any(|_| {
            self.paint();
            self.post(name) == post
        })
    }
}

fn waits_for(kind: WaitKind, since: SystemTime) -> pixtuoid_core::signals::AgentSignals {
    pixtuoid_core::signals::AgentSignals {
        wait: Some(pixtuoid_core::signals::Wait {
            kind,
            since_ms: epoch_ms(since),
            idle: false,
        }),
        ..Default::default()
    }
}

/// The TV's own framing, whose floor is the tightest.
const CLOSE: (u16, u16) = (120, 68);

/// Where somebody is says what they do, and only for as long as they do it.
#[test]
fn each_wait_is_spent_at_its_own_post() {
    for size in [TV, CLOSE] {
        let mut room = Room::sized(size, &["a", "b"], working());
        let since = room.now;
        for (kind, post) in [
            (WaitKind::Job, Post::Racks),
            (WaitKind::Agent, Post::Kitchen),
            (WaitKind::User, Post::Door),
        ] {
            room.tell("a", waits_for(kind, since));
            assert!(room.until_post("a", Some(post)), "{size:?}: {post:?}");
            room.run(20);
            assert_eq!(room.post("a"), Some(post), "it stays while it waits");
        }
        room.tell("a", Default::default());
        assert!(room.until(40, types("a")).is_some(), "it works again");
    }
}

#[test]
fn two_at_the_racks_stand_apart() {
    let mut room = Room::sized(CLOSE, &["a", "b"], working());
    for name in ["a", "b"] {
        room.tell(name, waits_for(WaitKind::Job, room.now));
    }
    assert!(room.until_post("a", Some(Post::Racks)));
    assert!(room.until_post("b", Some(Post::Racks)));
    let (a, b) = (room.feet("a"), room.feet("b"));
    assert!(a.x.abs_diff(b.x) >= CHARACTER_SPRITE_W, "{a:?} {b:?}");
}

#[test]
fn a_plan_takes_its_writer_to_the_whiteboard_and_back() {
    let mut room = Room::sized(CLOSE, &["a"], working());
    let deed = pixtuoid_core::signals::Deed {
        kind: pixtuoid_core::signals::DeedKind::Plan,
        at_ms: epoch_ms(room.now),
    };
    room.tell(
        "lead",
        pixtuoid_core::signals::AgentSignals {
            deed: Some(deed),
            ..Default::default()
        },
    );
    assert!(room.until_post("lead", Some(Post::Board)));
    assert!(room.until(30, types("lead")).is_some());
    room.run(30);
    assert_eq!(room.post("lead"), None, "one plan, one walk");
}

/// Where a place tells what its people do, a stroll for its own sake would lie:
/// they take one only in an office whose host knows no better, and else sit
/// down, once, for having nothing to do.
#[test]
fn nobody_strolls_where_places_mean_something() {
    let gets_up =
        |f: &SimFrame| (f.poses.values().flatten()).any(|p| matches!(p, Pose::Walking { .. }));
    let minutes = 4 * 60;
    let names = ["a", "b"];
    let mut plain = Room::new(&names, ActivityState::Idle);
    assert!(
        plain.until(minutes, gets_up).is_some(),
        "premise: they stroll"
    );
    let mut told = Room::new(&names, ActivityState::Idle);
    told.tell(
        "a",
        pixtuoid_core::signals::AgentSignals {
            strain: 10,
            ..Default::default()
        },
    );
    for name in ["lead", "a", "b"] {
        assert!(told.until_post(name, Some(Post::Sofa)) || told.post(name) == Some(Post::Sofa));
    }
    told.run(5);
    assert!(told.until(minutes, gets_up).is_none());
}
