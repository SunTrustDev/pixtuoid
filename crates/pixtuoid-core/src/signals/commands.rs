//! What a shell script does, as far as the office tells it: which of its
//! commands build, test, commit, merge, push or release. A script is read as
//! bash reads it, only far enough to tell its commands apart, so a build named
//! inside a quoted message or a here-document is none.

use super::{RunKind, one_line};

/// What a command does that the office shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Act {
    /// It builds or tests.
    Run(Ran),
    /// It commits, under this subject.
    Commit(String),
    /// It merges this branch into the one checked out.
    Merge(String),
    /// It merges this pull request on the server.
    MergeRequest(String),
    /// It names a version, on this machine alone.
    Tag(String),
    /// It pushes.
    Push(Pushed),
    /// It publishes this.
    Release(String),
}

/// A build or a test run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ran {
    pub(super) kind: RunKind,
    /// What runs, as a person would say it.
    pub(super) label: String,
    /// The words that tell this run from another of the same program, the
    /// program first.
    pub(super) words: Vec<String>,
}

/// What a push names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Pushed {
    /// The branch it writes, when it says.
    pub(super) branch: Option<String>,
    /// The version tag it writes, when it says.
    pub(super) version: Option<String>,
    /// It pushes the tags there are.
    pub(super) tags: bool,
}

/// One command of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    /// Its program, with a run's subcommand: a success clears a failure of the
    /// same one.
    pub(super) program: String,
    /// What it does, when the office shows it.
    pub(super) act: Option<Act>,
    /// It only looks something up: that it fails says what it looked for isn't
    /// there.
    pub(super) looks: bool,
}

/// The programs whose arguments decide whether they build or test: any of the
/// names, then these words before any other, a flag anywhere, `*` for the rest
/// of a word.
struct Row(&'static [&'static str], &'static [&'static str], RunKind);

const RUNS: &[Row] = {
    use RunKind::{Build, Test};
    const NODE: &[&str] = &["npm", "pnpm", "yarn", "bun"];
    const GRADLE: &[&str] = &["gradle", "gradlew"];
    const UNITY: &[&str] = &["unity"];
    &[
        Row(&["cargo"], &["test"], Test),
        Row(&["cargo"], &["t"], Test),
        Row(&["cargo"], &["nextest", "run"], Test),
        Row(&["cargo"], &["build"], Build),
        Row(&["cargo"], &["b"], Build),
        Row(&["cargo"], &["check"], Build),
        Row(&["cargo"], &["clippy"], Build),
        Row(&["cmake"], &["--build"], Build),
        Row(
            &["ninja", "msbuild", "make", "nmake", "mingw32-make"],
            &[],
            Build,
        ),
        Row(
            &["ctest", "pytest", "py.test", "unittest", "tox"],
            &[],
            Test,
        ),
        Row(NODE, &["test"], Test),
        Row(NODE, &["run", "test*"], Test),
        Row(NODE, &["build"], Build),
        Row(NODE, &["run", "build*"], Build),
        Row(&["tsc", "vue-tsc"], &[], Build),
        Row(&["vite", "next", "astro"], &["build"], Build),
        Row(&["vitest", "jest", "mocha"], &[], Test),
        Row(&["playwright", "deno"], &["test"], Test),
        Row(&["node"], &["--test"], Test),
        Row(&["go", "dotnet", "swift"], &["test"], Test),
        Row(&["go", "dotnet", "swift"], &["build"], Build),
        Row(&["dotnet"], &["publish"], Build),
        Row(&["just"], &["test*"], Test),
        Row(&["just"], &["build*"], Build),
        Row(GRADLE, &["test*"], Test),
        Row(GRADLE, &["check"], Test),
        Row(GRADLE, &["build"], Build),
        Row(GRADLE, &["assemble*"], Build),
        Row(&["mvn"], &["test"], Test),
        Row(&["mvn"], &["package"], Build),
        Row(UNITY, &["-runtests"], Test),
        Row(UNITY, &["-batchmode"], Build),
        Row(UNITY, &["test"], Test),
        Row(UNITY, &["command", "test", "run"], Test),
        Row(UNITY, &["build"], Build),
        Row(UNITY, &["recompile"], Build),
        Row(&["gh"], &["run", "watch"], Build),
    ]
};

