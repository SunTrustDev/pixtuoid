use super::*;
use crate::signals::RunKind;
use crate::signals::commands::steps;

const LEAD_ID: &str = "s";
const START: u64 = 1_800_000_000_000;

fn id(name: &str) -> AgentId {
    AgentId::from_parts("omp", name)
}

/// An office of one session, a lead and its helpers, whose notes come with
/// ids of their own.
struct Rig {
    fold: Fold,
    entry: u64,
    now: u64,
}

impl Rig {
    fn new(helpers: &[&str]) -> Self {
        let mut rig = Self {
            fold: Fold::new(|cwd| cwd.file_name()?.to_str().map(Arc::from)),
            entry: 0,
            now: START,
        };
        rig.meet(LEAD_ID, None);
        for helper in helpers {
            rig.meet(helper, Some(LEAD_ID));
        }
        rig
    }

    fn meet(&mut self, name: &str, lead: Option<&str>) {
        self.fold.meet(Who {
            id: id(name),
            lead: id(lead.unwrap_or(name)),
            parent: lead.map(id),
            name: name.to_owned(),
            label: name.to_owned(),
        });
        self.note(
            name,
            What::Opened {
                cwd: "/w/app".into(),
            },
        );
    }

    fn note(&mut self, name: &str, what: What) {
        self.entry += 1;
        self.now += SECOND;
        let note = Note {
            at_ms: self.now,
            id: self.entry,
            what,
        };
        self.fold.apply(id(name), note);
    }

    fn turn(&mut self, name: &str, calls: Vec<(&str, Tool)>) {
        let calls = calls.into_iter().map(|(call, tool)| Call {
            key: key(call),
            tool,
        });
        let what = What::Turn {
            calls: calls.collect(),
            tokens: 100,
            rests: false,
        };
        self.note(name, what);
    }

    fn rest(&mut self, name: &str) {
        let what = What::Turn {
            calls: Vec::new(),
            tokens: 100,
            rests: true,
        };
        self.note(name, what);
    }

    fn ended(&mut self, name: &str, call: &str, end: End) {
        let call = key(call);
        self.note(name, What::Ended { call, end });
    }

    /// `script` run to its end by `name`, as `outcome`.
    fn ran(&mut self, name: &str, script: &str, outcome: Outcome, error: Option<&str>) {
        let call = format!("c{}", self.entry);
        self.turn(name, vec![(&call, Tool::Script(Some(steps(script))))]);
        let verdict = Verdict {
            outcome,
            error: error.map(str::to_owned),
            ..Verdict::default()
        };
        self.ended(name, &call, End::Done(Box::new(verdict)));
    }

    fn passes(&mut self, name: &str, script: &str) {
        self.ran(name, script, Outcome::Passed, None);
    }

    fn after(&mut self, ms: u64) -> Signals {
        self.now += ms;
        self.fold.signals(self.now)
    }

    fn wait(&mut self, name: &str, ms: u64) -> Option<Wait> {
        self.after(ms).agents.remove(&id(name))?.wait
    }
}

fn job(name: &str, state: JobState, helper: bool) -> Job {
    Job {
        key: key(name),
        state,
        helper: helper.then(|| name.to_owned()),
    }
}

#[test]
fn a_wait_with_nothing_to_come_is_idle_once_it_lasts() {
    let mut rig = Rig::new(&[]);
    rig.turn(LEAD_ID, vec![("w", Tool::Wait)]);
    let since = rig.now;
    let early = rig.wait(LEAD_ID, MINUTE).expect("a wait");
    assert!(!early.idle, "a minute is no news");
    let late = rig.wait(LEAD_ID, IDLE_AFTER).expect("a wait");
    assert!(late.idle);
    assert_eq!((late.kind, late.since_ms), (WaitKind::Agent, since));
}

/// omp ends a wait nobody answers after a few minutes, and the agent waits again.
#[test]
fn waits_that_come_to_nothing_are_one() {
    let mut rig = Rig::new(&[]);
    let nothing = || End::Waited {
        idle: true,
        jobs: Vec::new(),
    };
    rig.turn(LEAD_ID, vec![("w1", Tool::Wait)]);
    let since = rig.now;
    rig.after(3 * MINUTE);
    rig.ended(LEAD_ID, "w1", nothing());
    rig.turn(LEAD_ID, vec![("w2", Tool::Wait)]);
    let wait = rig.wait(LEAD_ID, 3 * MINUTE).expect("a wait");
    assert_eq!((wait.since_ms, wait.idle), (since, true));
    // Work in between makes the next a wait of its own.
    rig.ended(LEAD_ID, "w2", nothing());
    rig.passes(LEAD_ID, "python make.py");
    assert_eq!(rig.wait(LEAD_ID, 0), None);
}

