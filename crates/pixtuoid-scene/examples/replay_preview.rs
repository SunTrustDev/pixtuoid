//! Plays a made-up day back as a TV shows it:
//! `cargo run -p pixtuoid-scene --example replay_preview -- <out dir> [second]...`
//! writes `<out dir>/<nn>.ppm` at each `second` of the minute it takes, the
//! closing card at 61, on the floor with the most agents, then `paused.ppm`
//! and the card of an empty day, `empty.ppm`. It prints how long a step of the
//! replay took.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use pixtuoid_core::id::splitmix64;
use pixtuoid_core::signals::{
    Day, DayAgent, Doing, Run, RunEnd, RunKind, Span, Talk, Win, WinKind,
};
use pixtuoid_core::state::MAX_FLOORS;
use pixtuoid_core::{AgentId, SceneState};
use pixtuoid_scene::floor::{Conditions, FloorInputs, OfficeSession, PetInputs};
use pixtuoid_scene::layout::{Size, Viewport};
use pixtuoid_scene::look::{Dim, LookKind, RenderInputs, WorldText};
use pixtuoid_scene::render_scale::PixelFit;
use pixtuoid_scene::replay::Replay;
use pixtuoid_scene::sprite::RgbBuffer;
use pixtuoid_scene::theme::NORMAL;

/// A TV's framing: units, four pixels each.
const UNITS: (u16, u16) = (160, 90);
const LENGTH: Duration = Duration::from_secs(60);
const FRAME: Duration = Duration::from_millis(100);
/// How often the view goes to the busiest floor.
const FLOOR_SECS: u64 = 5;
const MINUTE: u64 = 60_000;
/// 2026-12-26 00:00 UTC.
const MIDNIGHT: u64 = 1_798_243_200_000;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "replay-preview".to_owned()));
    let mut wanted: Vec<u64> = args.filter_map(|a| a.parse().ok()).collect();
    if wanted.is_empty() {
        wanted = vec![2, 12, 25, 35, 50, 61];
    }
    std::fs::create_dir_all(&out)?;

    let viewport = Viewport::full(UNITS.0, UNITS.1);
    let desks = std::array::from_fn::<_, MAX_FLOORS, _>(|floor| {
        pixtuoid_scene::floor::floor_capacity(viewport, pixtuoid_scene::floor::floor_seed(floor))
    });
    let pack = Arc::new(pixtuoid_scene::pack::load_bundled_pack()?);
    let density = pack.max_density_variant();
    let fit = PixelFit::at_least_density(density.get(), density, Size { w: 0, h: 0 });
    let look = fit.look(LookKind::Cutaway, WorldText::BakedLarge);
    let mut office = OfficeSession::new(Arc::clone(&pack));
    let draw = |office: &mut OfficeSession, scene: &SceneState, now: SystemTime| {
        let inputs = RenderInputs {
            world: FloorInputs {
                scene,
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
        let _ = office.render(look, inputs, &[], NORMAL.surface.bg_fallback);
    };
    let shoot = |office: &OfficeSession, replay: &Replay, now: SystemTime, name: &str| {
        let Some(mut picture) = office.picture().map(|p| p.pixels().clone()) else {
            anyhow::bail!("the office does not lay out");
        };
        replay.paint(&mut picture, &NORMAL, &pack, now);
        Ok(save(&picture, &out.join(name))?)
    };

    let started = SystemTime::now();
    let mut replay = Replay::new(a_day(), desks, started, LENGTH);
    let (mut steps, mut spent) = (0u32, Duration::ZERO);
    let last = Duration::from_secs(wanted.iter().copied().max().unwrap_or(0));
    let mut at = Duration::ZERO;
    while at <= last {
        let now = started + at;
        let began = Instant::now();
        let scene = replay.advance(now);
        spent += began.elapsed();
        steps += 1;
        if at.subsec_nanos() == 0 && at.as_secs().is_multiple_of(FLOOR_SECS) {
            let mut agents = [0; MAX_FLOORS];
            for desk in scene.agents.values().filter_map(|slot| slot.desk) {
                agents[desk.floor] += 1;
            }
            let busiest = (0..MAX_FLOORS).max_by_key(|&f| (agents[f], MAX_FLOORS - f));
            office.navigate(busiest.unwrap_or(0), now);
        }
        draw(&mut office, scene, now);
        if at.subsec_nanos() == 0 && wanted.contains(&at.as_secs()) {
            shoot(&office, &replay, now, &format!("{:02}.ppm", at.as_secs()))?;
        }
        at += FRAME;
    }
    println!("{:?} a step over {steps}", spent / steps.max(1));

    let now = started + at;
    replay.seek(-0.5, now);
    replay.pause(true, now);
    draw(&mut office, replay.advance(now), now);
    shoot(&office, &replay, now, "paused.ppm")?;

    let mut empty = Replay::new(Day::default(), desks, now, LENGTH);
    let mut office = OfficeSession::new(Arc::clone(&pack));
    draw(&mut office, empty.advance(now), now);
    shoot(&office, &empty, now, "empty.ppm")
}

fn save(picture: &RgbBuffer, to: &Path) -> std::io::Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(to)?);
    write!(file, "P6\n{} {}\n255\n", picture.width(), picture.height())?;
    for px in picture.as_slice() {
        file.write_all(&[px.r, px.g, px.b])?;
    }
    file.flush()
}