/// Flags with which a program of [`RUNS`] only answers a question.
const ASKING: &[&str] = &[
    "--help",
    "-h",
    "--version",
    "--list",
    "--collect-only",
    "--dry-run",
];

/// `ninja`'s own: a dry run and its subtools.
const NINJA_ASKING: &[&str] = &["-n", "-t"];

/// Flags whose value is a word of its own, which names no subcommand.
const VALUED: &[&str] = &[
    "-C",
    "-c",
    "-p",
    "-j",
    "-k",
    "-f",
    "--package",
    "--manifest-path",
    "--project-path",
    "--target-dir",
    "--git-dir",
    "--work-tree",
];

/// Flags that change how a run is shown or paced, never what it covers.
const PACING: &[&str] = &[
    "-q",
    "--quiet",
    "-v",
    "--verbose",
    "--no-fail-fast",
    "--locked",
    "--offline",
];

/// Programs that run the script named after them, whose own name then says what
/// it does.
const INTERPRETERS: &[&str] = &[
    "python",
    "python3",
    "py",
    "node",
    "bun",
    "deno",
    "bash",
    "sh",
    "zsh",
    "pwsh",
    "powershell",
];

/// The extensions a script is known by.
const SCRIPTS: &[&str] = &["py", "js", "mjs", "ts", "sh", "ps1", "cmd", "bat"];

/// Shells that take a script as an argument, and the flags before it.
const SHELLS: &[&str] = &["bash", "sh", "zsh", "cmd", "powershell", "pwsh"];
const SCRIPT_FLAGS: &[&str] = &["-c", "-lc", "/c", "//c", "-command"];

/// Words a shell reads before a command.
const KEYWORDS: &[&str] = &[
    "if", "then", "elif", "else", "while", "until", "do", "!", "{", "}", "time",
];

/// Programs that run the command after them, past flags of their own.
const WRAPPERS: &[&str] = &[
    "command", "exec", "nohup", "sudo", "env", "setsid", "stdbuf", "npx", "bunx", "xvfb-run",
    "nice", "ionice", "timeout", "flock",
];

/// Programs with a runner subcommand, which runs the command after it.
const RUNNERS: &[(&str, &str)] = &[
    ("uv", "run"),
    ("poetry", "run"),
    ("pipenv", "run"),
    ("npm", "exec"),
    ("pnpm", "exec"),
    ("pnpm", "dlx"),
    ("bun", "x"),
];

/// Programs that look, move files or pace a script. One failing means a file
/// or a match isn't there, which an agent asks all day.
const LOOKS: &[&str] = &[
    "grep", "rg", "egrep", "fgrep", "findstr", "diff", "cmp", "test", "[", "[[", "ls", "dir",
    "cat", "head", "tail", "sed", "awk", "wc", "stat", "file", "find", "fd", "which", "where",
    "type", "command", "pgrep", "ps", "jq", "cut", "sort", "uniq", "tr", "nl", "echo", "printf",
    "cd", "pwd", "readlink", "realpath", "tree", "du", "df", "sleep", "true", "false", "kill",
    "pkill", "taskkill", "tasklist", "rm", "mkdir", "cp", "mv", "touch", "read", "wait", "export",
    "unset", "set", "gh", "ssh", "exit", "break", "continue", "return",
];

/// What `git` does that can fail at something, rather than look.
const GIT_WORK: &[&str] = &[
    "push",
    "merge",
    "commit",
    "rebase",
    "cherry-pick",
    "apply",
    "am",
    "pull",
    "clone",
];

