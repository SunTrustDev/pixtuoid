//! Follows the transcripts omp writes on this machine and keeps [`Signals`] up
//! to date. Transcripts reach hundreds of megabytes, so one is entered at the
//! time wanted and read a line at a time, never held.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::RecursiveMode;
use tokio::sync::watch;
use tokio::task::spawn_blocking;

use super::fold::{Fold, REMEMBERED, Who};
use super::omp::{HEAD_BYTES, Note, What, decode, decode_cut, stamp};
use super::{Project, Signals};
use crate::id::{AgentId, normalize_path_key};
use crate::source::decoder::{HeadVerdict, PathKind};
use crate::source::jsonl::{Nudge, RootWatch, Wake, absolute_root};
use crate::source::omp::{
    OmpSource, SOURCE_NAME, classify_path, omp_derive_label, omp_head, omp_id_from_path,
    omp_parent_key_from_path,
};
use crate::state::reducer::ProjectAt;

/// How often the files in use are looked at, and the least time between two
/// changes told.
const TICK: Duration = Duration::from_secs(1);

/// The ticks between two looks at every folder, for what no event told of.
const TICKS_PER_WALK: u32 = 300;

/// The ticks between two updates with nothing read: what ages out can wait
/// that long.
const TICKS_PER_AGING: u32 = 5;

/// How long after its last write a file is still looked at each tick; an event
/// or a walk brings an older one back.
const IN_USE: u64 = 60 * 60 * 1000;

const DAY: u64 = 24 * 60 * 60 * 1000;

/// How long an open file's folder can go on showing its old time: Windows
/// updates it when the file closes.
const FOLDER_LAG: u64 = 14 * DAY;

/// How deep helpers nest: a session's folder, its helpers', and so on.
const MAX_DEPTH: usize = 6;

const READ_BYTES: usize = 256 * 1024;

/// The longest line held; of a longer one only its start is.
const LINE_MAX: usize = 4 * 1024 * 1024;

/// How near the time wanted a file is entered.
const SEEK_CLOSE: u64 = 1024 * 1024;

/// How much of a file is read for its header.
const HEADER_BYTES: u64 = 64 * 1024;

/// The threads a first read takes, on a machine that has them to spare.
const READERS: usize = 4;

/// The days of work a project's level counts.
const LEVEL_DAYS: u64 = 7;

/// What one transcript counts at most, so that a long one isn't a week's work.
const SESSION_MAX: u64 = 2_000_000;

/// The bytes of a week's transcripts from which a project has each level past 0.
const LEVEL_FROM: [u64; Project::TOP_LEVEL as usize] =
    [3_000_000, 20_000_000, 80_000_000, 250_000_000];

/// The folders transcripts are in, asked for again as profiles come.
type Roots = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

pub(super) fn omp_roots() -> Vec<PathBuf> {
    OmpSource::default_paths().map_or_else(Vec::new, |source| {
        std::iter::once(source.sessions_root)
            .chain(source.profile_sessions_roots)
            .collect()
    })
}

pub(super) fn now_ms() -> u64 {
    to_ms(SystemTime::now())
}

