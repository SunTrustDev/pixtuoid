use pixtuoid_core::signals::{Run, RunKind, Win};

use super::*;
use crate::sprite::Rgb;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const START: u64 = 1_800_000_000_000;
const LENGTH: Duration = Duration::from_secs(60);
/// A frame at the pace a TV draws.
const FRAME: Duration = Duration::from_millis(50);
const DESKS: [usize; MAX_FLOORS] = [32; MAX_FLOORS];

fn t0() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_hours(24 * 20_000)
}

fn id(name: &str) -> AgentId {
    AgentId::from_parts("omp", name)
}

/// `spans` as `(from, to, doing)`, in minutes from the day's start.
fn agent(name: &str, spans: &[(u64, u64, Doing)]) -> DayAgent {
    let spans = (spans.iter())
        .map(|&(from, to, doing)| Span {
            from_ms: START + from * MINUTE,
            to_ms: START + to * MINUTE,
            doing,
        })
        .collect();
    DayAgent {
        id: id(name),
        parent: None,
        name: name.to_owned(),
        cwd: "/work/ship".to_owned(),
        project: "ship".to_owned(),
        spans,
    }
}

fn day(hours: u64, agents: Vec<DayAgent>) -> Day {
    Day {
        from_ms: START,
        to_ms: START + hours * HOUR,
        agents,
        ..Day::default()
    }
}

fn talk(id_: u64, from: &str, to: &str, at_ms: u64) -> Talk {
    Talk {
        id: id_,
        from: id(from),
        to: id(to),
        at_ms,
        text: String::new(),
    }
}

/// `replay` advanced a frame at a time from `from` to `to` after [`t0`].
fn run(
    replay: &mut Replay,
    (from, to): (Duration, Duration),
    mut each: impl FnMut(Duration, &SceneState),
) {
    let mut at = from;
    while at <= to {
        each(at, replay.advance(t0() + at));
        at += FRAME;
    }
}

const fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn an_agents_state_follows_its_spans() {
    use Doing::{Idle, Stuck, User, Wait, Work};
    let spans = [
        (0, 60, Work),
        (60, 120, Wait),
        (120, 180, Stuck),
        (180, 240, User),
        (240, 300, Idle),
        (300, 360, Work),
    ];
    let mut replay = Replay::new(day(6, vec![agent("a", &spans)]), DESKS, t0(), LENGTH);
    // The idle hour is skipped to a second, the five others share the rest.
    let hour = (LENGTH - secs(1)) / 5;
    let working =
        |scene: &SceneState| matches!(scene.agents[&id("a")].state, ActivityState::Running { .. });
    let wait = |scene: &SceneState| {
        (scene.signals.agents.get(&id("a"))).and_then(|told| told.wait.clone())
    };

    let scene = replay.advance(t0() + hour / 2);
    assert!(working(scene) && wait(scene).is_none());

    let begun = t0() + hour + secs(1);
    let scene = replay.advance(begun);
    let first = wait(scene).expect("it waits");
    assert!(working(scene) && first.kind == WaitKind::Agent);
    let now = t0() + hour * 2 - FRAME;
    let scene = replay.advance(now);
    let long = wait(scene).expect("it still waits");
    let waited = Duration::from_millis(epoch_ms(now) - long.since_ms);
    assert!(!long.idle, "an hour's wait may well be for something");
    assert!(
        waited > Duration::from_mins(50) && waited < Duration::from_mins(70),
        "it waited the day's hour, not the replay's seconds: {waited:?}"
    );

    let now = t0() + hour * 3 - FRAME;
    let scene = replay.advance(now);
    let stuck = wait(scene).expect("it waits for nothing");
    let waited = Duration::from_millis(epoch_ms(now) - stuck.since_ms);
    assert!(working(scene) && stuck.idle);
    assert!(waited > Duration::from_mins(110), "one wait: {waited:?}");

    let scene = replay.advance(t0() + hour * 7 / 2);
    let slot = &scene.agents[&id("a")];
    assert!(matches!(slot.state, ActivityState::RequiresAction { .. }));
    let since = slot.state_started_at.duration_since(t0() + hour * 3);
    assert!(since.unwrap_or_default() < FRAME, "on the real clock");
    let user = wait(scene).expect("it waits for the user");
    assert!(user.kind == WaitKind::User && !user.idle);

    let scene = replay.advance(t0() + hour * 4 + secs(1) / 2);
    assert_eq!(scene.agents[&id("a")].state, ActivityState::Idle);
    assert!(wait(scene).is_none());
    assert!(working(replay.advance(t0() + hour * 9 / 2 + secs(1))));
}