/// The names a repository's main branch has.
pub(super) const MAIN: &[&str] = &["main", "master"];

/// The longest script read; past it a script is data.
pub(super) const SCRIPT_MAX: usize = 64 * 1024;

/// How deep a script in a script is followed.
const NESTED_MAX: u8 = 2;

/// The commands of `script`, in order.
pub(super) fn steps(script: &str) -> Vec<Step> {
    let mut out = Vec::new();
    steps_into(script, NESTED_MAX, &mut out);
    out
}

fn steps_into(script: &str, depth: u8, out: &mut Vec<Step>) {
    if script.len() > SCRIPT_MAX {
        return;
    }
    for words in statements(script) {
        let words = unwrapped(&words);
        let Some(first) = words.first() else {
            continue;
        };
        let program = program(first);
        if let Some(inner) = nested(&program, words)
            && depth > 0
        {
            steps_into(&inner, depth - 1, out);
            continue;
        }
        let act = act(&program, words);
        let looks = act.is_none()
            && if program == "git" {
                args(words)
                    .first()
                    .is_none_or(|sub| !GIT_WORK.contains(sub))
            } else {
                LOOKS.contains(&program.as_str())
            };
        let program = match &act {
            Some(Act::Run(run)) => match run.kind {
                RunKind::Build => format!("{program} build"),
                RunKind::Test => format!("{program} test"),
            },
            _ => program,
        };
        out.push(Step {
            program,
            act,
            looks,
        });
    }
}

/// The script a shell is given as an argument.
fn nested(program: &str, words: &[String]) -> Option<String> {
    if !SHELLS.contains(&program) {
        return None;
    }
    let flag = words
        .iter()
        .position(|w| SCRIPT_FLAGS.contains(&w.to_ascii_lowercase().as_str()))?;
    Some(words.get(flag + 1..)?.join(" "))
}

/// A program's bare name.
fn program(word: &str) -> String {
    let name = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_ascii_lowercase();
    [".exe", ".cmd", ".bat"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .map(str::to_owned)
        .unwrap_or(name)
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `words` from the command they come down to, past keywords, assignments and
/// whatever only runs another command.
fn unwrapped(mut words: &[String]) -> &[String] {
    /// Past flags, those of `valued` with their value.
    fn past_flags<'a>(mut words: &'a [String], valued: &[&str]) -> &'a [String] {
        while let Some(flag) = words.first().filter(|w| w.starts_with('-')) {
            let taken = 1 + usize::from(valued.contains(&flag.as_str()));
            words = words.get(taken..).unwrap_or_default();
        }
        words
    }
    while let Some((first, rest)) = words.split_first() {
        if KEYWORDS.contains(&first.as_str()) || is_assignment(first) {
            words = rest;
            continue;
        }
        let name = program(first);
        // `command -v` and `-V` ask whether a program is there.
        if name == "command" && rest.first().is_some_and(|w| w.eq_ignore_ascii_case("-v")) {
            return words;
        }
        if WRAPPERS.contains(&name.as_str()) {
            let after = past_flags(rest, &["-n", "-k", "-s", "-w", "-u"]);
            // A duration, a lock file.
            let own = usize::from(matches!(name.as_str(), "timeout" | "flock"));
            words = after.get(own..).unwrap_or_default();
            continue;
        }
        if let Some(sub) = rest.first()
            && RUNNERS.contains(&(name.as_str(), sub.as_str()))
        {
            words = past_flags(
                &rest[1..],
                &["--with", "--python", "-p", "--extra", "--group"],
            );
            continue;
        }
        if matches!(name.as_str(), "python" | "python3" | "py")
            && let Some(module) = rest.iter().position(|w| w == "-m")
            && rest[..module].iter().all(|w| w.starts_with('-'))
        {
            words = &rest[module + 1..];
            continue;
        }
        // A script of the project's own that sets its toolchain up.
        let is_script = [".cmd", ".bat", ".sh"]
            .iter()
            .any(|ext| first.ends_with(ext));
        if is_script
            && let Some(next) = rest.first()
            && RUNS
                .iter()
                .any(|Row(names, ..)| names.contains(&program(next).as_str()))
        {
            words = rest;
            continue;
        }
        return words;
    }
    words
}