fn to_ms(at: SystemTime) -> u64 {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// Watch this machine's omp transcripts for as long as anyone holds the
/// receiver. `project_at` names a folder's project, as the scene's zones do.
///
/// # Panics
///
/// Outside a tokio runtime.
#[must_use]
pub fn watch(project_at: ProjectAt) -> watch::Receiver<Arc<Signals>> {
    let (tx, rx) = watch::channel(Arc::default());
    tokio::spawn(follow(Arc::new(omp_roots), project_at, tx));
    rx
}

/// What the file events told of since the last tick.
#[derive(Debug, Default)]
struct Told {
    paths: HashSet<PathBuf>,
    /// Some were lost.
    lost: bool,
}

async fn follow(roots: Roots, project_at: ProjectAt, tx: watch::Sender<Arc<Signals>>) {
    let told = Arc::new(Mutex::new(Told::default()));
    let (nudge, mut nudges) = Nudge::channel();
    let mut watches: HashMap<PathBuf, RootWatch> = HashMap::new();
    // Watched before the first read, so that nothing falls between them.
    let mut listed = list(&roots).await;
    attach(&mut watches, &listed, &told, &nudge).await;
    let first = std::mem::take(&mut listed);
    let Ok(mut office) = spawn_blocking(move || Office::seeded(&first, project_at, now_ms())).await
    else {
        tracing::error!("reading the transcripts failed; the office shows no signals");
        return;
    };
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut tick = 0u32;
    loop {
        tokio::select! {
            _ = ticks.tick() => {}
            Some(()) = nudges.recv() => {
                for watch in watches.values_mut() {
                    watch.reconcile_logged(Wake::Nudge).await;
                }
                continue;
            }
            () = tx.closed() => return,
        }
        tick = tick.wrapping_add(1);
        let mut events = std::mem::take(&mut *told.lock().unwrap_or_else(PoisonError::into_inner));
        let walked = if events.lost || tick.is_multiple_of(TICKS_PER_WALK) {
            let listed = list(&roots).await;
            attach(&mut watches, &listed, &told, &nudge).await;
            Some(listed)
        } else {
            None
        };
        let ages = tick % TICKS_PER_AGING == 1;
        let step = spawn_blocking(move || {
            let now = now_ms();
            if let Some(roots) = walked {
                office.walk(&roots, now);
            }
            let read = office.read(events.paths.drain(), now);
            let signals = (read || ages).then(|| office.fold.signals(now));
            (office, signals)
        });
        let Ok((back, signals)) = step.await else {
            tracing::error!("following the transcripts failed; the office shows no signals now");
            // Better none than a hand raised for good.
            tx.send_replace(Arc::default());
            return;
        };
        office = back;
        if let Some(signals) = signals {
            tx.send_if_modified(|held| {
                let changed = **held != signals;
                if changed {
                    *held = Arc::new(signals);
                }
                changed
            });
        }
    }
}

async fn list(roots: &Roots) -> Vec<PathBuf> {
    let roots = Arc::clone(roots);
    spawn_blocking(move || roots().into_iter().map(absolute_root).collect())
        .await
        .unwrap_or_default()
}

async fn attach(
    watches: &mut HashMap<PathBuf, RootWatch>,
    roots: &[PathBuf],
    told: &Arc<Mutex<Told>>,
    nudge: &Nudge,
) {
    for root in roots {
        let watch = watches.entry(root.clone()).or_insert_with(|| {
            let told = Arc::clone(told);
            let events = move |event: notify::Result<notify::Event>| {
                let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
                match event {
                    Ok(event) if !event.need_rescan() => {
                        let transcripts =
                            event.paths.into_iter().filter(|path| is_transcript(path));
                        told.paths.extend(transcripts);
                    }
                    _ => told.lost = true,
                }
            };
            RootWatch::new(
                root.clone(),
                RecursiveMode::Recursive,
                events,
                nudge.clone(),
            )
        });
        watch.reconcile_logged(Wake::Poll).await;
    }
}

fn is_transcript(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl") && classify_path(path) == PathKind::Session
}

/// A followed transcript.
#[derive(Debug)]
struct Followed {
    who: Who,
    header: Vec<Note>,
    /// Its first byte not read yet.
    offset: u64,
    /// The time of the last note read.
    noted_ms: u64,
    /// Its last write.
    written_ms: u64,
}

/// The followed transcripts and what they come to.
#[derive(Debug)]
struct Office {
    fold: Fold,
    project_at: ProjectAt,
    files: HashMap<PathBuf, Followed>,
    /// Each session's project, by its lead's transcript.
    projects: HashMap<PathBuf, Option<Arc<str>>>,
    /// Transcript-named files with no session in them.
    refused: HashSet<PathBuf>,
}

impl Office {
    /// The office as the last day's transcripts leave it.
    fn seeded(roots: &[PathBuf], project_at: ProjectAt, now: u64) -> Self {
        let mut office = Self {
            fold: Fold::new(project_at),
            project_at,
            files: HashMap::new(),
            projects: HashMap::new(),
            refused: HashSet::new(),
        };
        let found = find(roots, week_start(now));
        let from = now.saturating_sub(REMEMBERED);
        let (notes, read) = gather(&found, from);
        for file in read {
            office.follow(file);
        }
        for (id, note) in notes {
            office.fold.apply(id, note);
        }
        office.grow(&found, None);
        office
    }

    fn follow(&mut self, file: ReadFile) {
        let ReadFile {
            path,
            lead,
            followed,
        } = file;
        if let Some(lead) = lead {
            introduce(&mut self.fold, &lead.who, &lead.header);
        }
        introduce(&mut self.fold, &followed.who, &followed.header);
        self.files.insert(path, followed);
    }

    /// Take up what no event told of, drop what is long over, and see how far
    /// each project has come.
    fn walk(&mut self, roots: &[PathBuf], now: u64) {
        let found = find(roots, week_start(now));
        let from = now.saturating_sub(REMEMBERED);
        // One long quiet that was written again is in use again.
        for file in &found {
            if let Some(own) = self.files.get_mut(&file.path) {
                own.written_ms = own.written_ms.max(file.written_ms);
            }
        }
        self.files.retain(|_, file| file.written_ms >= from);
        let new: Vec<Found> = (found.iter())
            .filter(|file| file.written_ms >= from && !self.files.contains_key(&file.path))
            .filter(|file| !self.refused.contains(&file.path))
            .cloned()
            .collect();
        self.take_up(&new, from);
        self.grow(&found, Some(now));
    }

    fn take_up(&mut self, new: &[Found], from: u64) -> bool {
        let (notes, read) = gather(new, from);
        let any = !notes.is_empty();
        for file in read {
            self.follow(file);
        }
        for (id, note) in notes {
            self.fold.apply(id, note);
        }
        any
    }

    /// Read what was written since the last tick; whether it said anything.
    fn read(&mut self, told: impl Iterator<Item = PathBuf>, now: u64) -> bool {
        let mut due: HashSet<PathBuf> = told.filter(|path| !self.refused.contains(path)).collect();
        let in_use = (self.files.iter())
            .filter(|(_, file)| now.saturating_sub(file.written_ms) < IN_USE)
            .map(|(path, _)| path.clone());
        due.extend(in_use);
        let mut notes = Vec::new();
        let mut new = Vec::new();
        for path in due {
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.files.remove(&path);
                    continue;
                }
                // A link, or one that can't be looked at now.
                _ => continue,
            };
            let size = meta.len();
            let Some(file) = self.files.get_mut(&path) else {
                if is_refused(&path) {
                    self.refused.insert(path);
                } else {
                    new.push(Found {
                        path,
                        size,
                        written_ms: to_ms(meta.modified().unwrap_or(UNIX_EPOCH)),
                    });
                }
                continue;
            };
            if size == file.offset {
                continue;
            }
            let mut after = 0;
            if size < file.offset {
                // Written anew, with the same entries: go on past the last read.
                after = file.noted_ms + 1;
                file.offset = enter(&path, size, after).unwrap_or(0);
            }
            let read = read_notes(&path, file.offset, after, file.noted_ms, |note| {
                notes.push((file.who.id, note));
            });
            // One that can't be read now is tried again.
            if let Ok((offset, noted_ms)) = read
                && offset != file.offset
            {
                file.offset = offset;
                file.noted_ms = noted_ms;
                file.written_ms = now;
            }
            if self.fold.agent(file.who.id).is_none() {
                introduce(&mut self.fold, &file.who, &file.header);
            }
        }
        let any = self.take_up(&new, now.saturating_sub(REMEMBERED)) || !notes.is_empty();
        notes.sort_by_key(|(_, note): &(AgentId, Note)| note.at_ms);
        for (id, note) in notes {
            self.fold.apply(id, note);
        }
        any
    }

    /// Set each project's level from the week's `found`; `grown_ms` for what
    /// has grown since the last time.
    fn grow(&mut self, found: &[Found], grown_ms: Option<u64>) {
        let mut work: HashMap<Arc<str>, u64> = HashMap::new();
        for file in found {
            let lead = lead_path(&file.path);
            let project = self.projects.entry(lead).or_insert_with_key(|lead| {
                let header = header(lead)?;
                header.iter().find_map(|note| match &note.what {
                    What::Opened { cwd } => (self.project_at)(Path::new(cwd)),
                    _ => None,
                })
            });
            if let Some(project) = project {
                *work.entry(Arc::clone(project)).or_default() += file.size.min(SESSION_MAX);
            }
        }
        for (project, work) in work {
            let level = LEVEL_FROM.iter().filter(|from| work >= **from).count();
            self.fold.grow(
                &project,
                u8::try_from(level).unwrap_or(Project::TOP_LEVEL),
                grown_ms,
            );
        }
    }
}

