//! Draws made-up companies as the building shows them, as large as a TV asks:
//! `cargo run -p pixtuoid-scene --example building_preview -- <out dir> [frames] [step ms] [company]`
//! writes `<out dir>/<company>-<sky>-<n>.ppm`, each `step ms` after the last,
//! and says how long a frame took once warm.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use pixtuoid_core::signals::{
    AgentSignals, Bug, Failing, Project, Run, RunEnd, RunKind, Signals, Talk, Wait, WaitKind, Win,
    WinKind,
};
use pixtuoid_core::state::MAX_FLOORS;
use pixtuoid_core::state::reducer::Reducer;
use pixtuoid_core::{AgentId, SceneState};
use pixtuoid_scene::building::Building;
use pixtuoid_scene::demo::Actor;
use pixtuoid_scene::sky::Weather;
use pixtuoid_scene::sprite::RgbBuffer;
use pixtuoid_scene::theme::NORMAL;

/// A TV's picture.
const PX: (u16, u16) = (640, 360);
/// The skies each is drawn under: the first of its weather from an hour on.
const SKIES: [(&str, u32, Weather); 3] = [
    ("day", 9, Weather::Clear),
    ("rain", 14, Weather::Rain),
    ("night", 21, Weather::Clear),
];
/// How long after a weather starts to come in it is there.
const SETTLED: Duration = Duration::from_secs(150);
/// The frames timed, and how far apart: ten seconds of a TV's.
const TIMED: u32 = 300;
const TIMED_STEP: Duration = Duration::from_millis(33);
/// How often they are timed.
const PASSES: usize = 3;

/// A company: its name, its desks a floor, its projects and their agents, and
/// what its signals tell.
struct Company {
    name: &'static str,
    desks: usize,
    /// Its floors with desks.
    floors: usize,
    projects: &'static [(&'static str, usize)],
    signals: fn(&[AgentId], u64) -> Signals,
}

const COMPANIES: [Company; 6] = [
    Company {
        name: "turns",
        desks: 8,
        floors: 3,
        projects: &[
            ("Jimboland", 3),
            ("M2Core", 1),
            ("pixtuoid", 1),
            ("OStats", 3),
            ("Etherea", 2),
        ],
        signals: turns,
    },
    Company {
        name: "crowd",
        desks: 32,
        floors: 1,
        projects: &[("Jimboland", 14), ("M2Core", 11), ("OStats", 4)],
        signals: trouble,
    },
    Company {
        name: "one",
        desks: 8,
        floors: MAX_FLOORS,
        projects: &[("Jimboland", 3)],
        signals: |_, _| Signals::default(),
    },
    Company {
        name: "usual",
        desks: 8,
        floors: 3,
        projects: &[
            ("Jimboland", 5),
            ("M2Core", 3),
            ("OStats", 2),
            ("pixtuoid", 2),
        ],
        signals: usual,
    },
    Company {
        name: "tower",
        desks: 8,
        floors: MAX_FLOORS,
        projects: &[
            ("Jimboland", 8),
            ("M2Core", 8),
            ("OStats", 7),
            ("pixtuoid", 7),
            ("Etherea", 7),
            ("omp-home", 6),
            ("infra", 6),
            ("Daniel Dreamstead I", 4),
            ("Colfood", 4),
            ("Bozzyverse", 3),
        ],
        signals: trouble,
    },
    Company {
        name: "trouble",
        desks: 8,
        floors: MAX_FLOORS,
        projects: &[
            ("Jimboland", 6),
            ("M2Core", 5),
            ("OStats", 3),
            ("pixtuoid", 2),
        ],
        signals: trouble,
    },
];

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "building-preview".to_owned()));
    let mut number = |default: u64| args.next().and_then(|a| a.parse().ok()).unwrap_or(default);
    let (frames, step) = (number(1), number(500));
    std::fs::create_dir_all(&out)?;
    let pack = Arc::new(pixtuoid_scene::pack::load_bundled_pack()?);
    let only = args.next();
    for company in COMPANIES
        .iter()
        .filter(|c| only.as_ref().is_none_or(|o| o == c.name))
    {
        for (light, hour, weather) in SKIES {
            let hour = pixtuoid_scene::localclock::at_hour(hour);
            let turn = pixtuoid_scene::sky::first_transition_into(hour, weather);
            let now = turn.map_or(hour, |turn| turn + SETTLED);
            let scene = company.scene(now);
            let mut building = Building::new(Arc::clone(&pack));
            building.draw(&scene, &NORMAL, now, PX);
            building.steer(true, &scene);
            for n in 0..frames {
                // Long enough after the ride up for the cabin to have arrived.
                let at = now + Duration::from_millis(1_000 + n * step);
                building.draw(&scene, &NORMAL, now, PX);
                let picture = building.draw(&scene, &NORMAL, at, PX);
                save(
                    picture,
                    &out.join(format!("{}-{light}-{n}.ppm", company.name)),
                )?;
            }
            // The same frames over again, each at its best: what else the
            // machine does is not the building's.
            let mut took = vec![Duration::MAX; TIMED as usize];
            for _ in 0..PASSES {
                let mut building = Building::new(Arc::clone(&pack));
                building.draw(&scene, &NORMAL, now, PX);
                for (n, best) in (1..).zip(&mut took) {
                    let start = Instant::now();
                    building.draw(&scene, &NORMAL, now + TIMED_STEP * n, PX);
                    *best = start.elapsed().min(*best);
                }
            }
            took.sort_unstable();
            let mean = took.iter().sum::<Duration>() / TIMED;
            println!(
                "{} {light}: {} agents, mean {mean:.2?}, median {:.2?}, worst twentieth {:.2?}, worst {:.2?}",
                company.name,
                scene.agents.len(),
                took[took.len() / 2],
                took[took.len() * 19 / 20],
                took[took.len() - 1],
            );
        }
    }
    Ok(())
}

