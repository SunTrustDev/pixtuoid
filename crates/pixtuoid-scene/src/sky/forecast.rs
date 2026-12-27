//! What the agents' work does to the sky: rain while one agent's tests fail, a
//! storm while two's do, fireworks after a release. A function of the signals
//! and the clock alone, so every reader of one frame sees one sky and nothing
//! needs ending.

use std::collections::BTreeMap;
use std::time::SystemTime;

use pixtuoid_core::AgentId;
use pixtuoid_core::signals::{RunKind, Signals, WinKind};

use super::{Weather, WeatherMix, WeatherPolicy};
use crate::anim::epoch_ms;

/// How long a failed test run is told by the sky, its easing in and out
/// included.
const FAILURE_MS: u64 = 180_000;
/// How long the sky takes from one [`Level`](Knot::level) to the next: far less
/// than the clock's own [`TRANSITION_MS`](super::TRANSITION_MS), which would
/// leave no storm between the two.
const EASE_MS: u64 = 30_000;
/// The share of an ease that first settles a clock already between two
/// weathers on one of them: a mix holds two, and the rain is one.
const SETTLE: f32 = 0.2;
/// The levels the failing agents raise the sky to: rain, then a storm.
const RAINING: f32 = 1.0;
const STORMING: f32 = 2.0;
/// How long a release's fireworks burst.
const SALUTE_MS: u64 = 60_000;
/// How long before now a reader still asks about: a drop on the glass shows by
/// the weather it began to fall in.
const LOOKBACK_MS: u64 = 30_000;
/// The turns of the sky a forecast keeps, from [`LOOKBACK_MS`] ago on.
const KNOTS: usize = 8;

/// A stretch of epoch ms, its end excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Window {
    from: u64,
    to: u64,
}

impl Window {
    fn holds(self, ms: u64) -> bool {
        (self.from..self.to).contains(&ms)
    }
}

/// Where the failures' weather turns: from here it moves evenly to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Knot {
    at: u64,
    /// How far from the clock's weather: 0 is it, then [`RAINING`] and
    /// [`STORMING`].
    level: f32,
    /// The weather of the clock's it leaves or returns to.
    calm: Weather,
}

/// The weather a frame shows and what the agents' work adds to it: an input of
/// [`Sky::at`](super::Sky::at), which a policy alone is one of too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Forecast {
    policy: WeatherPolicy,
    /// The turns in time order, those there are first.
    turns: [Option<Knot>; KNOTS],
    salute: Option<Window>,
}

impl From<WeatherPolicy> for Forecast {
    fn from(policy: WeatherPolicy) -> Self {
        Self {
            policy,
            turns: [None; KNOTS],
            salute: None,
        }
    }
}

impl Forecast {
    /// `policy`'s weather with what `signals` do to it round `now`.
    ///
    /// The whole office's signals count, whatever floor is shown: a slide
    /// between two floors would else show two skies over one city, and a storm
    /// would break off as the agent whose run failed leaves.
    pub(crate) fn of(policy: WeatherPolicy, signals: &Signals, now: SystemTime) -> Self {
        let now = epoch_ms(now);
        let salute = (signals.wins.iter())
            .filter(|win| win.kind == WinKind::Release && win.at_ms <= now)
            .map(|win| win.at_ms)
            .max()
            .map(|from| Window {
                from,
                to: from + SALUTE_MS,
            });
        let all = turns(policy, &failures(signals, now), salute);
        let first = (all.iter())
            .rposition(|knot| knot.at + LOOKBACK_MS <= now)
            .unwrap_or(0);
        Self {
            policy,
            turns: std::array::from_fn(|i| all.get(first + i).copied()),
            salute,
        }
    }

    /// The weather `ms` after the Unix epoch.
    pub(crate) fn weather_at_ms(self, ms: u64) -> WeatherMix {
        let clock = self.policy.weather_at_ms(ms);
        let mut known = self.turns.into_iter().flatten().rev();
        let mut next: Option<Knot> = None;
        let turn = known.find(|knot| {
            let begun = knot.at <= ms;
            if !begun {
                next = Some(*knot);
            }
            begun
        });
        let Some(turn) = turn else {
            return clock;
        };
        let level = next.map_or(turn.level, |next| {
            let on = (ms - turn.at) as f32 / (next.at - turn.at) as f32;
            turn.level + (next.level - turn.level) * on
        });
        if level >= RAINING {
            WeatherMix::toward(Weather::Rain, Weather::Storm, level - RAINING)
        } else if level > SETTLE {
            let share = (level - SETTLE) / (RAINING - SETTLE);
            WeatherMix::toward(turn.calm, Weather::Rain, share)
        } else {
            clock.settling(turn.calm, level / SETTLE)
        }
    }

    /// Whether a release's fireworks open a burst at `ms`.
    pub(crate) fn salutes(self, ms: u64) -> bool {
        self.salute.is_some_and(|salute| salute.holds(ms))
    }