#[test]
fn a_long_build_is_no_idle_wait() {
    let mut rig = Rig::new(&[]);
    rig.turn(
        LEAD_ID,
        vec![("b", Tool::Script(Some(steps("cargo build"))))],
    );
    rig.ended(
        LEAD_ID,
        "b",
        End::Background(vec![job("j", JobState::Running, false)]),
    );
    rig.turn(LEAD_ID, vec![("w", Tool::Wait)]);
    let wait = rig.wait(LEAD_ID, 2 * HOUR).expect("a wait");
    assert_eq!((wait.kind, wait.idle), (WaitKind::Job, false));
    assert_eq!(rig.after(0).runs.len(), 1, "it still runs");
}

#[test]
fn a_lead_waits_honestly_only_while_a_helper_works() {
    let mut rig = Rig::new(&["Alpha"]);
    rig.turn(LEAD_ID, vec![("t", Tool::Other)]);
    rig.ended(
        LEAD_ID,
        "t",
        End::Background(vec![job("Alpha", JobState::Running, true)]),
    );
    rig.turn(
        "Alpha",
        vec![("b", Tool::Script(Some(steps("cargo test"))))],
    );
    rig.turn(LEAD_ID, vec![("w", Tool::Wait)]);
    let wait = rig.wait(LEAD_ID, HOUR).expect("a wait");
    assert_eq!((wait.kind, wait.idle), (WaitKind::Agent, false));
    // Each waits for the other now, so neither will ever hear.
    rig.ended("Alpha", "b", End::Done(Box::default()));
    rig.turn("Alpha", vec![("w", Tool::Wait)]);
    assert!(rig.wait(LEAD_ID, HOUR).expect("a wait").idle);
    assert!(rig.wait("Alpha", 0).expect("a wait").idle);
}

#[test]
fn an_answer_is_owed_while_the_one_asked_works() {
    let mut rig = Rig::new(&["Alpha", "Beta"]);
    rig.rest(LEAD_ID);
    rig.turn("Beta", vec![("b", Tool::Script(Some(steps("cargo test"))))]);
    rig.turn("Alpha", vec![("m", Tool::Tell("beta".into()))]);
    rig.ended("Alpha", "m", End::Done(Box::default()));
    rig.turn("Alpha", vec![("w", Tool::Wait)]);
    assert!(!rig.wait("Alpha", HOUR).expect("a wait").idle);
    // Beta ends its turn without a word: the answer never comes.
    rig.rest("Beta");
    assert!(rig.wait("Alpha", 0).expect("a wait").idle);
}

/// The lead can have told it to stand by, which nothing here can tell.
#[test]
fn a_helper_standing_by_is_given_longer_while_its_lead_works() {
    let mut rig = Rig::new(&["Alpha"]);
    rig.turn(
        LEAD_ID,
        vec![("b", Tool::Script(Some(steps("cargo test"))))],
    );
    rig.turn("Alpha", vec![("w", Tool::Wait)]);
    assert!(!rig.wait("Alpha", 2 * IDLE_AFTER).expect("a wait").idle);
    assert!(rig.wait("Alpha", STANDING_BY).expect("a wait").idle);
}

#[test]
fn a_question_waits_for_the_user_and_is_never_idle() {
    let mut rig = Rig::new(&[]);
    rig.turn(LEAD_ID, vec![("q", Tool::Ask)]);
    let wait = rig.wait(LEAD_ID, 8 * HOUR).expect("a wait");
    assert_eq!((wait.kind, wait.idle), (WaitKind::User, false));
    rig.ended(LEAD_ID, "q", End::Done(Box::default()));
    assert_eq!(rig.wait(LEAD_ID, 0), None);
}