#[test]
fn a_very_short_visit_is_seen() {
    let lead = agent("lead", &[(0, 600, Doing::Work)]);
    let visit = agent("visit", &[(300, 301, Doing::Work)]);
    let mut replay = Replay::new(day(10, vec![lead, visit]), DESKS, t0(), LENGTH);
    let (mut staying, mut leaving) = (Duration::ZERO, Duration::ZERO);
    run(&mut replay, (Duration::ZERO, LENGTH), |_, scene| {
        if let Some(slot) = scene.agents.get(&id("visit")) {
            assert!(slot.desk.is_some() && slot.arrived_at.is_some());
            *(if slot.exiting_at.is_none() {
                &mut staying
            } else {
                &mut leaving
            }) += FRAME;
        }
    });
    assert!(staying.abs_diff(SHOWN_AT_LEAST) <= 2 * FRAME, "{staying:?}");
    assert!(
        leaving.abs_diff(EXIT_GRACE_WINDOW) <= 2 * FRAME,
        "{leaving:?}"
    );
}

#[test]
fn a_state_turning_many_times_a_second_is_held() {
    let spans: Vec<_> = (0..600)
        .map(|m| (m, m + 1, if m % 2 == 0 { Doing::Work } else { Doing::User }))
        .collect();
    let mut replay = Replay::new(day(10, vec![agent("a", &spans)]), DESKS, t0(), LENGTH);
    let mut since = Vec::new();
    run(&mut replay, (Duration::ZERO, LENGTH), |_, scene| {
        since.extend(scene.agents.get(&id("a")).map(|slot| slot.state_started_at));
    });
    since.dedup();
    assert!(since.len() > 20, "it still turns");
    for pair in since.windows(2) {
        let held = pair[1].duration_since(pair[0]).unwrap_or_default();
        assert!(held + Duration::from_millis(1) >= STATE_HELD, "{held:?}");
    }
}

#[test]
fn a_jump_back_leaves_no_ghosts_and_keeps_the_desks() {
    let early = agent("early", &[(0, 200, Doing::Work)]);
    let all_day = agent("all day", &[(0, 600, Doing::Work)]);
    let late = agent("late", &[(400, 600, Doing::User)]);
    let mut day = day(10, vec![early, all_day, late]);
    day.talks = vec![talk(1, "late", "all day", START + 440 * MINUTE)];
    let mut replay = Replay::new(day, DESKS, t0(), LENGTH);
    run(&mut replay, (Duration::ZERO, secs(45)), |_, _| {});
    let names = |scene: &SceneState| {
        let mut names: Vec<String> = (scene.agents.values())
            .map(|slot| slot.label.to_string())
            .collect();
        names.sort();
        names
    };
    let now = t0() + secs(45);
    let scene = replay.advance(now);
    assert_eq!(names(scene), ["all day", "late"]);
    assert_eq!(scene.signals.talks.len(), 1);
    let desk = scene.agents[&id("all day")].desk;

    replay.seek(-0.5, now);
    let scene = replay.advance(now);
    assert_eq!(names(scene), ["all day", "early"]);
    assert!(scene.agents.values().all(|slot| slot.exiting_at.is_none()));
    assert_eq!(scene.signals, Arc::default(), "nor anything it said");
    assert_eq!(scene.agents[&id("all day")].desk, desk);
    assert_eq!(scene.agents[&id("early")].arrived_at, None, "at its desk");
    let quarter = START + 150 * MINUTE;
    assert!(replay.moment().abs_diff(quarter) < MINUTE);

    replay.seek(1.0, now);
    assert!(replay.over());
    replay.seek(-0.5, now);
    assert!(!replay.over(), "it goes on from there");
}