    /// Whether a release's fireworks may still be in the sky at `ms`: its last
    /// burst burns out past the window it opened in.
    pub(crate) fn salute_shows(self, ms: u64) -> bool {
        self.salute.is_some_and(|salute| {
            Window {
                to: salute.to + super::fireworks::BURST_MS,
                ..salute
            }
            .holds(ms)
        })
    }
}

/// When each agent's last ended test run was a failed one still told: from its
/// end to the agent's next, or until the sky must turn back to be clear in
/// time. The runs that ended by `now` alone.
fn failures(signals: &Signals, now: u64) -> Vec<Window> {
    let mut ends: BTreeMap<AgentId, Vec<(u64, bool)>> = BTreeMap::new();
    for run in signals.runs.iter().filter(|run| run.kind == RunKind::Test) {
        if let Some(end) = run.ended.filter(|end| end.at_ms <= now) {
            let agents = ends.entry(run.agent).or_default();
            agents.push((end.at_ms, end.passed));
        }
    }
    let mut failures = Vec::new();
    for ends in ends.values_mut() {
        ends.sort_unstable();
        for (i, &(from, passed)) in ends.iter().enumerate() {
            let told = from + FAILURE_MS - EASE_MS;
            let to = ends.get(i + 1).map_or(told, |&(next, _)| told.min(next));
            if !passed {
                failures.push(Window { from, to });
            }
        }
    }
    failures
}

