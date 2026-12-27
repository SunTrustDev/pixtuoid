use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use notify::RecursiveMode;

use super::{
    SOURCE_NAME, omp_derive_label, omp_head_title, omp_id_from_path, omp_profile_sessions_dirs,
    omp_profiles_dir, omp_sessions_dir,
};
use crate::platform::NO_HOME;
use crate::source::jsonl::{JsonlWatcher, Nudge, ProbeSnapshot, RootWatch, Wake, absolute_root};
use crate::source::registry::{FocusProbe, Native, NativeTranscript};
use crate::source::{DEFAULT_POLL_INTERVAL, Source, TaggedSender};

/// The profile-roots lister [`OmpSource::run`] re-invokes on each new profile
/// and backstop tick, injectable so tests can grow the set without touching
/// process env.
pub(crate) type OmpProfileEnumerate = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// Source that watches the omp sessions directory recursively — the primary
/// (env-selected) root plus every other profile's, since each profile keeps
/// its own sessions tree and a session under any of them is a sprite.
pub struct OmpSource {
    /// The watched primary omp `sessions` root.
    pub(crate) sessions_root: PathBuf,
    /// The OTHER profiles' sessions roots, one watcher each. Filled by
    /// [`Self::default_paths`]' enumeration.
    pub profile_sessions_roots: Vec<PathBuf>,
    /// Re-lists the profile roots (a profile created mid-run gains a watcher
    /// without a restart).
    #[doc(hidden)]
    pub rescan: OmpProfileEnumerate,
    /// The period of [`Self::rescan`]'s backstop; production stays on the
    /// watcher poll authority.
    #[doc(hidden)]
    pub rescan_interval: Duration,
    /// The dir whose new entry, a new profile, runs [`Self::rescan`] at once.
    #[doc(hidden)]
    pub profiles_dir: Option<PathBuf>,
}

impl std::fmt::Debug for OmpSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OmpSource")
            .field("sessions_root", &self.sessions_root)
            .field("profile_sessions_roots", &self.profile_sessions_roots)
            .field("rescan_interval", &self.rescan_interval)
            .field("profiles_dir", &self.profiles_dir)
            .finish_non_exhaustive()
    }
}

impl OmpSource {
    /// Construct pointed at the default omp `sessions` root, plus every other
    /// profile's, if omp's home resolves.
    pub fn default_paths() -> Option<Self> {
        Some(Self {
            sessions_root: omp_sessions_dir()?,
            profile_sessions_roots: omp_profile_sessions_dirs(),
            rescan: Arc::new(omp_profile_sessions_dirs),
            rescan_interval: DEFAULT_POLL_INTERVAL,
            profiles_dir: omp_profiles_dir(),
        })
    }

    /// A source over one root with no profile set — the test/replay shape.
    #[doc(hidden)]
    pub fn single_root(sessions_root: PathBuf) -> Self {
        Self {
            sessions_root,
            profile_sessions_roots: Vec::new(),
            rescan: Arc::new(Vec::new),
            rescan_interval: DEFAULT_POLL_INTERVAL,
            profiles_dir: None,
        }
    }
}

/// One watcher over `root`, unless one was ever started: `started` keeps every
/// root ever spawned, so a failed one is not respawn-thrashed by the rescan.
fn spawn_watcher(
    set: &mut tokio::task::JoinSet<Result<()>>,
    started: &mut HashSet<PathBuf>,
    root: PathBuf,
    tx: TaggedSender,
) {
    if !started.insert(root.clone()) {
        return;
    }
    let Some(watcher) = JsonlWatcher::new(root, SOURCE_NAME.to_string()) else {
        return;
    };
    let watcher = watcher.with_root_probe(live_omp_session_ids);
    set.spawn(watcher.run(tx));
}

async fn rescan_into(
    rescan: &OmpProfileEnumerate,
    set: &mut tokio::task::JoinSet<Result<()>>,
    started: &mut HashSet<PathBuf>,
    tx: &TaggedSender,
) {
    // Off the worker: the enumeration does blocking fs reads
    // (the liveness probes set the precedent).
    let listed = tokio::task::spawn_blocking({
        let rescan = rescan.clone();
        move || rescan()
    })
    .await;
    for root in listed.unwrap_or_default() {
        spawn_watcher(set, started, root, tx.clone());
    }
}