impl Company {
    fn scene(&self, now: SystemTime) -> SceneState {
        let source = pixtuoid_core::source::omp::SOURCE_NAME;
        let mut scene = SceneState::new(std::array::from_fn(|floor| {
            if floor < self.floors { self.desks } else { 0 }
        }));
        let mut reducer = Reducer::new()
            .by_project(|cwd| Some(Arc::from(cwd.file_name()?.to_string_lossy().as_ref())));
        let mut ids = Vec::new();
        for (project, agents) in self.projects {
            let lead = Actor::new(
                source,
                format!("{project}-lead"),
                format!("/work/{project}"),
            );
            let cast: Vec<Actor> = std::iter::once(lead.clone())
                .chain((1..*agents).map(|n| lead.subagent(format!("{project}-{n}"))))
                .collect();
            for actor in cast {
                actor
                    .start(Duration::ZERO)
                    .land(now, &mut reducer, &mut scene);
                // Two in three at work: a call that hasn't ended.
                if ids.len() % 3 != 2 {
                    let calls = actor.spell(Duration::ZERO, 1, &["Bash: just test"]);
                    if let Some(begun) = calls.first() {
                        begun.land(now, &mut reducer, &mut scene);
                    }
                }
                ids.push(actor.id());
            }
        }
        let ms = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        scene.signals = Arc::new((self.signals)(&ids, u64::try_from(ms).unwrap_or(0)));
        scene
    }
}

fn save(picture: &RgbBuffer, path: &Path) -> anyhow::Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    write!(file, "P6\n{} {}\n255\n", picture.width(), picture.height())?;
    for px in picture.as_slice() {
        file.write_all(&[px.r, px.g, px.b])?;
    }
    Ok(())
}

fn wait(kind: WaitKind, since_ms: u64, idle: bool) -> AgentSignals {
    AgentSignals {
        wait: Some(Wait {
            kind,
            since_ms,
            idle,
        }),
        ..AgentSignals::default()
    }
}

fn run(id: u64, agent: AgentId, kind: RunKind, (from, end): (u64, Option<(u64, bool)>)) -> Run {
    Run {
        id,
        agent,
        kind,
        started_ms: from,
        ended: end.map(|(at_ms, passed)| RunEnd { at_ms, passed }),
        label: "cargo build".to_owned(),
    }
}