/// Leads who come in the morning, each with helpers through the day, a quiet
/// lunch, an evening shift and a night.
fn a_day() -> Day {
    let mut seed = 0u64;
    let mut dice = |below: u64| {
        seed += 1;
        splitmix64(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)) % below
    };
    let at = |minute: u64| MIDNIGHT + minute * MINUTE;
    let projects = ["Jimboland", "M2Core", "Etherea", "OStats"];
    let mut day = Day {
        from_ms: at(0),
        to_ms: at(24 * 60),
        ..Day::default()
    };
    // From and to, in minutes, and who came in it.
    let shifts = [
        (8 * 60, 12 * 60 + 40, 14u64),
        (14 * 60, 18 * 60, 18),
        (21 * 60, 23 * 60 + 30, 5),
    ];
    for (shift, &(from, to, helpers)) in shifts.iter().enumerate() {
        let leads: Vec<AgentId> = (projects.iter())
            .map(|project| AgentId::from_parts("omp", &format!("{project}{shift}")))
            .collect();
        for (n, project) in projects.iter().enumerate() {
            let comes = from + dice(30);
            day.agents.push(DayAgent {
                id: leads[n],
                parent: None,
                name: format!("{project} lead"),
                cwd: format!("/work/{project}"),
                project: (*project).to_owned(),
                spans: spans(comes, to - dice(20), 20, &mut dice),
            });
        }
        for helper in 0..helpers {
            let n = (helper % 4) as usize;
            let comes = from + 30 + dice(to - from - 90);
            let goes = (comes + 15 + dice(100)).min(to);
            let name = ["FleetArt", "Gate", "Finds", "HomeBase", "Lab"][(helper % 5) as usize];
            let id = AgentId::from_parts("omp", &format!("{shift}-{helper}"));
            day.agents.push(DayAgent {
                id,
                parent: Some(leads[n]),
                name: format!("{name}{helper}"),
                cwd: format!("/work/{}", projects[n]),
                project: projects[n].to_owned(),
                spans: spans(comes, goes, 6, &mut dice),
            });
            for minute in (comes + 2..goes).step_by(9) {
                let (from, to) = if dice(2) == 0 {
                    (id, leads[n])
                } else {
                    (leads[n], id)
                };
                day.talks.push(Talk {
                    id: day.talks.len() as u64,
                    from,
                    to,
                    at_ms: at(minute),
                    text: "The gate is ready for review.".to_owned(),
                });
            }
            let run_from = comes + 5;
            day.runs.push(Run {
                id: helper + 100 * shift as u64,
                agent: id,
                kind: if helper % 2 == 0 {
                    RunKind::Build
                } else {
                    RunKind::Test
                },
                started_ms: at(run_from),
                ended: Some(RunEnd {
                    at_ms: at(run_from + 6),
                    passed: helper % 3 != 0,
                }),
                label: "cargo nextest run".to_owned(),
            });
        }
    }
    let wins = [
        (10 * 60, 1, WinKind::Merge),
        (12 * 60, 0, WinKind::Release),
        (15 * 60 + 20, 2, WinKind::Push),
        (17 * 60 + 30, 1, WinKind::Release),
        (22 * 60, 3, WinKind::Merge),
    ];
    day.wins = (wins.iter().zip(0..))
        .map(|(&(minute, project, kind), id)| Win {
            id,
            project: projects[project].to_owned(),
            kind,
            at_ms: at(minute),
            title: "v1.4.0".to_owned(),
        })
        .collect();
    day.talks.sort_by_key(|talk| talk.at_ms);
    day.runs.sort_by_key(|run| run.started_ms);
    day
}

/// Work from `from` to `to`, broken by waits of up to `longest` minutes.
fn spans(from: u64, to: u64, longest: u64, dice: &mut impl FnMut(u64) -> u64) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut at = from;
    let mut works = true;
    while at < to {
        let (doing, lasts) = if works {
            (Doing::Work, 10 + dice(30))
        } else {
            let doing = [Doing::Wait, Doing::User, Doing::Stuck][dice(3) as usize];
            (doing, 2 + dice(longest * 2))
        };
        let end = (at + lasts).min(to);
        spans.push(Span {
            from_ms: MIDNIGHT + at * MINUTE,
            to_ms: MIDNIGHT + end * MINUTE,
            doing,
        });
        (at, works) = (end, !works);
    }
    spans
}