/// The watch on `dir` that nudges for each new entry, a new profile.
async fn profiles_watch(dir: PathBuf, nudge: Nudge) -> RootWatch {
    let events = {
        let nudge = nudge.clone();
        move |res: notify::Result<notify::Event>| nudge.on_event(&res)
    };
    let mut watch = RootWatch::new(
        absolute_root(dir),
        RecursiveMode::NonRecursive,
        events,
        nudge,
    );
    watch.reconcile_logged(Wake::Poll).await;
    watch
}

impl Source for OmpSource {
    fn name(&self) -> &str {
        SOURCE_NAME
    }

    async fn run(self: Box<Self>, tx: TaggedSender) -> Result<()> {
        let Self {
            sessions_root,
            profile_sessions_roots,
            rescan,
            rescan_interval,
            profiles_dir,
        } = *self;
        let mut set = tokio::task::JoinSet::new();
        let mut started = HashSet::new();
        let mut last_error = None;
        for root in std::iter::once(sessions_root).chain(profile_sessions_roots) {
            spawn_watcher(&mut set, &mut started, root, tx.clone());
        }
        let (nudge, mut nudges) = Nudge::channel();
        let mut profiles = match profiles_dir {
            Some(dir) => Some(profiles_watch(dir, nudge).await),
            None => None,
        };
        // An interval, not a per-iteration sleep, which every nudge would reset.
        let mut backstop = tokio::time::interval(rescan_interval);
        backstop.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Its first tick completes immediately; the roots above are the boot listing.
        backstop.tick().await;
        loop {
            tokio::select! {
                Some(()) = nudges.recv() => {
                    if let Some(watch) = profiles.as_mut() {
                        watch.reconcile_logged(Wake::Nudge).await;
                        // An unwatched profiles dir, absent or failing, reports no profile.
                        if watch.is_attached() {
                            rescan_into(&rescan, &mut set, &mut started, &tx).await;
                        }
                    }
                }
                _ = backstop.tick() => {
                    if let Some(watch) = profiles.as_mut() {
                        watch.reconcile_logged(Wake::Poll).await;
                    }
                    rescan_into(&rescan, &mut set, &mut started, &tx).await;
                }
                Some(finished) = set.join_next() => {
                    // Log-and-continue per root, but REMEMBER the failure: a
                    // source watching nothing must reach the deaths surface
                    // the user sees (#157), not only the log.
                    match finished {
                        Ok(Err(e)) => {
                            tracing::warn!(source = SOURCE_NAME, error = %e, "omp watcher exited");
                            last_error = Some(e);
                        }
                        Err(join) => {
                            tracing::warn!(source = SOURCE_NAME, error = %join, "omp watcher task died");
                            last_error = Some(join.into());
                        }
                        Ok(Ok(())) => {}
                    }
                    if set.is_empty() {
                        return match last_error {
                            Some(e) => Err(e),
                            None => Ok(()),
                        };
                    }
                }
            }
        }
    }
}

/// omp's liveness probe: the session ids (in the `omp_id_from_path` id-space,
/// so they join the watcher's first-sight gate directly) of every transcript
/// under `sessions_root` held OPEN by a running omp process, plus every pid
/// holding each.
///
/// omp keeps a for-lifetime append fd on its session file
/// (<https://github.com/can1357/oh-my-pi/blob/v19.3.0/packages/coding-agent/src/session/session-storage.ts#L336-L340>),
/// so an open transcript fd IS the first-party liveness signal. BOTH process names
/// are probed: a packaged omp (its Homebrew formula installs the compiled binary as
/// `omp`: <https://github.com/can1357/oh-my-pi/blob/v19.3.0/scripts/ci-update-brew-formula.ts#L138>)
/// and a `bun run` checkout, whose kernel-truncated name is `bun`, its
/// executable's
/// (<https://github.com/apple-oss-distributions/xnu/blob/xnu-12377.121.6/bsd/kern/kern_exec.c#L947-L967>,
/// <https://github.com/torvalds/linux/blob/v7.3/fs/exec.c#L1293-L1297>). The fd MODE
/// is not checked, so a long-lived bun tool reading an OLD
/// transcript vouches for it: an accepted intermittent resurrection, reaped
/// again once the fd closes.
#[cfg(not(windows))]
pub(crate) fn live_omp_session_ids(sessions_root: &Path) -> Option<ProbeSnapshot> {
    ProbeSnapshot::from_open_fds(
        sessions_root,
        &["bun", "omp"],
        omp_recognize,
        omp_id_from_path,
    )
}