/// The start of the week a level counts, which moves by whole days: within one
/// the count only grows.
fn week_start(now: u64) -> u64 {
    (now - now % DAY).saturating_sub(LEVEL_DAYS * DAY)
}

pub(super) fn introduce(fold: &mut Fold, who: &Who, header: &[Note]) {
    fold.meet(who.clone());
    for note in header {
        fold.apply(who.id, note.clone());
    }
}

// --- the files --------------------------------------------------------------

/// A transcript in a folder.
#[derive(Debug, Clone)]
pub(super) struct Found {
    path: PathBuf,
    size: u64,
    written_ms: u64,
}

/// Every transcript under `roots` written since `from`.
pub(super) fn find(roots: &[PathBuf], from: u64) -> Vec<Found> {
    let mut out = Vec::new();
    let mut folders: Vec<(PathBuf, usize)> = roots.iter().map(|root| (root.clone(), 0)).collect();
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    folders.push((path, depth + 1));
                }
                continue;
            }
            if !kind.is_file() || !is_transcript(&path) {
                continue;
            }
            let written = |meta: &std::fs::Metadata| to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
            let Ok(mut meta) = entry.metadata() else {
                continue;
            };
            if cfg!(windows) && written(&meta) >= from.saturating_sub(FOLDER_LAG) {
                match std::fs::metadata(&path) {
                    Ok(own) => meta = own,
                    Err(_) => continue,
                }
            }
            if written(&meta) >= from {
                out.push(Found {
                    size: meta.len(),
                    written_ms: written(&meta),
                    path,
                });
            }
        }
    }
    out
}