fn release(id: u64, at_ms: u64) -> Win {
    Win {
        id,
        project: "Jimboland".to_owned(),
        kind: WinKind::Release,
        at_ms,
        title: "v1".to_owned(),
    }
}

/// Whose turn it is: two sessions done, one an hour ago and one just now, a
/// question, and one each lost and forgotten beside them.
fn turns(ids: &[AgentId], ms: u64) -> Signals {
    let done = |minutes: u64| AgentSignals {
        done_ms: Some(ms - minutes * 60_000),
        ..AgentSignals::default()
    };
    let lost = AgentSignals {
        failing: Some(Failing {
            times: 6,
            since_ms: ms - 300_000,
        }),
        ..AgentSignals::default()
    };
    let asks = std::env::var_os("ASKS").is_some();
    let mut agents = vec![
        (ids[2], done(42)),
        (ids[5], done(5)),
        (ids[6], lost),
        (ids[8], wait(WaitKind::Agent, ms - 900_000, true)),
    ];
    if asks {
        agents.push((ids[3], wait(WaitKind::User, ms - 180_000, false)));
    }
    Signals {
        agents: agents.into_iter().collect(),
        ..usual(ids, ms)
    }
}

/// A day like most: one question, one build, a release, a note on its way.
fn usual(ids: &[AgentId], ms: u64) -> Signals {
    Signals {
        agents: [
            (ids[4], wait(WaitKind::Job, ms - 40_000, false)),
            (ids[6], wait(WaitKind::User, ms - 20_000, false)),
        ]
        .into(),
        talks: vec![talk(1, (ids[0], ids[3]), ms)],
        runs: vec![
            run(1, ids[1], RunKind::Build, (ms - 60_000, None)),
            run(
                2,
                ids[7],
                RunKind::Test,
                (ms - 90_000, Some((ms - 5_000, true))),
            ),
        ],
        wins: vec![release(1, ms - 3_600_000)],
        projects: [(
            "Jimboland".to_owned(),
            Project {
                level: 2,
                ..Project::default()
            },
        )]
        .into(),
    }
}

fn talk(id: u64, (from, to): (AgentId, AgentId), at_ms: u64) -> Talk {
    Talk {
        id,
        from,
        to,
        at_ms,
        text: "Ready for review.".to_owned(),
    }
}

/// Every trouble at once.
fn trouble(ids: &[AgentId], ms: u64) -> Signals {
    let failing = AgentSignals {
        failing: Some(Failing {
            times: 4,
            since_ms: ms - 90_000,
        }),
        ..AgentSignals::default()
    };
    let bug = |id, tries| Project {
        level: 1,
        bug: Some(Bug {
            id,
            title: "timed out".to_owned(),
            tries,
            since_ms: ms - 3_000_000,
            beaten_ms: None,
        }),
        ..Project::default()
    };
    Signals {
        agents: [
            (ids[0], wait(WaitKind::User, ms - 40_000, false)),
            (ids[1], failing.clone()),
            (ids[2], wait(WaitKind::Agent, ms - 1_500_000, true)),
            (ids[4], wait(WaitKind::Job, ms - 40_000, false)),
            (ids[7], failing),
            (ids[9], wait(WaitKind::Job, ms - 4_000_000, true)),
            (ids[12], wait(WaitKind::User, ms - 9_000, false)),
        ]
        .into(),
        talks: vec![
            talk(1, (ids[0], ids[10]), ms),
            talk(2, (ids[13], ids[3]), ms),
        ],
        runs: vec![
            run(1, ids[1], RunKind::Build, (ms - 60_000, None)),
            run(2, ids[3], RunKind::Test, (ms - 20_000, None)),
            run(
                3,
                ids[7],
                RunKind::Test,
                (ms - 90_000, Some((ms - 5_000, false))),
            ),
            run(
                4,
                ids[8],
                RunKind::Build,
                (ms - 90_000, Some((ms - 5_000, true))),
            ),
        ],
        wins: (0..3).map(|n| release(n, ms - n * 3_600_000)).collect(),
        projects: [
            ("Jimboland".to_owned(), bug(7, 14)),
            ("OStats".to_owned(), bug(8, 4)),
        ]
        .into(),
    }
}