/// [`live_omp_session_ids`] on Windows, which lists no process's open files but
/// says who holds a given one: each session's own transcript is asked about, and
/// its subagents go with it.
#[cfg(windows)]
pub(crate) fn live_omp_session_ids(sessions_root: &Path) -> Option<ProbeSnapshot> {
    held_sessions(sessions_root, |pid| {
        crate::win32::program_of(pid).is_some_and(|name| ["bun", "omp"].contains(&&*name))
    })
}

/// How long ago a session last wrote for it to be asked about, unless it was
/// open at the last look.
#[cfg(windows)]
const ASKED_WITHIN: std::time::Duration = std::time::Duration::from_hours(3 * 24);
/// How long ago for one that is closed to still be on show anywhere.
#[cfg(windows)]
const SHOWN_WITHIN: std::time::Duration = std::time::Duration::from_hours(1);
/// How many are asked about at once: Windows takes a tenth of a second for each.
#[cfg(windows)]
const ASKED_AT_ONCE: usize = 8;

#[cfg(windows)]
fn held_sessions(root: &Path, is_omp: impl Fn(i32) -> bool + Sync) -> Option<ProbeSnapshot> {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};
    use std::time::SystemTime;

    /// What the last look found of a transcript: when it had been written to,
    /// and who held it.
    type Seen = HashMap<PathBuf, (SystemTime, Vec<i32>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

    let projects = match std::fs::read_dir(root) {
        Ok(projects) => projects,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(ProbeSnapshot::default()),
        Err(_) => return None,
    };
    let now = SystemTime::now();
    let age = |at: SystemTime| now.duration_since(at).unwrap_or_default();
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = seen.get_or_insert_default();
    let mut asked: Vec<(PathBuf, SystemTime)> = Vec::new();
    for project in projects.flatten() {
        for file in std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            // Not the folder's own record of it, which lags while it is open.
            let Ok(written) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
                continue;
            };
            let was_open = seen.get(&path).is_some_and(|(_, held)| !held.is_empty());
            if was_open || age(written) < ASKED_WITHIN {
                asked.push((path, written));
            }
        }
    }
    // One closed, and not written to since, is closed still.
    let is_known = |(path, written): &(PathBuf, SystemTime)| {
        (seen.get(path)).is_some_and(|(at, held)| held.is_empty() && at == written)
    };
    let new: Vec<_> = asked.iter().filter(|file| !is_known(file)).collect();
    let found: Vec<_> = std::thread::scope(|scope| {
        let is_omp = &is_omp;
        let share = new.len().div_ceil(ASKED_AT_ONCE).max(1);
        let looks: Vec<_> = (new.chunks(share))
            .map(|files| {
                scope.spawn(move || {
                    let held = |(path, _): &&(PathBuf, SystemTime)| {
                        let pids = crate::win32::holders_of(path)?;
                        Some(
                            pids.into_iter()
                                .filter(|&pid| is_omp(pid))
                                .collect::<Vec<_>>(),
                        )
                    };
                    files.iter().map(held).collect::<Vec<_>>()
                })
            })
            .collect();
        looks
            .into_iter()
            .flat_map(|look| look.join().unwrap_or_default())
            .collect()
    });
    // One question Windows can't answer says nothing of anybody.
    if found.len() != new.len() || found.iter().any(Option::is_none) {
        return None;
    }
    let found: Vec<_> = (new.into_iter().cloned().zip(found.into_iter().flatten())).collect();
    for ((path, written), held) in found {
        seen.insert(path, (written, held));
    }
    let mut snap = ProbeSnapshot::default();
    for (path, written) in asked {
        let id = omp_id_from_path(&crate::source::jsonl::id_path(&path));
        match seen.get(&path) {
            Some((_, held)) if !held.is_empty() => {
                for &pid in held {
                    snap.bind_pid(id.clone(), pid);
                }
            }
            _ if age(written) < SHOWN_WITHIN => snap.mark_closed(id),
            _ => {}
        }
    }
    seen.retain(|path, _| path.exists());
    Some(snap)
}