#[test]
fn a_message_outside_the_session_is_no_talk_but_can_be_answered() {
    let mut rig = Rig::new(&["Alpha"]);
    rig.turn(LEAD_ID, vec![("m", Tool::Tell("48213".into()))]);
    rig.ended(LEAD_ID, "m", End::Done(Box::default()));
    rig.turn(LEAD_ID, vec![("w", Tool::Wait)]);
    assert!(!rig.wait(LEAD_ID, 2 * IDLE_AFTER).expect("a wait").idle);
    let heard = |from: &str| What::Heard {
        from: from.to_owned(),
        text: "done".into(),
    };
    rig.note(LEAD_ID, heard("48213"));
    assert_eq!(rig.after(0).talks, []);
    rig.note(LEAD_ID, heard("Alpha"));
    rig.note("Alpha", heard("Main"));
    let pairs: Vec<_> = (rig.after(0).talks.iter())
        .map(|t| (t.from, t.to))
        .collect();
    assert_eq!(
        pairs,
        [(id("Alpha"), id(LEAD_ID)), (id(LEAD_ID), id("Alpha"))]
    );
    assert_eq!(rig.after(TALK_SHOWN).talks, []);
}

#[test]
fn two_real_failures_show_and_the_same_ones_success_clears_them() {
    let failing = |rig: &mut Rig| {
        let mut agents = rig.after(0).agents;
        agents
            .remove(&id(LEAD_ID))
            .and_then(|a| a.failing)
            .map(|f| f.times)
    };
    let mut rig = Rig::new(&[]);
    rig.ran(LEAD_ID, "cargo test", Outcome::Failed, None);
    assert_eq!(failing(&mut rig), None, "one is no streak");
    // Looking around between them neither counts nor clears.
    rig.ran(LEAD_ID, "grep -rn nothing src", Outcome::Failed, None);
    rig.passes(LEAD_ID, "ls src");
    assert_eq!(
        failing(&mut rig),
        None,
        "a grep that finds nothing is no failure"
    );
    rig.ran(LEAD_ID, "cargo test", Outcome::Failed, None);
    assert_eq!(failing(&mut rig), Some(2));
    rig.rest(LEAD_ID);
    assert_eq!(failing(&mut rig), None, "it is done");
    rig.note(LEAD_ID, What::Prompted);
    assert_eq!(failing(&mut rig), Some(2));
    rig.passes(LEAD_ID, "cargo test");
    assert_eq!(failing(&mut rig), None);
    // A refusal, or an edit that didn't apply, says nothing of a program.
    for _ in 0..3 {
        rig.ran(LEAD_ID, "cargo test", Outcome::Unknown, None);
        rig.turn(LEAD_ID, vec![("e", Tool::Other)]);
        rig.ended(LEAD_ID, "e", End::Done(Box::default()));
    }
    assert_eq!(failing(&mut rig), None);
    assert_eq!(rig.after(0).runs.len(), 3, "a refused run never ran");
}

#[test]
fn a_run_shows_from_its_start_and_a_while_past_its_end() {
    let mut rig = Rig::new(&[]);
    let tool = || Tool::Script(Some(steps("cd /w && cargo test -p shop")));
    rig.turn(LEAD_ID, vec![("b", tool())]);
    let started = rig.after(0).runs.remove(0);
    assert_eq!((started.kind, started.ended), (RunKind::Test, None));
    // omp's own start, with the command cut short, adds nothing.
    let cut = Call {
        key: key("b"),
        tool: Tool::Script(None),
    };
    rig.note(LEAD_ID, What::Began(cut));
    rig.ended(
        LEAD_ID,
        "b",
        End::Background(vec![job("j", JobState::Running, false)]),
    );
    let verdict = Verdict {
        outcome: Outcome::Failed,
        ..Verdict::default()
    };
    let settled = What::Settled {
        call: key("b"),
        verdict: Box::new(verdict),
    };
    rig.note(LEAD_ID, settled);
    let ended = rig.after(0).runs.remove(0);
    assert_eq!(
        (ended.id, ended.label.as_str()),
        (started.id, "cargo test -p shop")
    );
    assert_eq!(ended.ended.map(|end| end.passed), Some(false));
    assert_eq!(rig.after(RUN_SHOWN).runs, []);
}

/// omp can write a turn after its calls began, and even after they ended.
#[test]
fn a_turn_written_late_reopens_nothing() {
    let mut rig = Rig::new(&[]);
    let wait = || Call {
        key: key("w"),
        tool: Tool::Wait,
    };
    rig.note(LEAD_ID, What::Began(wait()));
    assert!(rig.wait(LEAD_ID, 0).is_some());
    let came = End::Waited {
        idle: false,
        jobs: Vec::new(),
    };
    rig.ended(LEAD_ID, "w", came);
    rig.turn(LEAD_ID, vec![("w", Tool::Wait)]);
    assert_eq!(rig.wait(LEAD_ID, 0), None);
}