/// The transcript of the session `path` belongs to, itself for a lead's.
fn lead_path(path: &Path) -> PathBuf {
    let nested = omp_id_from_path(path).matches('/').count();
    match path.ancestors().nth(nested) {
        Some(folder) if nested > 0 => folder.with_extension("jsonl"),
        _ => path.to_owned(),
    }
}

/// Who writes `path`, whose session is in `cwd`.
fn who(path: &Path, cwd: &str) -> Who {
    // The folded form is the one a slot's id is made from.
    let folded = PathBuf::from(normalize_path_key(&path.to_string_lossy()));
    let id = |key: &str| AgentId::from_parts(SOURCE_NAME, key);
    let key = omp_id_from_path(&folded);
    Who {
        id: id(&key),
        lead: id(key.split('/').next().unwrap_or(&key)),
        parent: omp_parent_key_from_path(&folded).map(|parent| id(&parent)),
        name: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        label: omp_derive_label(path, SOURCE_NAME, Path::new(cwd)),
    }
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(HEADER_BYTES)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

fn is_refused(path: &Path) -> bool {
    read_head(path).is_some_and(|head| omp_head(&head) == HeadVerdict::Refuses)
}

/// What a transcript's first lines say of its session; `None` when it holds none.
fn header(path: &Path) -> Option<Vec<Note>> {
    let head = read_head(path)?;
    if omp_head(&head) != HeadVerdict::Admits {
        return None;
    }
    let of_session = |note: &Note| matches!(note.what, What::Opened { .. } | What::Titled(_));
    let notes = head
        .split_inclusive(|&b| b == b'\n')
        .filter_map(decode)
        .filter(of_session);
    // They are no news of the agent, whenever it began.
    Some(notes.map(|note| Note { at_ms: 0, ..note }).collect())
}

// --- the lines --------------------------------------------------------------

/// A file read from the time wanted to its end.
pub(super) struct ReadFile {
    path: PathBuf,
    lead: Option<Lead>,
    followed: Followed,
}

/// The lead of a helper.
struct Lead {
    who: Who,
    header: Vec<Note>,
}

impl ReadFile {
    /// Tell `fold` of its agent and of the one that leads it.
    pub(super) fn introduce(&self, fold: &mut Fold) {
        if let Some(lead) = &self.lead {
            introduce(fold, &lead.who, &lead.header);
        }
        introduce(fold, &self.followed.who, &self.followed.header);
    }
}

/// Read what `found` says since `from`: the notes, by their time, and the files
/// with where each was left.
pub(super) fn gather(found: &[Found], from: u64) -> (Vec<(AgentId, Note)>, Vec<ReadFile>) {
    let mut due: Vec<&Found> = found
        .iter()
        .filter(|file| file.written_ms >= from)
        .collect();
    // The longest first, so that no reader is left alone with it at the end.
    due.sort_by_key(|file| std::cmp::Reverse(file.size));
    let next = AtomicUsize::new(0);
    let read = || {
        let mut notes = Vec::new();
        let mut files = Vec::new();
        while let Some(file) = due.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Some(read) = read_file(file, from, &mut notes) {
                files.push(read);
            }
        }
        (notes, files)
    };
    let readers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(READERS)
        .min(due.len());
    let (mut notes, mut files) = (Vec::new(), Vec::new());
    std::thread::scope(|scope| {
        let others: Vec<_> = (1..readers).map(|_| scope.spawn(read)).collect();
        let own = read();
        // A reader that panicked read nothing; its files wait for the next walk.
        for (more, read) in others
            .into_iter()
            .filter_map(|other| other.join().ok())
            .chain([own])
        {
            notes.extend(more);
            files.extend(read);
        }
    });
    notes.sort_by_key(|(_, note)| note.at_ms);
    (notes, files)
}