/// The per-source RECOGNIZER: a held-open file the row's path rule admits
/// vouches, so an advisor's transcript never does. The id-space fold is applied
/// by `from_open_fds`, not here.
#[cfg(any(not(windows), test))]
fn omp_recognize(path: &Path) -> bool {
    crate::source::admit::kind_of(path, super::classify_path)
        == crate::source::decoder::PathKind::Session
}

pub(crate) const TRANSCRIPT: NativeTranscript = NativeTranscript {
    activity_recency: None,
    head_label: Some(omp_head_title),
    derive_label: Some(omp_derive_label),
    cwd_derive: None,
};

/// Its probe is the fallback for a session its bridge never stamped
/// (`--no-extensions`, or one predating the install).
pub(crate) const NATIVE: Native = Native {
    root: Some(sessions_root),
    focus_probe: Some(FocusProbe {
        paths: probe_paths,
        present: Path::is_dir,
        pid_for_session,
    }),
};

fn sessions_root() -> Option<PathBuf> {
    OmpSource::default_paths().map(|s| s.sessions_root)
}

fn probe_paths() -> std::result::Result<Vec<PathBuf>, &'static str> {
    let s = OmpSource::default_paths().ok_or(NO_HOME)?;
    Ok(std::iter::once(s.sessions_root)
        .chain(s.profile_sessions_roots)
        .collect())
}

/// The live session's pid, keyed by the `omp_id_from_path` stem CHAIN (the
/// slot's `session_id`, so a nested subagent resolves its OWN pid — which is
/// the parent's, since omp subagents run in-process and inherit the fd).
#[cfg(not(windows))]
fn pid_for_session(sessions_root: &Path, session_id: &str) -> Option<i32> {
    live_omp_session_ids(sessions_root)?.focus_pid(session_id)
}