#[test]
fn a_run_whose_process_went_is_forgotten() {
    let mut rig = Rig::new(&[]);
    rig.turn(
        LEAD_ID,
        vec![("b", Tool::Script(Some(steps("cargo test"))))],
    );
    rig.note(LEAD_ID, What::Exited);
    let signals = rig.after(0);
    assert_eq!((signals.runs, signals.agents.len()), (Vec::new(), 0));
}

#[test]
fn a_push_a_merge_and_a_version_are_told_apart() {
    let mut rig = Rig::new(&["Alpha"]);
    rig.passes(LEAD_ID, "git commit -m 'Fix the till'");
    rig.passes("Alpha", "git push -q origin fix/till");
    rig.passes(LEAD_ID, "git push -q origin fix/till");
    rig.passes(
        LEAD_ID,
        "git merge --no-ff fix/till && git push origin main",
    );
    rig.passes(LEAD_ID, "git tag v1.2.0 && git push --tags");
    rig.ran(LEAD_ID, "git push", Outcome::Failed, None);
    rig.passes(LEAD_ID, "git merge origin/main");
    let wins = rig.after(0).wins;
    let told: Vec<_> = wins.iter().map(|w| (w.kind, w.title.as_str())).collect();
    assert_eq!(
        told,
        [
            (WinKind::Push, "fix/till"),
            (WinKind::Push, "Fix the till"),
            (WinKind::Merge, "fix/till"),
            (WinKind::Release, "v1.2.0"),
        ]
    );
    assert!(wins.iter().all(|w| w.project == "app"));
    assert_eq!(rig.after(WIN_SHOWN).wins, []);
}

#[test]
fn a_failure_met_three_times_is_a_bug_until_the_same_run_passes() {
    let mut rig = Rig::new(&["Alpha"]);
    let bug = |rig: &mut Rig, ms: u64| rig.after(ms).projects.remove("app").and_then(|p| p.bug);
    let fail = |rig: &mut Rig, name: &str, error: &str| {
        rig.ran(name, "cargo test -p shop", Outcome::Failed, Some(error));
    };
    fail(&mut rig, LEAD_ID, "src/a.rs:10: error: no till");
    fail(&mut rig, "Alpha", "/w/src/a.rs:12: error: no till");
    fail(&mut rig, LEAD_ID, "error: something else");
    assert_eq!(bug(&mut rig, 0), None);
    fail(&mut rig, LEAD_ID, "src/a.rs:9: error: no till");
    let met = bug(&mut rig, 0).expect("a bug");
    assert_eq!((met.tries, met.beaten_ms), (3, None));
    rig.passes(LEAD_ID, "cargo test -p other");
    rig.passes(LEAD_ID, "cargo build");
    assert_eq!(
        bug(&mut rig, 0),
        Some(met.clone()),
        "another run proves nothing"
    );
    rig.passes("Alpha", "cargo test -q -p shop");
    let beaten = bug(&mut rig, 0).expect("a bug");
    assert_eq!((beaten.id, beaten.beaten_ms.is_some()), (met.id, true));
    assert_eq!(bug(&mut rig, RUN_SHOWN), None);
}

#[test]
fn a_level_says_when_it_grew_and_never_shrinks() {
    let mut rig = Rig::new(&[]);
    rig.fold.grow("app", 2, None);
    let project = |rig: &mut Rig| rig.after(0).projects.remove("app").expect("a project");
    assert_eq!(
        (project(&mut rig).level, project(&mut rig).grown_ms),
        (2, None)
    );
    rig.fold.grow("app", 1, Some(5));
    assert_eq!(
        (project(&mut rig).level, project(&mut rig).grown_ms),
        (2, None)
    );
    rig.fold.grow("app", 3, Some(5));
    assert_eq!(
        (project(&mut rig).level, project(&mut rig).grown_ms),
        (3, Some(5))
    );
}