#[test]
fn a_pause_holds_the_day_but_not_the_office() {
    let a = agent("a", &[(0, 100, Doing::Work)]);
    let b = agent("b", &[(0, 600, Doing::Work)]);
    let mut replay = Replay::new(day(10, vec![a, b]), DESKS, t0(), LENGTH);
    run(&mut replay, (Duration::ZERO, secs(11)), |_, _| {});
    replay.pause(true, t0() + secs(11));
    let held = replay.moment();
    let scene = replay.advance(t0() + secs(30));
    assert!(
        !scene.agents.contains_key(&id("a")),
        "it finished walking out"
    );
    assert_eq!(replay.moment(), held);
    replay.pause(false, t0() + secs(30));
    assert_eq!(replay.moment(), held, "nor does it catch up");
    replay.advance(t0() + secs(31));
    assert!(replay.moment() > held);
}

#[test]
fn what_happens_shows_at_its_moment_on_the_real_clock() {
    let who = ["a", "b"].map(|name| agent(name, &[(0, 600, Doing::Work)]));
    let mut day = day(10, who.into());
    day.talks = vec![talk(1, "a", "b", START + 300 * MINUTE)];
    day.runs = vec![Run {
        id: 7,
        agent: id("a"),
        kind: RunKind::Test,
        started_ms: START + 300 * MINUTE,
        ended: Some(RunEnd {
            at_ms: START + 301 * MINUTE,
            passed: false,
        }),
        label: String::new(),
    }];
    day.wins = vec![Win {
        id: 9,
        project: "ship".to_owned(),
        kind: WinKind::Release,
        at_ms: START + 300 * MINUTE,
        title: String::new(),
    }];
    let mut replay = Replay::new(day, DESKS, t0(), LENGTH);
    assert_eq!(replay.advance(t0() + secs(29)).signals, Arc::default());
    let noon = epoch_ms(t0() + secs(30));
    let signals = Arc::clone(&replay.advance(t0() + secs(31)).signals);
    assert_eq!(signals.talks[0].at_ms, noon);
    assert_eq!(signals.wins[0].at_ms, noon);
    assert_eq!(
        (signals.runs[0].started_ms, signals.runs[0].ended),
        (noon, None)
    );
    let signals = Arc::clone(&replay.advance(t0() + secs(32)).signals);
    let end = signals.runs[0].ended.expect("it ended");
    assert_eq!(end.at_ms, noon + 1_500, "shown long enough to be seen");
    assert!(!end.passed);
    let signals = Arc::clone(&replay.advance(t0() + secs(45)).signals);
    assert!(signals.talks.is_empty() && signals.runs.is_empty());
    assert_eq!(signals.wins.len(), 1, "a win stays");
}

#[test]
fn a_busy_second_shows_a_few_talks_between_different_people() {
    let who = ["a", "b", "c", "d", "e", "f"].map(|n| agent(n, &[(0, 600, Doing::Work)]));
    let mut day = day(10, who.into());
    // Forty from the same pair, then one from each of two others.
    let at = |n: u64| START + 300 * MINUTE + n * 1_000;
    day.talks = (0..40).map(|n| talk(n, "a", "b", at(n))).collect();
    day.talks.push(talk(40, "c", "d", at(40)));
    day.talks.push(talk(41, "e", "f", at(41)));
    day.talks.push(talk(42, "a", "nobody", at(42)));
    let mut replay = Replay::new(day, DESKS, t0(), LENGTH);
    let scene = replay.advance(t0() + secs(32));
    let mut from: Vec<AgentId> = scene.signals.talks.iter().map(|t| t.from).collect();
    let mut expected = ["a", "c", "e"].map(id);
    from.sort();
    expected.sort();
    assert_eq!(from, expected);
}

