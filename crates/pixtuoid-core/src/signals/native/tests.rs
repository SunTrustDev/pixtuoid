use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

use super::*;
use crate::signals::{Doing, WaitKind, day};

const SESSION: &str = "2026-01-02T03-04-05-000Z_0197f0aa-0000-7000-8000-000000000001";
/// 2026-01-02T03:04:05Z.
const START: u64 = 1_767_323_045_000;

fn named(cwd: &Path) -> Option<Arc<str>> {
    cwd.file_name()?.to_str().map(Arc::from)
}

fn stamp_at(ms: u64) -> String {
    let at = jiff::Timestamp::from_millisecond(i64::try_from(ms).unwrap()).unwrap();
    format!("{at:.3}")
}

fn opened() -> String {
    format!(
        "{{\"type\":\"title\",\"title\":\"\"}}\n{{\"type\":\"session\",\"id\":\"s\",\"timestamp\":\"{}\",\"cwd\":\"/w/app\"}}\n",
        stamp_at(START)
    )
}

fn heard(entry: u32, at: u64, text: &str) -> String {
    format!(
        "{{\"type\":\"custom_message\",\"customType\":\"irc:incoming\",\"details\":{{\"from\":\"Main\",\"message\":\"{text}\"}},\"id\":\"{entry:08x}\",\"timestamp\":\"{}\"}}\n",
        stamp_at(at)
    )
}

struct Folder {
    dir: tempfile::TempDir,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("-w-app").join(SESSION)).unwrap();
        let folder = Self { dir };
        std::fs::write(folder.lead(), opened()).unwrap();
        folder
    }

    fn roots(&self) -> Vec<PathBuf> {
        vec![self.dir.path().to_owned()]
    }

    fn lead(&self) -> PathBuf {
        self.dir
            .path()
            .join("-w-app")
            .join(format!("{SESSION}.jsonl"))
    }

    fn helper(&self) -> PathBuf {
        self.dir
            .path()
            .join("-w-app")
            .join(SESSION)
            .join("Alpha.jsonl")
    }
}