#[test]
fn strain_follows_the_last_minutes() {
    let mut rig = Rig::new(&[]);
    for n in 0..60 {
        let call = format!("c{n}");
        rig.turn(LEAD_ID, vec![(&call, Tool::Other)]);
        rig.ended(LEAD_ID, &call, End::Done(Box::default()));
    }
    let strain = |s: Signals| s.agents.get(&id(LEAD_ID)).map_or(0, |a| a.strain);
    assert!(strain(rig.after(0)) >= 50);
    assert_eq!(strain(rig.after(STRAIN_WINDOW)), 0);
}

#[test]
fn a_session_is_done_once_its_lead_and_every_helper_rest() {
    let mut rig = Rig::new(&["Alpha"]);
    let done = |rig: &mut Rig, ms| {
        let mut signals = rig.after(ms);
        assert_eq!(
            signals.agents.remove(&id("Alpha")).and_then(|a| a.done_ms),
            None
        );
        signals.agents.remove(&id(LEAD_ID)).and_then(|a| a.done_ms)
    };
    rig.turn(
        "Alpha",
        vec![("b", Tool::Script(Some(steps("cargo test"))))],
    );
    rig.rest(LEAD_ID);
    assert_eq!(done(&mut rig, MINUTE), None, "a helper still works");
    rig.ended("Alpha", "b", End::Done(Box::default()));
    rig.rest("Alpha");
    let since = rig.now;
    assert_eq!(done(&mut rig, HOUR), Some(since));
    assert_eq!(done(&mut rig, DONE_SHOWN), None, "left for good");
    rig.note(LEAD_ID, What::Prompted);
    assert_eq!(done(&mut rig, 0), None);
    rig.rest(LEAD_ID);
    assert_eq!(done(&mut rig, 0), Some(rig.now));
}

#[test]
fn a_session_with_a_job_to_come_is_not_done() {
    let mut rig = Rig::new(&[]);
    rig.turn(
        LEAD_ID,
        vec![("b", Tool::Script(Some(steps("cargo build"))))],
    );
    rig.ended(
        LEAD_ID,
        "b",
        End::Background(vec![job("j", JobState::Running, false)]),
    );
    rig.rest(LEAD_ID);
    let lead = rig.after(HOUR).agents.remove(&id(LEAD_ID));
    assert_eq!(lead.and_then(|a| a.done_ms), None);
}

#[test]
fn a_leads_task_is_its_plans_item_else_its_title() {
    let mut rig = Rig::new(&["Alpha"]);
    let task = |rig: &mut Rig, name: &str| {
        let lead = rig.after(0).agents.remove(&id(name));
        lead.and_then(|agent| agent.task)
    };
    assert_eq!(task(&mut rig, LEAD_ID), None);
    rig.note(
        LEAD_ID,
        What::Titled("\u{f121} UNITY: Fly the ships: again".into()),
    );
    assert_eq!(
        task(&mut rig, LEAD_ID).as_deref(),
        Some("Fly the ships: again")
    );
    rig.turn(LEAD_ID, vec![("p", Tool::Other)]);
    rig.ended(LEAD_ID, "p", End::Planned(Some("Land\nthem".into())));
    assert_eq!(task(&mut rig, LEAD_ID).as_deref(), Some("Land them"));
    assert_eq!(task(&mut rig, "Alpha"), None);
    rig.ended(LEAD_ID, "p", End::Planned(None));
    assert_eq!(
        task(&mut rig, LEAD_ID).as_deref(),
        Some("Fly the ships: again")
    );
    rig.note(LEAD_ID, What::Titled("Note: this".into()));
    assert_eq!(task(&mut rig, LEAD_ID).as_deref(), Some("Note: this"));
}

#[test]
fn a_plan_a_search_and_a_push_are_deeds_for_a_while() {
    let mut rig = Rig::new(&[]);
    let deed = |rig: &mut Rig, ms| {
        let lead = rig.after(ms).agents.remove(&id(LEAD_ID));
        lead.and_then(|agent| agent.deed).map(|deed| deed.kind)
    };
    rig.turn(LEAD_ID, vec![("p", Tool::Plan)]);
    assert_eq!(deed(&mut rig, 0), Some(DeedKind::Plan));
    rig.turn(LEAD_ID, vec![("r", Tool::Research)]);
    assert_eq!(deed(&mut rig, 0), Some(DeedKind::Research));
    assert_eq!(deed(&mut rig, DEED_SHOWN), None);
    rig.passes(LEAD_ID, "git push origin main");
    assert_eq!(deed(&mut rig, 0), Some(DeedKind::Ship));
}