#[test]
fn lost_time_is_told_from_work() {
    use Doing::{Idle, Stuck, User, Wait, Work};
    let a = agent(
        "a",
        &[
            (0, 60, Work),
            (60, 160, Wait),
            (160, 190, User),
            (190, 200, Idle),
        ],
    );
    let mut b = agent("b", &[(0, 10, Work), (10, 100, Stuck)]);
    b.project = "dock".to_owned();
    let replay = Replay::new(day(10, vec![a, b]), DESKS, t0(), LENGTH);
    let summary = &replay.summary;
    let total = summary.total;
    assert_eq!(total.work, 70 * MINUTE, "a wait isn't work");
    assert_eq!((total.user, total.nothing), (30 * MINUTE, 90 * MINUTE));
    assert_eq!(summary.projects["ship"].lost(), 30 * MINUTE);
    assert_eq!(summary.slowest(), Some(("dock", 90 * MINUTE)));
    let losers: Vec<&str> = summary.losers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(losers, ["b", "a"]);
}

/// The picture `replay` lays over a grey one.
fn painted(replay: &Replay) -> RgbBuffer {
    let pack = crate::pack::load_bundled_pack().expect("the bundled pack loads");
    let mut buf = RgbBuffer::filled(640, 360, Rgb::from_u32(0x0080_8080));
    replay.paint(&mut buf, &crate::theme::NORMAL, &pack, t0());
    buf
}

#[test]
fn an_empty_day_is_over_at_once_and_its_card_is_its_own() {
    let mut empty = Replay::new(day(24, Vec::new()), DESKS, t0(), LENGTH);
    assert!(empty.over());
    assert!(empty.advance(t0()).agents.is_empty());
    empty.seek(-1.0, t0());
    assert!(empty.over());
    let never = Replay::new(Day::default(), DESKS, t0(), LENGTH);
    assert!(never.over());

    let mut worked = Replay::new(
        day(24, vec![agent("a", &[(0, 60, Doing::Work)])]),
        DESKS,
        t0(),
        LENGTH,
    );
    worked.seek(1.0, t0());
    let plate = crate::theme::NORMAL.ui.tooltip_bg;
    let rows = |replay: &Replay| {
        let buf = painted(replay);
        (0..buf.height())
            .filter(|&y| buf.get(buf.width() / 2, y) == plate)
            .count()
    };
    let (small, full) = (rows(&empty), rows(&worked));
    assert!(small > 0 && full > 2 * small, "{small} and {full} rows");
}

/// A hundred and fifty agents and two thousand talks.
fn crowd() -> Day {
    let names: Vec<String> = (0..150).map(|n| format!("agent {n}")).collect();
    let agents = (names.iter().zip(0u64..))
        .map(|(name, n)| {
            let from = n * 4;
            let spans: Vec<_> = (0..200)
                .map(|m| {
                    let doing = [Doing::Work, Doing::Wait, Doing::User][m as usize % 3];
                    (from + m * 4, from + m * 4 + 4, doing)
                })
                .collect();
            agent(name, &spans)
        })
        .collect();
    let mut day = day(24, agents);
    day.talks = (0..2_000)
        .map(|n| {
            let name = |n: u64| names[(n % 150) as usize].as_str();
            talk(n, name(n), name(n * 7 + 1), START + n * 40_000)
        })
        .collect();
    day
}

#[test]
fn a_crowd_all_finds_a_desk() {
    let mut replay = Replay::new(crowd(), DESKS, t0(), LENGTH);
    let mut most = 0;
    run(&mut replay, (Duration::ZERO, LENGTH), |at, scene| {
        most = most.max(scene.agents.len());
        assert!(scene.agents.values().all(|s| s.desk.is_some()), "{at:?}");
    });
    assert_eq!(most, 150);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a budget for a release build")]
fn a_crowds_frame_takes_under_a_millisecond() {
    let mut replay = Replay::new(crowd(), DESKS, t0(), LENGTH);
    let began = std::time::Instant::now();
    let mut frames = 0u32;
    run(&mut replay, (Duration::ZERO, LENGTH), |_, _| frames += 1);
    let each = began.elapsed() / frames;
    assert!(each < Duration::from_millis(1), "{each:?}");
}
