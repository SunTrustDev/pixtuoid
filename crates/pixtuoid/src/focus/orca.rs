//! An agent in an Orca pane (<https://github.com/stablyai/orca>): its shell runs
//! under Orca's terminal daemon, which owns no window, so the ancestor walk ends
//! nowhere, and raising Orca alone would show whichever tab was last open. The
//! pane is named in the environment Orca starts it with, and Orca's own CLI
//! shows it.

use std::process::{Command, Stdio};

use serde_json::Value;

/// The variable Orca names a pane's shell with: its tab's id, `:`, its leaf's.
/// Unlike `ORCA_TERMINAL_HANDLE` it outlives a restart of Orca.
#[cfg(any(windows, test))]
const PANE_KEY: &str = "ORCA_PANE_KEY";

/// The pane an agent runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pane {
    tab: String,
    leaf: String,
}

impl Pane {
    /// The pane named by `vars`, one process's `NAME=value` pairs. Read on
    /// Windows alone so far: elsewhere `orca` may be GNOME's screen reader, and
    /// the CLI goes by another name.
    #[cfg(any(windows, test))]
    pub(crate) fn from_env<'a>(vars: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let key = (vars.into_iter())
            .filter_map(|var| var.split_once('='))
            .find_map(|(name, value)| (name == PANE_KEY).then_some(value))?;
        let (tab, leaf) = key.split_once(':')?;
        (!tab.is_empty() && !leaf.is_empty()).then(|| Self {
            tab: tab.to_owned(),
            leaf: leaf.to_owned(),
        })
    }

    /// The handle Orca's `terminal list` gives this pane now.
    fn handle(&self, list: &Value) -> Option<String> {
        list["result"]["terminals"]
            .as_array()?
            .iter()
            .find(|t| t["tabId"] == self.tab.as_str() && t["leafId"] == self.leaf.as_str())?
            ["handle"]
            .as_str()
            .map(str::to_owned)
    }
}

/// The pid of Orca's window, `None` while it isn't running, and the handle it
/// gives `pane` now. Asked at once: each is a run of the CLI.
pub(crate) fn locate(pane: &Pane) -> (Option<i32>, Option<String>) {
    std::thread::scope(|both| {
        let list = both.spawn(|| orca(&["terminal", "list", "--limit", "1000"]));
        let window = orca(&["status"])
            .and_then(|status| status["result"]["app"]["pid"].as_i64())
            .and_then(|pid| i32::try_from(pid).ok());
        let handle = (list.join().ok().flatten()).and_then(|list| pane.handle(&list));
        (window, handle)
    })
}

/// Have Orca show the pane `handle` names; whether it says it did.
pub(crate) fn show(handle: &str) -> bool {
    // `ok` alone is a request taken, which no window may have answered. On a busy
    // machine the window can miss Orca's own deadline, and make the next.
    (0..2).any(|_| {
        orca(&["terminal", "switch", "--terminal", handle])
            .is_some_and(|reply| reply["result"]["focus"]["navigated"] == true)
    })
}

/// What Orca's CLI answers `args`, as JSON; `None` where it can't run.
fn orca(args: &[&str]) -> Option<Value> {
    let mut command = Command::new("orca");
    command
        .args(args)
        .arg("--json")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A host with no console of its own would flash one per call.
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    serde_json::from_slice(&command.output().ok()?.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_is_read_from_its_environment() {
        let pane = Pane::from_env(["PATH=C:\\bin", "ORCA_PANE_KEY=tab-1:leaf-2", "X="]);
        assert_eq!(
            pane,
            Some(Pane {
                tab: "tab-1".into(),
                leaf: "leaf-2".into()
            })
        );
        for vars in [
            &["PATH=/bin"][..],
            &["ORCA_PANE_KEY="],
            &["ORCA_PANE_KEY=tab"],
            &["ORCA_PANE_KEY=:leaf"],
            &["NOT_ORCA_PANE_KEY=a:b"],
        ] {
            assert_eq!(Pane::from_env(vars.iter().copied()), None, "{vars:?}");
        }
    }

    #[test]
    fn a_panes_handle_is_the_one_listed_for_its_tab_and_leaf() {
        let list = serde_json::json!({"ok": true, "result": {"terminals": [
            {"handle": "term_a", "tabId": "t", "leafId": "other"},
            {"handle": "term_b", "tabId": "t", "leafId": "l"},
        ]}});
        let pane = |leaf: &str| Pane {
            tab: "t".into(),
            leaf: leaf.into(),
        };
        assert_eq!(pane("l").handle(&list).as_deref(), Some("term_b"));
        assert_eq!(pane("gone").handle(&list), None);
        assert_eq!(pane("l").handle(&serde_json::json!({"ok": false})), None);
    }
}