fn read_file(file: &Found, from: u64, notes: &mut Vec<(AgentId, Note)>) -> Option<ReadFile> {
    let path = &file.path;
    let header = header(path)?;
    let cwd = header.iter().find_map(|note| match &note.what {
        What::Opened { cwd } => Some(cwd.as_str()),
        _ => None,
    });
    let who = who(path, cwd.unwrap_or_default());
    let lead = lead_path(path);
    let lead = (lead != *path).then(|| Lead {
        who: self::who(&lead, cwd.unwrap_or_default()),
        header: self::header(&lead).unwrap_or_default(),
    });
    let start = enter(path, file.size, from).ok()?;
    let id = who.id;
    let (offset, noted_ms) =
        read_notes(path, start, from, 0, |note| notes.push((id, note))).ok()?;
    Some(ReadFile {
        path: path.clone(),
        lead,
        followed: Followed {
            who,
            header,
            offset,
            noted_ms,
            written_ms: file.written_ms,
        },
    })
}

/// Tell each note of `path` from byte `start` on and from time `from` on; the
/// byte its last whole line ends at, and its last time. A line's time is never
/// before `noted_ms`, the last known.
fn read_notes(
    path: &Path,
    start: u64,
    from: u64,
    mut noted_ms: u64,
    mut tell: impl FnMut(Note),
) -> io::Result<(u64, u64)> {
    let mut lines = Lines::open(path, start)?;
    while let Some(line) = lines.next()? {
        let note = if line.cut {
            decode_cut(line.bytes, noted_ms)
        } else {
            decode(line.bytes)
        };
        if let Some(mut note) = note {
            noted_ms = noted_ms.max(note.at_ms);
            note.at_ms = noted_ms;
            if noted_ms >= from {
                tell(note);
            }
        }
    }
    Ok((lines.offset, noted_ms))
}

/// A byte of `path` before which nothing was written since `from`, close to
/// the first that was.
fn enter(path: &Path, size: u64, from: u64) -> io::Result<u64> {
    let (mut before, mut after) = (0, size);
    while after - before > SEEK_CLOSE {
        let middle = before + (after - before) / 2;
        let mut lines = Lines::open(path, middle)?;
        // The rest of the line it fell in.
        lines.next()?;
        let found = loop {
            let at = lines.offset;
            if at >= after {
                break None;
            }
            match lines.next()? {
                Some(line) => {
                    if let Some(stamp) = stamp(line.bytes) {
                        break Some((at, stamp));
                    }
                }
                None => break None,
            }
        };
        match found {
            Some((at, stamp)) if stamp < from => before = at,
            _ => after = middle,
        }
    }
    Ok(before)
}

/// A file's whole lines from a byte on.
struct Lines {
    reader: BufReader<File>,
    /// Where the next begins.
    offset: u64,
    line: Vec<u8>,
}

struct Line<'a> {
    bytes: &'a [u8],
    /// It went on past [`LINE_MAX`], and only its start is held.
    cut: bool,
}

impl Lines {
    fn open(path: &Path, start: u64) -> io::Result<Self> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(start))?;
        Ok(Self {
            reader: BufReader::with_capacity(READ_BYTES, file),
            offset: start,
            line: Vec::new(),
        })
    }

    /// The next line; `None` where the file ends, in the middle of one or not.
    fn next(&mut self) -> io::Result<Option<Line<'_>>> {
        self.line.clear();
        let mut capped = (&mut self.reader).take(LINE_MAX as u64);
        let mut len = capped.read_until(b'\n', &mut self.line)?;
        let mut whole = self.line.last() == Some(&b'\n');
        let cut = !whole && len == LINE_MAX;
        if cut {
            self.line.truncate(HEAD_BYTES);
            self.line.shrink_to_fit();
        }
        while cut && !whole {
            let held = self.reader.fill_buf()?;
            if held.is_empty() {
                break;
            }
            let end = held.iter().position(|&b| b == b'\n');
            let used = end.map_or(held.len(), |end| end + 1);
            whole = end.is_some();
            self.reader.consume(used);
            len += used;
        }
        if !whole {
            return Ok(None);
        }
        self.offset += len as u64;
        Ok(Some(Line {
            bytes: &self.line,
            cut,
        }))
    }
}

#[cfg(test)]
mod tests;
