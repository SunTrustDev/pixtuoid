//! Draws a made-up office with every signal in it, as a TV shows one:
//! `cargo run -p pixtuoid-scene --example signals_preview -- <out dir> [frames] [step ms] [warm-up s] [only]`
//! writes `<out dir>/<n>.ppm`, each `step ms` after the last. `only` keeps one
//! family: `marks`, `posts`, `talks`, `runs`, `wins`, `projects`; `meeting` keeps a lead's
//! word to three helpers; of the marks alone, `webs` (nobody has waited yet, so
//! step by minutes), `hands`, `fire`, `storm` or `release`; or one bug alone:
//! `bug-<tries>`, `bug-fight` (a test runs, fails after six seconds),
//! `bug-beaten` (half a second in), `bug-grave` or `bug-crowd` (every desk taken).

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pixtuoid_core::signals::{
    AgentSignals, Bug, Failing, Project, Run, RunEnd, RunKind, Signals, Talk, Wait, WaitKind, Win,
    WinKind,
};
use pixtuoid_core::state::MAX_FLOORS;
use pixtuoid_core::state::reducer::Reducer;
use pixtuoid_core::{AgentId, SceneState};
use pixtuoid_scene::demo::Actor;
use pixtuoid_scene::floor::{Conditions, FloorInputs, OfficeSession, PetInputs};
use pixtuoid_scene::layout::{Size, Viewport};
use pixtuoid_scene::look::{Dim, LookKind, RenderInputs, WorldText};
use pixtuoid_scene::render_scale::PixelFit;
use pixtuoid_scene::theme::NORMAL;

/// A TV's framing: units, four pixels each.
const UNITS: (u16, u16) = (120, 68);

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "signals-preview".to_owned()));
    let mut number = |default: u64| args.next().and_then(|a| a.parse().ok()).unwrap_or(default);
    let (frames, step, warm) = (number(1), number(500), number(20));
    let only = args.next();
    std::fs::create_dir_all(&out)?;

    let viewport = Viewport::full(UNITS.0, UNITS.1);
    let desks = std::array::from_fn::<_, MAX_FLOORS, _>(|floor| {
        pixtuoid_scene::floor::floor_capacity(viewport, pixtuoid_scene::floor::floor_seed(floor))
    });
    let mut scene = SceneState::new(desks);
    let mut reducer = Reducer::new()
        .by_project(|cwd| Some(Arc::from(cwd.file_name()?.to_string_lossy().as_ref())));
    let born = SystemTime::now();
    let shown = born + Duration::from_secs(warm);
    let mut cast = cast();
    if only.as_deref() == Some("bug-crowd") {
        let lead = cast[0].clone();
        let more = [
            "Harbour", "Mines", "Trade", "Radar", "Shipyard", "Docks", "Lunar",
        ];
        cast.splice(5..5, more.map(|name| lead.subagent(name)));
    }
    for (nth, actor) in cast.iter().enumerate() {
        actor
            .start(Duration::ZERO)
            .land(born, &mut reducer, &mut scene);
        if nth % 3 != 2 {
            // Long enough to be at work whenever a frame is taken.
            for cue in actor.wait(
                Duration::from_millis(100),
                Duration::from_secs(3_600),
                "Bash",
            ) {
                if cue.at() < Duration::from_secs(60) && nth == 1 {
                    cue.land(born, &mut reducer, &mut scene);
                }
            }
        }
    }
    scene.signals = Arc::new(signals(&cast, shown, only.as_deref()));

    let pack = Arc::new(pixtuoid_scene::pack::load_bundled_pack()?);
    let density = pack.max_density_variant();
    let fit = PixelFit::at_least_density(density.get(), density, Size { w: 0, h: 0 });
    let mut office = OfficeSession::new(pack);
    let mut draw = |now: SystemTime| {
        let inputs = RenderInputs {
            world: FloorInputs {
                scene: &scene,
                now,
                conditions: Conditions {
                    weather: pixtuoid_scene::sky::WeatherPolicy::Clock,
                    motion: pixtuoid_scene::anim::Motion::Full,
                    offline: false,
                },
                pets: PetInputs::default(),
            },
            theme: &NORMAL,
            viewport,
            gateway: None,
            debug_walkable: false,
            dim: Dim::NONE,
        };
        let look = fit.look(LookKind::Cutaway, WorldText::BakedLarge);
        let _ = office.render(look, inputs, &[], NORMAL.surface.bg_fallback);
        office.picture().map(|p| p.pixels().clone())
    };
    // The office settles in: everybody walks to a desk.
    for tick in 0..warm * 10 {
        draw(born + Duration::from_millis(tick * 100));
    }
    for n in 0..frames {
        let Some(picture) = draw(shown + Duration::from_millis(n * step)) else {
            anyhow::bail!("the office does not lay out");
        };
        let mut file =
            std::io::BufWriter::new(std::fs::File::create(out.join(format!("{n}.ppm")))?);
        write!(file, "P6\n{} {}\n255\n", picture.width(), picture.height())?;
        for px in picture.as_slice() {
            file.write_all(&[px.r, px.g, px.b])?;
        }
    }
    Ok(())
}