/// The sky's turns under `failures`, none told while `salute` lasts.
fn turns(policy: WeatherPolicy, failures: &[Window], salute: Option<Window>) -> Vec<Knot> {
    let mut changes: Vec<u64> = (failures.iter())
        .chain(&salute)
        .flat_map(|window| [window.from, window.to])
        .collect();
    changes.sort_unstable();
    changes.dedup();
    let aim = |ms: u64| {
        let failing = failures.iter().filter(|window| window.holds(ms)).count();
        match failing {
            _ if salute.is_some_and(|salute| salute.holds(ms)) => 0.0,
            0 => 0.0,
            1 => RAINING,
            _ => STORMING,
        }
    };
    let mut knots: Vec<Knot> = Vec::new();
    let mut level: f32 = 0.0;
    let clock_at = |ms: u64| policy.weather_at_ms(ms).leading();
    for (i, &change) in changes.iter().enumerate() {
        let until = changes.get(i + 1).copied().unwrap_or(u64::MAX);
        let (mut at, aim) = (change, aim(change));
        // A leg at a time, each to the next whole level or as far as it gets.
        while at < until && level != aim {
            let calm = match knots.last() {
                _ if level == 0.0 => clock_at(at),
                _ if level == RAINING && aim < level => clock_at(at + EASE_MS),
                Some(knot) => knot.calm,
                None => clock_at(at),
            };
            knots.push(Knot { at, level, calm });
            let whole = if aim > level {
                level.floor() + 1.0
            } else {
                level.ceil() - 1.0
            };
            let takes = ((whole - level).abs() * EASE_MS as f32).round() as u64;
            if at + takes <= until {
                (at, level) = (at + takes.max(1), whole);
            } else {
                let share = (until - at) as f32 / takes as f32;
                (at, level) = (until, level + (whole - level) * share);
            }
        }
        // It holds there until the next change.
        if let Some(calm) = knots.last().map(|knot| knot.calm) {
            knots.push(Knot { at, level, calm });
        }
    }
    knots
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pixtuoid_core::signals::{Run, RunEnd, Win};

    use super::*;
    use crate::anim::Motion;
    use crate::sky::{Element, Sky, TRANSITION_MS, WEATHER_CYCLE_MS};

    /// A slot's start, so the clock's own weather holds round it.
    const T0: u64 = 2_900_000 * WEATHER_CYCLE_MS;
    const CLEAR: WeatherPolicy = WeatherPolicy::Forced(Weather::Clear);

    fn test_run(who: &str, at_ms: u64, passed: bool) -> Run {
        Run {
            id: at_ms,
            agent: AgentId::from_transcript_path(who),
            kind: RunKind::Test,
            started_ms: at_ms - 1,
            ended: Some(RunEnd { at_ms, passed }),
            label: String::new(),
        }
    }

    fn ran(runs: Vec<Run>) -> Signals {
        Signals {
            runs,
            ..Default::default()
        }
    }

    fn win(kind: WinKind, at_ms: u64) -> Win {
        Win {
            id: at_ms,
            project: String::new(),
            kind,
            at_ms,
            title: String::new(),
        }
    }

    fn at(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
    }

    fn mix_at(signals: &Signals, policy: WeatherPolicy, ms: u64) -> WeatherMix {
        Forecast::of(policy, signals, at(ms)).weather_at_ms(ms)
    }

    /// The one weather that falls at `ms` over a clear clock, `None` mid-ease.
    fn falls(signals: &Signals, ms: u64) -> Option<Weather> {
        let mix = mix_at(signals, CLEAR, ms);
        Weather::ALL
            .into_iter()
            .find(|&w| Element::ALL.iter().all(|&e| mix.share(e, w) == 1.0))
    }

    #[test]
    fn one_failing_agent_brings_rain_that_ends_by_itself() {
        let failed = ran(vec![test_run("/a", T0, false)]);
        for (ms, want) in [
            (T0, Weather::Clear),
            (T0 + EASE_MS, Weather::Rain),
            (T0 + FAILURE_MS - EASE_MS, Weather::Rain),
            (T0 + FAILURE_MS, Weather::Clear),
        ] {
            assert_eq!(falls(&failed, ms), Some(want), "{} in", ms - T0);
        }
        let again = ran(vec![
            test_run("/a", T0, false),
            test_run("/a", T0 + 1, false),
        ]);
        assert_eq!(
            falls(&again, T0 + FAILURE_MS / 2),
            Some(Weather::Rain),
            "one agent failing twice is still one"
        );
        let passed = ran(vec![test_run("/a", T0, true)]);
        assert_eq!(falls(&passed, T0 + FAILURE_MS / 2), Some(Weather::Clear));
    }

    #[test]
    fn two_failing_agents_bring_the_storm() {
        let failed = ran(vec![test_run("/a", T0, false), test_run("/b", T0, false)]);
        assert_eq!(falls(&failed, T0 + 2 * EASE_MS), Some(Weather::Storm));
        assert_eq!(
            falls(&failed, T0 + FAILURE_MS + EASE_MS),
            Some(Weather::Clear)
        );
    }

    #[test]
    fn a_pass_clears_its_agents_share_early() {
        let mended = T0 + 3 * EASE_MS;
        let runs = ran(vec![
            test_run("/a", T0, false),
            test_run("/b", T0, false),
            test_run("/b", mended, true),
        ]);
        assert_eq!(falls(&runs, mended), Some(Weather::Storm));
        assert_eq!(falls(&runs, mended + EASE_MS), Some(Weather::Rain));
        let alone = ran(vec![
            test_run("/a", T0, false),
            test_run("/a", mended, true),
        ]);
        assert_eq!(falls(&alone, mended + EASE_MS), Some(Weather::Clear));
    }

    /// Every element eases, whatever the clock's own weather does under it and
    /// wherever a failure or a pass turns it: no beat of it jumps.
    #[test]
    fn the_weather_never_jumps() {
        const STEP_MS: u64 = 125;
        const JUMP: f32 = 0.05;
        // Starts before, across and after the clock's own transitions.
        for start in (0..WEATHER_CYCLE_MS).step_by(TRANSITION_MS as usize / 4) {
            let from = T0 + start;
            let signals = ran(vec![
                test_run("/a", from, false),
                test_run("/b", from + EASE_MS / 2, false),
                test_run("/b", from + EASE_MS, true),
                test_run("/c", from + FAILURE_MS / 2, false),
            ]);
            let shares = |ms: u64| {
                let mix = mix_at(&signals, WeatherPolicy::Clock, ms);
                Weather::ALL.map(|w| Element::ALL.map(|e| mix.share(e, w)))
            };
            let mut was = shares(from - STEP_MS);
            for ms in (from..from + 2 * FAILURE_MS).step_by(STEP_MS as usize) {
                let now = shares(ms);
                for (a, b) in was.iter().flatten().zip(now.iter().flatten()) {
                    assert!((a - b).abs() < JUMP, "{start} + {}: {a} to {b}", ms - from);
                }
                was = now;
            }
        }
    }

    #[test]
    fn a_release_beats_the_rain() {
        let released = T0 + FAILURE_MS / 2;
        let signals = Signals {
            runs: vec![
                test_run("/a", T0, false),
                test_run("/b", released + 1, false),
            ],
            wins: vec![win(WinKind::Release, released)],
            ..Default::default()
        };
        assert_eq!(falls(&signals, released), Some(Weather::Rain));
        assert_eq!(
            falls(&signals, released + EASE_MS),
            Some(Weather::Clear),
            "it gives way"
        );
        assert_eq!(
            falls(&signals, released + SALUTE_MS + EASE_MS),
            Some(Weather::Rain),
            "the failure under the fireworks shows after them"
        );
        assert_eq!(
            falls(&signals, released + FAILURE_MS + 1),
            Some(Weather::Clear)
        );
    }

    #[test]
    fn a_release_lights_fireworks_that_end_by_themselves() {
        let bursting = |kind, ms| {
            let signals = Signals {
                wins: vec![win(kind, T0)],
                ..Default::default()
            };
            let forecast = Forecast::of(CLEAR, &signals, at(ms));
            let sky = Sky::at(Motion::Full.timing(at(ms)), forecast);
            sky.bursts().iter().any(Option::is_some)
        };
        let beats = |from: u64, to: u64| (from..to).step_by(125);
        assert!(beats(T0, T0 + SALUTE_MS).any(|ms| bursting(WinKind::Release, ms)));
        assert!(!beats(T0 - SALUTE_MS, T0).any(|ms| bursting(WinKind::Release, ms)));
        let over = T0 + SALUTE_MS + crate::sky::fireworks::BURST_MS;
        assert!(!beats(over, over + SALUTE_MS).any(|ms| bursting(WinKind::Release, ms)));
        assert!(!beats(T0, T0 + SALUTE_MS).any(|ms| bursting(WinKind::Merge, ms)));
    }
}