/// `words` past the program without its flags and their values.
fn args(words: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut words = words.iter().skip(1);
    while let Some(word) = words.next() {
        if VALUED.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with(['-', '+']) {
            out.push(word.as_str());
        }
    }
    out
}

/// What the command `words` of `program` does, when the office shows it.
fn act(program: &str, words: &[String]) -> Option<Act> {
    let has = |flag: &str| words.iter().any(|w| w == flag);
    if ASKING.iter().any(|flag| has(flag)) {
        return None;
    }
    match program {
        "git" => return git(words),
        "gh" => match args(words)[..] {
            // Merged later, by the server, once its checks pass.
            ["pr", "merge", ..] if has("--auto") => return None,
            ["pr", "merge", ref rest @ ..] => {
                let which = rest.first().copied().unwrap_or_default();
                return Some(Act::MergeRequest(which.to_owned()));
            }
            ["release", "create", tag, ..] => return Some(Act::Release(tag.to_owned())),
            _ => {}
        },
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" if args(words).first() == Some(&"publish") => {
            return Some(Act::Release(label(words)));
        }
        "ninja" if NINJA_ASKING.iter().any(|flag| has(flag)) => return None,
        _ => {}
    }
    let kind = run_kind(program, words)?;
    Some(Act::Run(Ran {
        kind,
        label: label(words),
        words: telling(program, words),
    }))
}

fn run_kind(program: &str, words: &[String]) -> Option<RunKind> {
    let args = args(words);
    let row = RUNS.iter().find(|Row(names, wanted, _)| {
        let mut args = args.iter();
        names.contains(&program)
            && wanted.iter().all(|want| {
                if want.starts_with('-') {
                    return words.iter().any(|w| w.eq_ignore_ascii_case(want));
                }
                args.next().is_some_and(|arg| match want.strip_suffix('*') {
                    Some(stem) => arg.starts_with(stem),
                    None => arg == want,
                })
            })
    });
    if let Some(Row(_, _, kind)) = row {
        return Some(*kind);
    }
    let script = if INTERPRETERS.contains(&program) {
        // The first of them alone: what follows is the script's own.
        words[1..].iter().find(|w| !w.starts_with('-'))
    } else {
        words.first()
    };
    if let Some(kind) = script.and_then(|name| script_kind(name)) {
        return Some(kind);
    }
    let waits = ["wait", "watch", "follow", "build"];
    let jenkins = words
        .iter()
        .any(|w| w.to_ascii_lowercase().contains("jenkins"));
    (jenkins && !LOOKS.contains(&program) && args.iter().any(|arg| waits.contains(arg)))
        .then_some(RunKind::Build)
}

/// What a script does by its own name.
fn script_kind(path: &str) -> Option<RunKind> {
    let name = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let (stem, ext) = name.rsplit_once('.')?;
    if !SCRIPTS.contains(&ext) {
        return None;
    }
    let tests = ["test", "check"].iter().any(|word| stem.starts_with(word))
        || ["_test", "-test", ".test", ".spec"]
            .iter()
            .any(|word| stem.ends_with(word));
    if tests {
        Some(RunKind::Test)
    } else {
        stem.starts_with("build").then_some(RunKind::Build)
    }
}

/// A command as a person would say it: a path by its last part alone.
fn label(words: &[String]) -> String {
    let short: Vec<&str> = words
        .iter()
        .map(|word| {
            if word.starts_with('-') {
                word
            } else {
                last_part(word)
            }
        })
        .collect();
    one_line(&short.join(" "))
}

fn last_part(word: &str) -> &str {
    word.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
}