/// Two projects: one led by an agent with four helpers, one by a pair.
fn cast() -> Vec<Actor> {
    let source = pixtuoid_core::source::omp::SOURCE_NAME;
    let lead = Actor::new(source, "lead", "/work/Jimboland");
    let other = Actor::new(source, "other", "/work/M2Core");
    let mut cast = vec![lead.clone()];
    cast.extend(["FleetArt", "HomeBase", "Empires", "Finds"].map(|name| lead.subagent(name)));
    cast.push(other.clone());
    cast.push(other.subagent("EntityGate"));
    cast
}

fn signals(cast: &[Actor], now: SystemTime, only: Option<&str>) -> Signals {
    let ms = u64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0);
    let ago = |secs: u64| ms.saturating_sub(secs * 1_000);
    let id = |n: usize| -> AgentId { cast[n % cast.len()].id() };
    let agent =
        |wait: Option<(WaitKind, u64, bool)>, fails: Option<u32>, strain: u8| AgentSignals {
            wait: wait.map(|(kind, secs, idle)| Wait {
                kind,
                since_ms: ago(secs),
                idle,
            }),
            failing: fails.map(|times| Failing {
                times,
                since_ms: ago(90),
            }),
            strain,
            ..AgentSignals::default()
        };
    let all = Signals {
        agents: [
            (id(0), agent(Some((WaitKind::User, 40, false)), None, 10)),
            (id(1), agent(None, Some(4), 40)),
            (id(2), agent(Some((WaitKind::Agent, 1_500, true)), None, 0)),
            (id(3), agent(None, None, 95)),
            (id(4), agent(Some((WaitKind::Job, 120, false)), None, 0)),
            (id(6), agent(Some((WaitKind::Job, 4_000, true)), Some(2), 0)),
        ]
        .into(),
        talks: vec![
            Talk {
                id: 1,
                from: id(0),
                to: id(3),
                at_ms: ago(0),
                text: "Build on your own branch, then report the check.".to_owned(),
            },
            Talk {
                id: 2,
                from: id(6),
                to: id(5),
                at_ms: ms + 2_000,
                text: "The gate is ready for review.".to_owned(),
            },
        ],
        runs: vec![
            run(
                1,
                id(1),
                RunKind::Build,
                ago(75),
                None,
                "cargo build --release",
            ),
            run(2, id(3), RunKind::Test, ago(20), None, "cargo nextest run"),
            run(
                3,
                id(6),
                RunKind::Test,
                ago(200),
                Some((ago(8), false)),
                "ctest",
            ),
            run(
                4,
                id(5),
                RunKind::Build,
                ago(300),
                Some((ago(60), true)),
                "ninja",
            ),
        ],
        wins: vec![
            win(1, "Jimboland", WinKind::Push, ago(4_000), "three ships"),
            win(2, "Jimboland", WinKind::Merge, ago(2_000), "landing feet"),
            win(3, "M2Core", WinKind::Release, ago(2), "v1.4.0"),
        ],
        projects: [
            (
                "Jimboland".to_owned(),
                Project {
                    level: 4,
                    grown_ms: None,
                    bug: Some(Bug {
                        id: 7,
                        title: "WalksAMinuteOverAPole timed out".to_owned(),
                        tries: 5,
                        since_ms: ago(3_000),
                        beaten_ms: None,
                    }),
                },
            ),
            (
                "M2Core".to_owned(),
                Project {
                    level: 1,
                    grown_ms: None,
                    bug: None,
                },
            ),
        ]
        .into(),
    };
    let Some(only) = only else { return all };
    let mut kept = Signals::default();
    match only {
        "marks" => kept.agents = all.agents,
        "talks" => kept.talks = all.talks,
        "meeting" => {
            kept.talks = (1..=3)
                .map(|nth| Talk {
                    id: nth as u64,
                    from: id(0),
                    to: id(nth),
                    at_ms: ms + nth as u64 * 200,
                    text: "Freeze main: everybody rebases on it tonight.".to_owned(),
                })
                .collect();
        }
        "posts" => {
            let done = AgentSignals {
                done_ms: Some(ago(600)),
                ..AgentSignals::default()
            };
            kept.agents = [
                (id(0), done),
                (id(1), agent(Some((WaitKind::Job, 60, false)), None, 0)),
                (id(3), agent(Some((WaitKind::Agent, 60, false)), None, 0)),
                (id(4), agent(Some((WaitKind::Job, 60, false)), None, 0)),
            ]
            .into();
            kept.runs = all.runs;
        }
        "runs" => kept.runs = all.runs,
        "wins" => kept.wins = all.wins,
        "projects" => kept.projects = all.projects,
        "webs" => {
            let waits = |n| (id(n), agent(Some((WaitKind::Job, 0, true)), None, 0));
            kept.agents = (0..cast.len()).map(waits).collect();
        }
        "hands" => {
            let waits = |n: usize| {
                let secs = if n.is_multiple_of(2) { 10 } else { 150 };
                (id(n), agent(Some((WaitKind::User, secs, false)), None, 0))
            };
            kept.agents = (0..cast.len()).map(waits).collect();
        }
        "fire" => {
            kept.agents = [(0, 6), (1, 2), (3, 4), (4, 7)]
                .map(|(n, times)| (id(n), agent(None, Some(times), 90)))
                .into();
        }
        "storm" => {
            let failed = |n: usize| {
                let end = Some((ago(75), false));
                run(n as u64, id(n), RunKind::Test, ago(100), end, "ctest")
            };
            kept.runs = vec![failed(1), failed(2)];
        }
        "release" => kept.wins = vec![win(1, "M2Core", WinKind::Release, ago(5), "v1.4.0")],
        _ if only.starts_with("bug-") => {
            let staged = &only["bug-".len()..];
            let mut bug = all.projects["Jimboland"].bug.clone();
            if let Some(bug) = &mut bug {
                bug.tries = staged.parse().unwrap_or(12);
                bug.beaten_ms = match staged {
                    "beaten" => Some(ms + 500),
                    "grave" => Some(ago(20)),
                    _ => None,
                };
            }
            kept.projects = [(
                "Jimboland".to_owned(),
                Project {
                    level: 1,
                    bug,
                    ..Default::default()
                },
            )]
            .into();
            if staged == "fight" {
                let ends = Some((ms + 6_000, false));
                kept.runs = vec![run(2, id(3), RunKind::Test, ago(3), ends, "cargo test")];
            }
        }
        _ => {}
    }
    kept
}

fn run(
    id: u64,
    agent: AgentId,
    kind: RunKind,
    started_ms: u64,
    ended: Option<(u64, bool)>,
    label: &str,
) -> Run {
    Run {
        id,
        agent,
        kind,
        started_ms,
        ended: ended.map(|(at_ms, passed)| RunEnd { at_ms, passed }),
        label: label.to_owned(),
    }
}

fn win(id: u64, project: &str, kind: WinKind, at_ms: u64, title: &str) -> Win {
    Win {
        id,
        project: project.to_owned(),
        kind,
        at_ms,
        title: title.to_owned(),
    }
}