/// [`pid_for_session`] on Windows, which lists no process's open files but says
/// who holds a given one: the session's transcript, in whichever project's
/// folder has it.
#[cfg(windows)]
fn pid_for_session(sessions_root: &Path, session_id: &str) -> Option<i32> {
    std::fs::read_dir(sessions_root)
        .ok()?
        .filter_map(|project| Some(project.ok()?.path().join(format!("{session_id}.jsonl"))))
        .filter(|transcript| transcript.is_file())
        .find_map(|transcript| crate::win32::holder_of(&transcript))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_paths_points_at_the_agent_sessions_dir() {
        let home = tempfile::tempdir().unwrap();
        let vars = [
            ("PI_CONFIG_DIR", None),
            ("OMP_PROFILE", None),
            ("PI_PROFILE", None),
            ("PI_CODING_AGENT_DIR", None),
            ("XDG_DATA_HOME", None),
            ("HOME", Some(home.path().as_os_str())),
            ("USERPROFILE", Some(home.path().as_os_str())),
        ];
        temp_env::with_vars(vars, || {
            assert_eq!(
                OmpSource::default_paths().map(|s| s.sessions_root),
                Some(home.path().join(".omp").join("agent").join("sessions"))
            );
        });
    }

    const STEM: &str = "2026-07-10T18-32-27-539Z_019f4d4d-6c93-7000-af7b-59b47b0e8111";

    fn snap_of(root: &Path, paths: Vec<PathBuf>) -> ProbeSnapshot {
        ProbeSnapshot::from_open_fd_pairs(
            root,
            paths.into_iter().map(|p| (42, p)),
            omp_recognize,
            omp_id_from_path,
        )
    }

    #[test]
    fn transcript_under_root_yields_its_chain_id_bound_to_its_pid() {
        let root = Path::new("/home/u/.omp/agent/sessions");
        let session = root.join(format!("-dev-proj/{STEM}.jsonl"));
        let child = root.join(format!("-dev-proj/{STEM}/Alpha.jsonl"));
        let got = snap_of(root, vec![session, child]);
        let mut ids: Vec<_> = got.ids().cloned().collect();
        ids.sort();
        // Expectations go through the SAME fold the probe applies — a raw-case
        // literal here fails ONLY on windows-test.
        let stem_key = crate::id::normalize_path_key(STEM);
        assert_eq!(
            ids,
            vec![
                stem_key.clone(),
                crate::id::normalize_path_key(&format!("{STEM}/Alpha"))
            ]
        );
        assert_eq!(got.pids(&stem_key), [42]);
    }

    #[test]
    fn paths_the_rows_path_rule_refuses_never_vouch() {
        let root = Path::new("/home/u/.omp/agent/sessions");
        let outside = PathBuf::from(format!("/tmp/elsewhere/{STEM}.jsonl"));
        let wrong_ext = root.join(format!("-dev-proj/{STEM}/notes.txt"));
        let no_ext = root.join("-dev-proj/README");
        let advisor = root.join(format!("-dev-proj/{STEM}/__advisor.jsonl"));
        let got = snap_of(root, vec![outside, wrong_ext, no_ext, advisor]);
        assert!(got.is_empty());
    }

    #[test]
    fn live_ids_for_missing_root_is_some_empty_not_a_failure() {
        // canonicalize() fails on a nonexistent dir, but an ABSENT root is not
        // a probe failure — `None` would freeze the negative-vouch ledger
        // forever on machines that never ran omp.
        let missing = Path::new("/definitely/not/a/real/.omp/agent/sessions");
        let snap = live_omp_session_ids(missing).expect("absent root is not a probe failure");
        assert!(snap.is_empty());
    }

    #[test]
    fn live_ids_for_unrelated_root_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let snap =
            live_omp_session_ids(dir.path()).expect("a healthy system's enumeration must succeed");
        assert!(snap.is_empty());
    }

    /// An open session is alive, and one closed is told as over, not as unknown.
    #[cfg(windows)]
    #[test]
    fn a_session_is_alive_while_its_transcript_is_held() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("-dev-proj");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join(format!("{STEM}.jsonl"));
        let id = omp_id_from_path(&crate::source::jsonl::id_path(&path));
        let me = i32::try_from(std::process::id()).unwrap();
        let open = std::fs::File::create(&path).unwrap();
        let look = || held_sessions(root.path(), |pid| pid == me).expect("Windows can say");
        assert_eq!(look().pids(&id), [me]);
        drop(open);
        assert!(!look().contains(&id));
        let again = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut &again, b"{}").unwrap();
        assert_eq!(look().pids(&id), [me], "taken up again");
    }

    /// Miss-only, like codex's: a HIT needs an fd held by a process the probe
    /// recognizes (`bun`/`omp`), which a test binary is not.
    #[cfg(unix)]
    #[test]
    fn pid_for_session_misses_on_unknown_session() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(pid_for_session(root.path(), "any-session"), None);
    }

    /// The process with the transcript open is the session's, a subagent's too,
    /// and one nobody holds has none.
    #[cfg(windows)]
    #[test]
    fn pid_for_session_is_the_process_holding_its_transcript() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("-dev-proj");
        std::fs::create_dir_all(project.join(STEM)).unwrap();
        let session = project.join(format!("{STEM}.jsonl"));
        let child = project.join(STEM).join("Alpha.jsonl");
        let held = [&session, &child].map(|path| std::fs::File::create(path).unwrap());
        let me = i32::try_from(std::process::id()).unwrap();
        let id = |path: &Path| omp_id_from_path(path);
        assert_eq!(pid_for_session(root.path(), &id(&session)), Some(me));
        assert_eq!(pid_for_session(root.path(), &id(&child)), Some(me));
        drop(held);
        assert_eq!(pid_for_session(root.path(), &id(&session)), None);
        assert_eq!(pid_for_session(root.path(), "any-session"), None);
    }
}