fn telling(program: &str, words: &[String]) -> Vec<String> {
    let mut out = vec![program.to_owned()];
    let mut rest = words.iter().skip(1);
    while let Some(word) = rest.next() {
        if word == "-j" || word == "-k" {
            rest.next();
        } else if !PACING.contains(&word.as_str()) && !word.starts_with("-j") {
            out.push(word.clone());
        }
    }
    out
}

fn git(words: &[String]) -> Option<Act> {
    let has = |flags: &[&str]| words.iter().any(|w| flags.contains(&w.as_str()));
    let all = args(words);
    let (&sub, rest) = all.split_first()?;
    match sub {
        "commit" => {
            let message = words.iter().position(|w| {
                w == "--message" || (w.starts_with('-') && !w.starts_with("--") && w.ends_with('m'))
            })?;
            let subject = words.get(message + 1)?.lines().next()?;
            Some(Act::Commit(one_line(subject)))
        }
        "merge" => {
            if has(&["--abort", "--quit", "--continue"]) {
                return None;
            }
            // `-m`'s message is no branch.
            let message = words
                .iter()
                .position(|w| w == "-m")
                .and_then(|at| words.get(at + 1));
            let branch = rest.iter().find(|arg| message.is_none_or(|m| m != **arg))?;
            // Bringing the main branch in ships nothing.
            let own = last_part(branch);
            (!MAIN.contains(&own) && !branch.starts_with("upstream/") && !branch.starts_with('@'))
                .then(|| Act::Merge((*branch).to_owned()))
        }
        "tag" => {
            if has(&[
                "-l",
                "-d",
                "--delete",
                "--contains",
                "--points-at",
                "--merged",
                "-v",
            ]) {
                return None;
            }
            rest.iter()
                .find(|arg| is_version(arg))
                .map(|tag| Act::Tag((*tag).to_owned()))
        }
        "push" => {
            if has(&["--delete", "-d"]) {
                return None;
            }
            let mut pushed = Pushed {
                tags: has(&["--tags", "--follow-tags"]),
                ..Pushed::default()
            };
            for refspec in rest.iter().skip(1) {
                let to = refspec.rsplit(':').next().unwrap_or(refspec);
                let name = to
                    .trim_start_matches('+')
                    .trim_start_matches("refs/heads/")
                    .trim_start_matches("refs/tags/");
                if refspec.starts_with(':') || name.is_empty() {
                    return None;
                }
                if is_version(name) {
                    pushed.version = Some(name.to_owned());
                } else if name != "HEAD" {
                    pushed.branch = Some(name.to_owned());
                }
            }
            Some(Act::Push(pushed))
        }
        _ => None,
    }
}

/// Whether a tag names a version, as `v1.2` or `1.2.0-beta` do.
fn is_version(tag: &str) -> bool {
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    tag.starts_with(|c: char| c.is_ascii_digit()) && tag.contains('.')
}

/// The commands of `script` as their words, unquoted, without redirections.
fn statements(script: &str) -> Vec<Vec<String>> {
    let mut reader = Reader {
        rest: script,
        out: Vec::new(),
        words: Vec::new(),
        word: None,
        documents: Vec::new(),
        next: Next::Word,
    };
    reader.read();
    reader.out
}

/// What the next word is.
#[derive(PartialEq, Eq)]
enum Next {
    Word,
    /// Where a redirection goes.
    Target,
    /// What a here-document ends with.
    Delimiter,
}

struct Reader<'a> {
    rest: &'a str,
    out: Vec<Vec<String>>,
    words: Vec<String>,
    word: Option<String>,
    documents: Vec<String>,
    next: Next,
}