fn append(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

fn texts(office: &mut Office, now: u64) -> Vec<String> {
    office
        .fold
        .signals(now)
        .talks
        .into_iter()
        .map(|talk| talk.text)
        .collect()
}

#[test]
fn appended_lines_are_read_once_whole() {
    let folder = Folder::new();
    append(
        &folder.helper(),
        &(opened() + &heard(1, START + 1000, "one")),
    );
    let now = START + 5000;
    let mut office = Office::seeded(&folder.roots(), named, now);
    assert_eq!(texts(&mut office, now), ["one"]);
    let two = heard(2, START + 2000, "two");
    let (start, rest) = two.split_at(60);
    append(&folder.helper(), start);
    office.read([folder.helper()].into_iter(), now);
    assert_eq!(texts(&mut office, now), ["one"], "half a line says nothing");
    append(&folder.helper(), rest);
    office.read([folder.helper()].into_iter(), now);
    office.read([folder.helper()].into_iter(), now);
    assert_eq!(texts(&mut office, now), ["one", "two"]);
}

#[test]
fn a_file_written_anew_and_shorter_is_not_told_twice() {
    let folder = Folder::new();
    let one = heard(1, START + 1000, "one");
    append(
        &folder.helper(),
        &(opened() + &"x".repeat(5000) + "\n" + &one),
    );
    let now = START + 5000;
    let mut office = Office::seeded(&folder.roots(), named, now);
    let two = heard(2, START + 2000, "two");
    std::fs::write(folder.helper(), opened() + &one + &two).unwrap();
    office.read([folder.helper()].into_iter(), now);
    assert_eq!(texts(&mut office, now), ["one", "two"]);
}

#[test]
fn a_file_can_come_and_go() {
    let folder = Folder::new();
    let now = START + 5000;
    let mut office = Office::seeded(&folder.roots(), named, now);
    append(
        &folder.helper(),
        &(opened() + &heard(1, START + 1000, "one")),
    );
    assert!(office.read([folder.helper()].into_iter(), now));
    std::fs::remove_file(folder.helper()).unwrap();
    office.read([folder.helper()].into_iter(), now);
    assert_eq!(texts(&mut office, now), ["one"]);
    assert_eq!(office.files.len(), 1, "the lead's");
}

/// The commit journal beside a session's helpers is no transcript.
#[test]
fn a_file_with_no_session_in_it_is_left_alone() {
    let folder = Folder::new();
    let journal = folder.helper().with_file_name("journal.jsonl");
    append(&journal, "{\"type\":\"change\",\"path\":\"x\"}\n");
    let mut office = Office::seeded(&folder.roots(), named, START);
    office.read([journal].into_iter(), START);
    assert_eq!((office.files.len(), office.refused.len()), (1, 1));
}

#[test]
fn a_long_file_is_entered_near_the_time_wanted() {
    let folder = Folder::new();
    let filler = "y".repeat(4000);
    let mut text = opened();
    for n in 0..2000u32 {
        let _ = write!(text, "{}", heard(n, START + u64::from(n) * 1000, &filler));
    }
    let path = folder.helper();
    std::fs::write(&path, &text).unwrap();
    let from = START + 1_500_000;
    let start = enter(&path, text.len() as u64, from).unwrap();
    assert!(start > text.len() as u64 / 2, "{start}");
    let mut times = Vec::new();
    read_notes(&path, start, from, 0, |note| times.push(note.at_ms)).unwrap();
    assert_eq!((times.first(), times.len()), (Some(&from), 500));
}

#[test]
fn a_line_past_the_cap_is_skipped_without_losing_the_next() {
    let folder = Folder::new();
    let huge = heard(1, START + 1000, &"z".repeat(LINE_MAX + 10));
    std::fs::write(
        folder.helper(),
        opened() + &huge + &heard(2, START + 2000, "two"),
    )
    .unwrap();
    let now = START + 5000;
    let mut office = Office::seeded(&folder.roots(), named, now);
    assert_eq!(texts(&mut office, now), ["two"]);
}

#[tokio::test]
async fn a_new_message_is_told_to_whoever_watches() {
    let folder = Folder::new();
    let now = now_ms();
    append(&folder.helper(), &opened());
    let roots = folder.roots();
    let (tx, mut rx) = watch::channel(Arc::default());
    let task = tokio::spawn(follow(Arc::new(move || roots.clone()), named, tx));
    append(&folder.helper(), &heard(1, now, "hello"));
    let told = rx.wait_for(|signals| signals.talks.iter().any(|talk| talk.text == "hello"));
    tokio::time::timeout(Duration::from_secs(20), told)
        .await
        .expect("in time")
        .expect("a watcher");
    drop(rx);
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("it ends with its last reader")
        .expect("without a panic");
}

/// This machine's own transcripts, read for real: counts alone, for they are
/// private.
#[test]
#[ignore = "reads this machine's transcripts"]
fn real_transcripts() {
    let begun = Instant::now();
    let roots = omp_roots();
    let found = find(&roots, week_start(now_ms()));
    println!(
        "walk: {} files of the week in {:?}",
        found.len(),
        begun.elapsed()
    );
    let begun = Instant::now();
    let mut office = Office::seeded(&roots, named, now_ms());
    println!(
        "seed: {} files in {:?}",
        office.files.len(),
        begun.elapsed()
    );
    report(&office.fold.signals(now_ms()));
    let mut busy = Duration::ZERO;
    let live = Duration::from_secs(30);
    let begun = Instant::now();
    while begun.elapsed() < live {
        std::thread::sleep(TICK);
        let step = Instant::now();
        office.read(std::iter::empty(), now_ms());
        std::hint::black_box(office.fold.signals(now_ms()));
        busy += step.elapsed();
    }
    let share = busy.as_secs_f64() / live.as_secs_f64() * 100.0;
    println!("live: {busy:?} busy in {live:?}, {share:.2}% of a core at most");
    let begun = Instant::now();
    let day = day(named, None);
    let took = begun.elapsed();
    let most = day.agents.iter().map(|agent| agent.spans.len()).max();
    println!(
        "day: {} agents, at most {most:?} spans, {} talks, {} runs, {} wins, {} bytes in {took:?}",
        day.agents.len(),
        day.talks.len(),
        day.runs.len(),
        day.wins.len(),
        serde_json::to_vec(&day).unwrap().len(),
    );
    let failed = day
        .runs
        .iter()
        .filter(|run| run.ended.is_some_and(|end| !end.passed))
        .count();
    let stuck = day
        .agents
        .iter()
        .flat_map(|agent| &agent.spans)
        .filter(|s| s.doing == Doing::Stuck);
    let minutes = stuck
        .clone()
        .map(|span| span.to_ms - span.from_ms)
        .sum::<u64>()
        / 60_000;
    println!(
        "day: {failed} runs failed, {} stretches stuck, {minutes} minutes",
        stuck.count()
    );
    replayed(&roots);
}

/// The last day minute by minute: how often each state came up, and how many of
/// the waits called idle a word ended after all.
fn replayed(roots: &[PathBuf]) {
    const MINUTE: u64 = 60 * 1000;
    let now = now_ms();
    let from = now - DAY;
    let (notes, files) = gather(&find(roots, from), from);
    let mut fold = Fold::new(named);
    let files: HashMap<_, _> = files
        .iter()
        .map(|file| (file.followed.who.id, file))
        .collect();
    let mut notes = notes.into_iter().peekable();
    let (mut waits, mut idle, mut failing) = (HashSet::new(), HashMap::new(), HashSet::new());
    let (mut bugs, mut beaten, mut answered) = (HashSet::new(), HashSet::new(), HashSet::new());
    for at in (from..now).step_by(usize::try_from(MINUTE).unwrap()) {
        while let Some((id, note)) = notes.next_if(|(_, note)| note.at_ms <= at) {
            if fold.agent(id).is_none() {
                files[&id].introduce(&mut fold);
            }
            fold.apply(id, note);
        }
        let signals = fold.signals(at);
        for talk in signals.talks.iter().filter(|talk| talk.at_ms > at - MINUTE) {
            if let Some((since, last)) = idle.get(&talk.to)
                && *last == at - MINUTE
            {
                answered.insert((talk.to, *since));
            }
        }
        for (id, agent) in &signals.agents {
            if let Some(wait) = &agent.wait {
                waits.insert((*id, wait.since_ms, wait.idle));
                if wait.idle {
                    idle.insert(*id, (wait.since_ms, at));
                }
            }
            failing.extend(
                agent
                    .failing
                    .as_ref()
                    .map(|failing| (*id, failing.since_ms)),
            );
        }
        for bug in signals
            .projects
            .values()
            .filter_map(|project| project.bug.as_ref())
        {
            bugs.insert(bug.id);
            beaten.extend(bug.beaten_ms.map(|_| bug.id));
        }
    }
    let idle = waits.iter().filter(|(.., idle)| *idle).count();
    println!(
        "replayed: {} waits seen, {idle} came to be idle, {} of these a word ended; {} failing, {} bugs, {} beaten",
        waits.len() - idle,
        answered.len(),
        failing.len(),
        bugs.len(),
        beaten.len(),
    );
}

fn report(signals: &Signals) {
    let waits = |kind: WaitKind| {
        let all = signals
            .agents
            .values()
            .filter_map(|agent| agent.wait.as_ref());
        let of_kind: Vec<_> = all.filter(|wait| wait.kind == kind).collect();
        (
            of_kind.len(),
            of_kind.iter().filter(|wait| wait.idle).count(),
        )
    };
    println!(
        "agents {}, waits (idle) user {:?} job {:?} agent {:?}, failing {}, strained {}",
        signals.agents.len(),
        waits(WaitKind::User),
        waits(WaitKind::Job),
        waits(WaitKind::Agent),
        signals
            .agents
            .values()
            .filter(|agent| agent.failing.is_some())
            .count(),
        signals
            .agents
            .values()
            .filter(|agent| agent.strain > 0)
            .count(),
    );
    let mut wins: HashMap<String, usize> = HashMap::new();
    for win in &signals.wins {
        *wins.entry(format!("{:?}", win.kind)).or_default() += 1;
    }
    let levels: Vec<u8> = signals
        .projects
        .values()
        .map(|project| project.level)
        .collect();
    let bugs = signals
        .projects
        .values()
        .filter(|project| project.bug.is_some())
        .count();
    println!(
        "talks {}, runs {} ({} open), wins {wins:?}, levels {levels:?}, bugs {bugs}",
        signals.talks.len(),
        signals.runs.len(),
        signals
            .runs
            .iter()
            .filter(|run| run.ended.is_none())
            .count(),
    );
}