impl Reader<'_> {
    fn read(&mut self) {
        while let Some(c) = self.take() {
            match c {
                '\\' => match self.take() {
                    Some('\n') | None => {}
                    Some(escaped) => self.push(escaped),
                },
                '\'' => {
                    let end = self.rest.find('\'').unwrap_or(self.rest.len());
                    self.append(end);
                    self.take();
                }
                '"' => self.quoted(),
                '`' => {
                    let end = self.rest.find('`').unwrap_or(self.rest.len());
                    self.append(end);
                    self.take();
                }
                '$' if self.rest.starts_with('(') => {
                    self.push('$');
                    self.substitution();
                }
                '#' if self.word.is_none() => {
                    let end = self.rest.find('\n').unwrap_or(self.rest.len());
                    self.rest = &self.rest[end..];
                }
                '<' if self.rest.starts_with('(') => self.substitution(),
                '<' => {
                    self.end_word();
                    if self.eat("<<") {
                        self.next = Next::Target;
                    } else if self.eat("<") {
                        self.eat("-");
                        self.next = Next::Delimiter;
                    } else {
                        self.next = Next::Target;
                    }
                }
                '>' => self.redirect(),
                '&' if self.rest.starts_with('>') => {
                    self.take();
                    self.redirect();
                }
                '\n' => {
                    self.end_statement();
                    self.skip_documents();
                }
                ';' | '|' | '&' | '(' | ')' => self.end_statement(),
                c if c.is_whitespace() => self.end_word(),
                c => self.push(c),
            }
        }
        self.end_statement();
    }

    fn take(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    fn eat(&mut self, text: &str) -> bool {
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    /// The next `len` bytes, as they are.
    fn append(&mut self, len: usize) {
        let (text, rest) = self.rest.split_at(len);
        self.word.get_or_insert_default().push_str(text);
        self.rest = rest;
    }

    fn quoted(&mut self) {
        self.word.get_or_insert_default();
        while let Some(c) = self.take() {
            match c {
                '"' => return,
                '\\' if self.rest.starts_with(['"', '\\', '$', '`']) => {
                    let escaped = self.take();
                    escaped.into_iter().for_each(|c| self.push(c));
                }
                '$' if self.rest.starts_with('(') => {
                    self.push('$');
                    self.substitution();
                }
                c => self.push(c),
            }
        }
    }

    /// A substitution, up to the parenthesis that closes it.
    fn substitution(&mut self) {
        let mut depth = 0usize;
        while let Some(c) = self.take() {
            self.push(c);
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return;
            }
        }
    }

    fn redirect(&mut self) {
        // The number before it names a stream.
        if self
            .word
            .as_ref()
            .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
        {
            self.word = None;
        }
        self.end_word();
        while self.eat(">") || self.eat("|") {}
        if self.eat("&") {
            let stream = self
                .rest
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
            self.rest = stream;
        } else {
            self.next = Next::Target;
        }
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else {
            return;
        };
        match std::mem::replace(&mut self.next, Next::Word) {
            Next::Word => self.words.push(word),
            Next::Target => {}
            Next::Delimiter => self.documents.push(word),
        }
    }

    fn end_statement(&mut self) {
        self.end_word();
        self.next = Next::Word;
        if !self.words.is_empty() {
            self.out.push(std::mem::take(&mut self.words));
        }
    }

    /// Past the here-documents the line that just ended opened.
    fn skip_documents(&mut self) {
        for end in std::mem::take(&mut self.documents) {
            while !self.rest.is_empty() {
                let (line, rest) = self.rest.split_once('\n').unwrap_or((self.rest, ""));
                self.rest = rest;
                if line.trim() == end {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acts(script: &str) -> Vec<Act> {
        steps(script)
            .into_iter()
            .filter_map(|step| step.act)
            .collect()
    }

    fn kinds(script: &str) -> Vec<RunKind> {
        acts(script)
            .into_iter()
            .filter_map(|act| match act {
                Act::Run(run) => Some(run.kind),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_run_is_known_through_what_wraps_it() {
        for script in [
            "cargo test -p core",
            "cd /w/app && RUST_LOG=debug cargo +nightly test 2>&1 | tail -5",
            "flock -w 60 x.lock timeout 300 cargo test",
            "uv run --with rich pytest -q",
            "python -m pytest tests",
            "bash -c 'cd x; npm test'",
            "if ! ctest --output-on-failure; then echo no; fi",
            "python tools/test_items.py",
        ] {
            assert_eq!(kinds(script), [RunKind::Test], "{script}");
        }
        for script in [
            "cmake --build out -j 8",
            "tools/fast.cmd ninja -C out",
            "pnpm run build:web",
            "npx tsc --noEmit",
            "./build.sh --release",
            "unity recompile --timeout 200",
        ] {
            assert_eq!(kinds(script), [RunKind::Build], "{script}");
        }
    }

    #[test]
    fn a_run_only_talked_about_is_none() {
        for script in [
            "echo 'cargo test'",
            "grep -rn \"cargo test\" docs",
            "git commit -m 'make npm test pass; cargo build'",
            "cat <<'EOF' > notes\ncargo test\nEOF\nls",
            "# cargo test\nls",
            "ninja -C out -t targets all",
            "cargo test --help",
            "cmake -S . -B out",
            "cargo fmt --all",
            "ssh ci 'cargo build'",
        ] {
            assert_eq!(kinds(script), [], "{script}");
        }
    }

    #[test]
    fn a_label_names_the_run_without_its_wrapping() {
        let Act::Run(run) = acts("cd /w && flock a.lock ninja -C /w/deep/out all").remove(0) else {
            panic!("a run");
        };
        assert_eq!(run.label, "ninja -C out all");
    }

    #[test]
    fn a_push_says_what_it_writes() {
        let push = |script: &str| match acts(script).pop() {
            Some(Act::Push(pushed)) => Some(pushed),
            _ => None,
        };
        let branch = |script: &str| push(script).and_then(|p| p.branch);
        assert_eq!(
            branch("git push -q origin fix/x:main").as_deref(),
            Some("main")
        );
        assert_eq!(
            branch("git -C ../app push origin abc:refs/heads/main").as_deref(),
            Some("main")
        );
        assert_eq!(push("git push").map(|p| p.branch), Some(None));
        assert_eq!(
            push("git push origin v1.4.0")
                .and_then(|p| p.version)
                .as_deref(),
            Some("v1.4.0")
        );
        for deletes in [
            "git push origin --delete old",
            "git push origin :old",
            "git push --dry-run",
        ] {
            assert_eq!(push(deletes), None, "{deletes}");
        }
    }

    #[test]
    fn bringing_the_main_branch_in_is_no_merge() {
        assert_eq!(
            acts("git merge --no-edit fix/x"),
            [Act::Merge("fix/x".into())]
        );
        for script in [
            "git merge origin/main",
            "git merge --abort",
            "git merge -q upstream/dev",
        ] {
            assert_eq!(acts(script), [], "{script}");
        }
        assert_eq!(acts("gh pr merge 12 --auto"), []);
        assert_eq!(
            acts("gh pr merge 12 --squash"),
            [Act::MergeRequest("12".into())]
        );
    }

    #[test]
    fn what_only_looks_is_told_from_what_works() {
        let looks = |script: &str| steps(script).pop().map(|step| step.looks);
        for script in [
            "grep x y",
            "git diff --exit-code",
            "command -v cargo",
            "ls nowhere",
        ] {
            assert_eq!(looks(script), Some(true), "{script}");
        }
        for script in ["python make.py", "cargo test", "git push", "node -e 'x'"] {
            assert_eq!(looks(script), Some(false), "{script}");
        }
    }

    #[test]
    fn a_script_cut_anywhere_is_read_without_a_panic() {
        let script = "a \"b $(c 'd') `e`\" <<X 2>&1 | f é && g > h; (i)\nX\nj \\";
        for (at, _) in script.char_indices() {
            steps(&script[..at]);
            steps(&script[at..]);
        }
    }
}
