//! What one line of an omp transcript says about its agent, beyond what
//! [`crate::source::omp`] tells the reducer. Most of a transcript is output
//! nothing here needs, so a line is told apart by its first bytes, which omp
//! writes in a fixed order, and parsed only when it can say something.

use std::borrow::Cow;

use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};

use super::commands::{MAIN, SCRIPT_MAX, Step, steps};
use super::one_line;
use crate::id::fnv1a;
use crate::source::decoder::rfc3339_to_epoch;
use crate::source::omp::{SOURCE_NAME, decode_omp_line};

/// How much of a line tells which it is: a message's stamp, role, call and tool.
pub(super) const HEAD_BYTES: usize = 1024;

/// How far from a line's end the stamp of one that carries its own data first is.
const TAIL_BYTES: usize = 512;

/// What a line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Note {
    pub(super) at_ms: u64,
    /// The entry's own, which a copy of it in a forked session keeps.
    pub(super) id: u64,
    pub(super) what: What,
}

/// A call's id, a job's or a service's, hashed.
pub(super) type Key = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    /// The session's folder.
    Opened {
        cwd: String,
    },
    /// Its title, as its slot's label.
    Titled(String),
    /// A process took the session up, so nothing an earlier one ran still does.
    Resumed,
    Exited,
    /// The user, or something in their place, asked for work.
    Prompted,
    /// The model answered.
    Turn {
        calls: Vec<Call>,
        tokens: u64,
        /// It ends its work there.
        rests: bool,
    },
    /// A call began. Its command is left out where the line cuts it short.
    Began(Call),
    /// A call returned.
    Ended {
        call: Key,
        end: End,
    },
    /// What a call left running is over.
    Settled {
        call: Key,
        verdict: Box<Verdict>,
    },
    /// What became of jobs.
    Jobs(Vec<Job>),
    /// Services that ended.
    ServicesEnded(Vec<Key>),
    /// A message arrived.
    Heard {
        from: String,
        text: String,
    },
    /// A call waits for the user's approval, or no longer does.
    Approval {
        call: Key,
        asked: bool,
    },
}

/// A tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Call {
    pub(super) key: Key,
    pub(super) tool: Tool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Tool {
    /// It waits for jobs or messages.
    Wait,
    /// It asks the user.
    Ask,
    /// It writes to another agent, by this name.
    Tell(String),
    /// It runs a script; `None` while its text isn't known.
    Script(Option<Vec<Step>>),
    /// It writes its plan, or adds to it.
    Plan,
    /// It searches the web.
    Research,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum End {
    Done(Box<Verdict>),
    /// It goes on as these jobs, one but for helpers.
    Background(Vec<Job>),
    /// It started this service.
    Service(Key),
    /// Its plan was written: the item under way.
    Planned(Option<String>),
    /// A wait is over: whether anything came of it, and the jobs it told of.
    Waited {
        idle: bool,
        jobs: Vec<Job>,
    },
}

/// A job as a line tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Job {
    pub(super) key: Key,
    pub(super) state: JobState,
    /// The helper that does it, by name.
    pub(super) helper: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JobState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// How a call went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Verdict {
    pub(super) outcome: Outcome,
    /// The commands that ran, with whether each passed, when the shell told;
    /// `None` leaves that to what was asked and to [`outcome`](Self::outcome).
    pub(super) ran: Option<Vec<(Step, bool)>>,
    /// The tool, for one that runs no script.
    pub(super) tool: Option<String>,
    /// The line that says what failed.
    pub(super) error: Option<String>,
    /// The output names the main branch as the one pushed or checked out.
    pub(super) on_main: bool,
    /// The output says there was nothing to push.
    pub(super) nothing_pushed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Outcome {
    Passed,
    Failed,
    /// Neither: refused before it ran, stopped, or not a program's to say.
    #[default]
    Unknown,
}

/// The tools beside the shell and the notebook whose failure means work fails.
/// The rest refuse an edit or miss a file, which says nothing.
fn is_judged(tool: &str) -> bool {
    tool == "web_search" || tool.starts_with("mcp__")
}

/// The first string `key` has in `head`; omp writes a line's own fields before
/// any text it carries.
fn field<'a>(head: &'a [u8], key: &str) -> Option<&'a str> {
    let at = find(head, format!("\"{key}\":\"").as_bytes())? + key.len() + 4;
    until_quote(&head[at..])
}

/// [`field`]'s last in `tail`.
fn last_field<'a>(tail: &'a [u8], key: &str) -> Option<&'a str> {
    let wanted = format!("\"{key}\":\"");
    let at = tail
        .windows(wanted.len())
        .rposition(|w| w == wanted.as_bytes())?
        + wanted.len();
    until_quote(&tail[at..])
}

fn find(within: &[u8], wanted: &[u8]) -> Option<usize> {
    within.windows(wanted.len()).position(|w| w == wanted)
}

fn until_quote(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|&b| b == b'"')?;
    std::str::from_utf8(&bytes[..end]).ok()
}

fn head_of(line: &[u8]) -> &[u8] {
    &line[..line.len().min(HEAD_BYTES)]
}

/// When `line` was written. An entry with data of its own has its stamp last.
pub(super) fn stamp(line: &[u8]) -> Option<u64> {
    let head = head_of(line);
    let tail = &line[line.len().saturating_sub(TAIL_BYTES)..];
    let stamp = if head.starts_with(b"{\"type\":\"custom") {
        last_field(tail, "timestamp")
    } else {
        field(head, "timestamp")
    };
    epoch_ms(stamp?)
}

fn epoch_ms(stamp: &str) -> Option<u64> {
    u64::try_from(rfc3339_to_epoch(stamp)?.as_millis()).ok()
}

pub(super) fn key(text: &str) -> Key {
    fnv1a(text.bytes().map(u64::from))
}

/// What `line` says; `None` for one that says nothing here.
pub(super) fn decode(line: &[u8]) -> Option<Note> {
    let head = head_of(line);
    let what = match field(head, "type")? {
        "message" => match field(head, "role")? {
            "toolResult" => returned(line, head)?,
            "assistant" => turn(line)?,
            "user" => prompted(line)?,
            _ => return None,
        },
        "custom" => custom(line, field(head, "customType")?)?,
        "custom_message" => told(line, field(head, "customType")?)?,
        "session" => What::Opened {
            cwd: parse::<Opened>(line)?.cwd?,
        },
        "title" | "title_change" => {
            let entry = serde_json::from_slice(line).ok()?;
            decode_omp_line("", SOURCE_NAME, entry)
                .into_iter()
                .find_map(|event| match event {
                    crate::AgentEvent::Rename { label, .. } => Some(What::Titled(label)),
                    _ => None,
                })?
        }
        _ => return None,
    };
    Some(noted(line, what))
}

/// [`decode`] for a line too long to hold, of which `head` is the start: a call
/// it returns is over, and that is all it says.
pub(super) fn decode_cut(head: &[u8], at_ms: u64) -> Option<Note> {
    let head = head_of(head);
    if field(head, "type")? != "message" || field(head, "role")? != "toolResult" {
        return None;
    }
    let what = What::Ended {
        call: key(field(head, "toolCallId")?),
        end: End::Done(Box::default()),
    };
    Some(Note {
        at_ms: stamp(head).unwrap_or(at_ms),
        ..noted(head, what)
    })
}

fn noted(line: &[u8], what: What) -> Note {
    let tail = &line[line.len().saturating_sub(TAIL_BYTES)..];
    let head = head_of(line);
    let id = if head.starts_with(b"{\"type\":\"custom") {
        last_field(tail, "id")
    } else {
        field(head, "id")
    };
    let at_ms = stamp(line).unwrap_or_default();
    let id = id.unwrap_or_default().bytes().map(u64::from);
    Note {
        at_ms,
        id: fnv1a(id.chain([at_ms])),
        what,
    }
}

fn parse<T: DeserializeOwned>(line: &[u8]) -> Option<T> {
    serde_json::from_slice(line).ok()
}

#[derive(Deserialize)]
struct Opened {
    cwd: Option<String>,
}

// --- the model's turns ------------------------------------------------------

#[derive(Deserialize)]
struct TurnLine {
    message: TurnMessage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnMessage {
    #[serde(default)]
    content: Vec<Block>,
    usage: Option<Usage>,
    stop_reason: Option<String>,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default)]
    output: u64,
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    name: Option<String>,
    #[serde(default)]
    arguments: Arguments,
}

/// Of a call's arguments, those that say what it does.
#[derive(Default)]
struct Arguments {
    command: Option<String>,
    path: Option<String>,
    op: Option<String>,
}

impl<'de> Deserialize<'de> for Arguments {
    /// The model writes them, so any shape is read, and a wrong one is empty.
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut value = serde_json::Value::deserialize(from)?;
        let mut text = |name: &str| match value.get_mut(name).map(serde_json::Value::take) {
            Some(serde_json::Value::String(text)) => Some(text),
            _ => None,
        };
        Ok(Self {
            command: text("command"),
            path: text("path"),
            op: text("op"),
        })
    }
}

fn tool(name: &str, arguments: Arguments) -> Tool {
    match name {
        "wait" => Tool::Wait,
        "ask" => Tool::Ask,
        "todo" if matches!(arguments.op.as_deref(), Some("init" | "append")) => Tool::Plan,
        "web_search" => Tool::Research,
        "bash" => Tool::Script(
            (arguments.command)
                .filter(|command| !command.ends_with('…'))
                .map(|command| steps(&command)),
        ),
        "write" => match arguments
            .path
            .as_deref()
            .and_then(|p| p.strip_prefix("agent://"))
        {
            // A deeper path sets an agent's model or effort.
            Some(to) if !to.is_empty() && !to.contains('/') => Tool::Tell(to.to_owned()),
            _ => Tool::Other,
        },
        _ => Tool::Other,
    }
}

fn turn(line: &[u8]) -> Option<What> {
    let message = parse::<TurnLine>(line)?.message;
    let calls: Vec<Call> = message
        .content
        .into_iter()
        .filter(|block| block.kind == "toolCall")
        .filter_map(|block| {
            Some(Call {
                key: key(&block.id?),
                tool: tool(&block.name?, block.arguments),
            })
        })
        .collect();
    // A turn an error ended is tried again.
    let rests = matches!(message.stop_reason.as_deref(), Some("stop" | "aborted"));
    Some(What::Turn {
        rests: rests && calls.is_empty(),
        calls,
        tokens: message.usage.map_or(0, |usage| usage.output),
    })
}

#[derive(Deserialize)]
struct PromptLine {
    message: PromptMessage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptMessage {
    parent_irc: Option<ParentIrc>,
}

#[derive(Deserialize)]
struct ParentIrc {
    from: String,
    body: String,
}

fn prompted(line: &[u8]) -> Option<What> {
    let message = parse::<PromptLine>(line)?.message;
    Some(
        message
            .parent_irc
            .map_or(What::Prompted, |irc| What::Heard {
                from: irc.from,
                text: one_line(&irc.body),
            }),
    )
}

// --- omp's own entries ------------------------------------------------------

#[derive(Deserialize)]
struct DataLine<T> {
    data: T,
}

#[derive(Deserialize)]
struct DetailsLine<T> {
    details: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Began {
    tool_call_id: String,
    tool_name: String,
    #[serde(default)]
    args: Arguments,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Approval {
    tool_call_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settled<'a> {
    tool_call_id: String,
    tool_name: String,
    #[serde(borrow)]
    result: Returned<'a>,
}

fn custom(line: &[u8], kind: &str) -> Option<What> {
    let approval = |asked| {
        let call = key(&parse::<DataLine<Approval>>(line)?.data.tool_call_id);
        Some(What::Approval { call, asked })
    };
    match kind {
        "tool_execution_start" => {
            let began = parse::<DataLine<Began>>(line)?.data;
            Some(What::Began(Call {
                key: key(&began.tool_call_id),
                tool: tool(&began.tool_name, began.args),
            }))
        }
        "job_result" => {
            let settled: DataLine<Settled<'_>> = serde_json::from_slice(line).ok()?;
            let Settled {
                tool_call_id,
                tool_name,
                result,
            } = settled.data;
            Some(What::Settled {
                call: key(&tool_call_id),
                verdict: Box::new(result.verdict(&tool_name)),
            })
        }
        "tool_approval_requested" => approval(true),
        "tool_approval_resolved" => approval(false),
        "session_exit" => Some(What::Exited),
        "session_activation" => Some(What::Resumed),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Incoming {
    from: String,
    message: String,
}

#[derive(Deserialize)]
struct Delivered {
    jobs: Vec<JobLine>,
}

/// A job, as a delivery or a wait's result lists it.
#[derive(Deserialize)]
struct JobLine {
    #[serde(alias = "jobId")]
    id: String,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    #[serde(rename = "agentId")]
    agent: Option<String>,
}

impl From<JobLine> for Job {
    fn from(line: JobLine) -> Self {
        Self {
            key: key(&line.id),
            state: match line.status.as_str() {
                "completed" => JobState::Completed,
                "failed" => JobState::Failed,
                "cancelled" => JobState::Cancelled,
                _ => JobState::Running,
            },
            helper: (line.kind == "task").then(|| line.agent.unwrap_or(line.id)),
        }
    }
}

#[derive(Deserialize)]
struct Services {
    daemons: Vec<Service>,
}

#[derive(Deserialize)]
struct Service {
    key: String,
}

fn told(line: &[u8], kind: &str) -> Option<What> {
    match kind {
        "irc:incoming" => {
            let irc = parse::<DetailsLine<Incoming>>(line)?.details;
            Some(What::Heard {
                from: irc.from,
                text: one_line(&irc.message),
            })
        }
        "async-result" => {
            let jobs = parse::<DetailsLine<Delivered>>(line)?.details.jobs;
            Some(What::Jobs(jobs.into_iter().map(Job::from).collect()))
        }
        "launch-completion" => {
            let ended = parse::<DetailsLine<Services>>(line)?.details.daemons;
            Some(What::ServicesEnded(
                ended.iter().map(|service| key(&service.key)).collect(),
            ))
        }
        _ => None,
    }
}

// --- what calls returned ----------------------------------------------------

#[derive(Deserialize)]
struct ResultLine<'a> {
    #[serde(borrow)]
    message: Returned<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Returned<'a> {
    #[serde(borrow, default)]
    content: Vec<Text<'a>>,
    #[serde(borrow)]
    details: Option<Details<'a>>,
    #[serde(default)]
    is_error: bool,
}

#[derive(Deserialize)]
struct Text<'a> {
    #[serde(borrow, default)]
    text: Cow<'a, str>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Details<'a> {
    exit_code: Option<i64>,
    timed_out: bool,
    is_error: bool,
    /// A notebook's; absent from one refused before it ran.
    cells: Option<IgnoredAny>,
    #[serde(rename = "async")]
    job: Option<Background>,
    service: Option<Named>,
    jobs: Option<Vec<JobLine>>,
    interrupted: Option<IgnoredAny>,
    #[serde(borrow)]
    trace: Option<Trace<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Background {
    state: String,
    job_id: Option<String>,
    /// Every helper's, when it started several.
    #[serde(default)]
    job_ids: Vec<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

/// What the shell did, command by command.
#[derive(Deserialize)]
struct Trace<'a> {
    #[serde(borrow)]
    script: Cow<'a, str>,
    units: Vec<Unit>,
}

#[derive(Deserialize)]
struct Unit {
    /// Where it starts in the script; absent for one from elsewhere.
    at: Option<usize>,
    #[serde(default)]
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "k")]
    kind: NodeKind,
    lo: usize,
    hi: usize,
    /// Its exit status; absent for one that never ended.
    #[serde(rename = "st")]
    status: Option<i64>,
    #[serde(default)]
    state: NodeState,
    #[serde(default)]
    end_seq: u64,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum NodeKind {
    Simple,
    #[serde(other)]
    Other,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum NodeState {
    Running,
    #[default]
    #[serde(other)]
    Other,
}

impl Trace<'_> {
    /// The commands that ran to their end, by when they ended, and with
    /// `cut_off` those that were stopped, as failed ones.
    fn ran(&self, cut_off: bool) -> Vec<(Step, bool)> {
        let is_over = |node: &Node| {
            node.kind == NodeKind::Simple
                && (node.status.is_some() || (cut_off && node.state == NodeState::Running))
        };
        let mut ended: Vec<(&Node, &str)> = self
            .units
            .iter()
            .filter_map(|unit| Some((unit.at?, &unit.nodes)))
            .flat_map(|(at, nodes)| {
                nodes
                    .iter()
                    .filter(|node| is_over(node))
                    .filter_map(move |node| {
                        Some((node, self.script.get(at + node.lo..at + node.hi)?))
                    })
            })
            .collect();
        ended.sort_by_key(|(node, _)| (node.status.is_none(), node.end_seq));
        // Commands nest, so a small script can be cut into far more text than it is.
        let mut left = 4 * SCRIPT_MAX;
        ended
            .into_iter()
            .take_while(|(_, text)| {
                let fits = left >= text.len();
                left = left.saturating_sub(text.len().max(1));
                fits
            })
            .flat_map(|(node, text)| {
                let passed = node.status == Some(0);
                steps(text).into_iter().map(move |step| (step, passed))
            })
            .collect()
    }
}

fn returned(line: &[u8], head: &[u8]) -> Option<What> {
    let call = key(field(head, "toolCallId")?);
    let tool = field(head, "toolName")?;
    let end = match tool {
        "bash" | "eval" | "wait" | "task" => serde_json::from_slice::<ResultLine<'_>>(line)
            .ok()
            .map(|line| line.message.end(tool)),
        "todo" => parse::<PlanLine>(line).and_then(PlanLine::end),
        _ if is_judged(tool) => parse::<LightLine>(line).map(|line| {
            End::Done(Box::new(Verdict {
                outcome: if line.message.is_error {
                    Outcome::Failed
                } else {
                    Outcome::Passed
                },
                tool: Some(tool.to_owned()),
                ..Verdict::default()
            }))
        }),
        _ => None,
    };
    // A shape not known still says the call is over.
    let end = end.unwrap_or_else(|| End::Done(Box::default()));
    Some(What::Ended { call, end })
}

#[derive(Deserialize)]
struct PlanLine {
    message: PlanMessage,
}

#[derive(Deserialize)]
struct PlanMessage {
    details: Plan,
}

#[derive(Deserialize)]
struct Plan {
    phases: Vec<PlanPhase>,
}

#[derive(Deserialize)]
struct PlanPhase {
    #[serde(default)]
    tasks: Vec<PlanItem>,
}

#[derive(Deserialize)]
struct PlanItem {
    content: String,
    status: String,
}

impl PlanLine {
    fn end(self) -> Option<End> {
        let items = self
            .message
            .details
            .phases
            .into_iter()
            .flat_map(|p| p.tasks);
        let now = items.into_iter().find(|item| item.status == "in_progress");
        Some(End::Planned(now.map(|item| item.content)))
    }
}

#[derive(Deserialize)]
struct LightLine {
    message: Light,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Light {
    #[serde(default)]
    is_error: bool,
}

/// Statuses a shell gives a program a signal stopped: Ctrl-C, a kill, a request
/// to end.
const STOPPED: &[i64] = &[130, 137, 143];

/// Output past this from its end isn't searched for the line that says what
/// failed.
const SEARCHED_BYTES: usize = 256 * 1024;

impl Returned<'_> {
    fn end(mut self, tool: &str) -> End {
        let details = self.details.get_or_insert_default();
        if tool == "wait" {
            let jobs: Vec<Job> = (details.jobs.take().unwrap_or_default())
                .into_iter()
                .map(Job::from)
                .collect();
            let settled = jobs.iter().any(|job| job.state != JobState::Running);
            return End::Waited {
                idle: details.interrupted.is_none() && !settled,
                jobs,
            };
        }
        if let Some(service) = &details.service {
            return End::Service(key(&service.name));
        }
        match details.job.take() {
            Some(Background {
                state,
                job_id,
                mut job_ids,
                kind,
            }) if state == "running" => {
                if job_ids.is_empty() {
                    job_ids.extend(job_id);
                }
                let helps = kind.as_deref() == Some("task");
                let running = |id: String| Job {
                    key: key(&id),
                    state: JobState::Running,
                    helper: helps.then_some(id),
                };
                End::Background(job_ids.into_iter().map(running).collect())
            }
            _ => End::Done(Box::new(self.verdict(tool))),
        }
    }

    fn verdict(self, tool: &str) -> Verdict {
        let Self {
            content,
            details,
            is_error,
        } = self;
        let details = details.unwrap_or_default();
        let state = details.job.as_ref().map(|job| job.state.as_str());
        let text = content
            .into_iter()
            .map(|block| block.text)
            .collect::<Vec<_>>();
        let text = text.join("\n");
        match tool {
            "bash" => shell_verdict(&text, &details, is_error, state),
            "eval" => {
                let failed = is_error || details.is_error || state == Some("failed");
                let outcome = match state {
                    Some("cancelled") => Outcome::Unknown,
                    // Refused before a cell ran.
                    _ if failed && details.cells.is_none() => Outcome::Unknown,
                    _ if failed => Outcome::Failed,
                    _ => Outcome::Passed,
                };
                Verdict {
                    outcome,
                    tool: Some(tool.to_owned()),
                    ..Verdict::default()
                }
            }
            _ => Verdict::default(),
        }
    }
}

fn shell_verdict(
    text: &str,
    details: &Details<'_>,
    is_error: bool,
    state: Option<&str>,
) -> Verdict {
    let failed = is_error || state == Some("failed");
    let ran = (details.trace.as_ref())
        .map(|trace| trace.ran(details.timed_out))
        .filter(|ran| !ran.is_empty());
    // With no status of its own a refused script says why in its text, so only
    // one that got as far as running commands can have passed.
    let status = details.exit_code.or_else(|| written_status(text));
    let outcome = match status {
        _ if state == Some("cancelled") => Outcome::Unknown,
        _ if details.timed_out => Outcome::Failed,
        Some(status) if STOPPED.contains(&status) => Outcome::Unknown,
        Some(0) => Outcome::Passed,
        Some(_) => Outcome::Failed,
        None if failed => Outcome::Unknown,
        None => Outcome::Passed,
    };
    let any_failed = outcome == Outcome::Failed
        || (ran.iter().flatten()).any(|(step, passed)| !passed && step.act.is_some());
    let lines = || text.lines().map(str::trim);
    Verdict {
        outcome,
        error: any_failed.then(|| error_line(text)).flatten(),
        on_main: lines().any(|line| {
            MAIN.iter().any(|main| {
                line.ends_with(&format!("-> {main}"))
                    || line
                        .strip_prefix("## ")
                        .is_some_and(|branch| branch.split("...").next() == Some(main))
            })
        }),
        nothing_pushed: lines().any(|line| line == "Everything up-to-date"),
        ran,
        tool: None,
    }
}

/// The status omp ends a script's output with, for one whose details lack it.
fn written_status(text: &str) -> Option<i64> {
    let tail = text.trim_end().rsplit('\n').next()?;
    tail.strip_prefix("[exit code ")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The line of `text` that says what failed: a failing test's before a
/// compiler's error before anything else that calls itself one.
fn error_line(text: &str) -> Option<String> {
    let mut start = text.len().saturating_sub(SEARCHED_BYTES);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let text = without_escapes(&text[start..]);
    let mut best: Option<(u8, &str)> = None;
    for line in text.lines().map(str::trim) {
        let Some(weight) = error_weight(line) else {
            continue;
        };
        if best.is_none_or(|(held, _)| weight > held) {
            best = Some((weight, line));
        }
    }
    best.map(|(_, line)| one_line(line))
}

/// How well `line` names what failed; `None` if it doesn't.
fn error_weight(line: &str) -> Option<u8> {
    const TEST: u8 = 3;
    const ERROR: u8 = 2;
    const WEAK: u8 = 1;
    let lower = line.to_ascii_lowercase();
    let test = (line.starts_with("test ") && line.ends_with("FAILED"))
        || ["FAILED ", "FAIL ", "--- FAIL: ", "✗ ", "✕ ", "× "]
            .iter()
            .any(|mark| line.starts_with(mark));
    // A tally, or a tool's last word on what it said before.
    let sums_up = [
        "0 error",
        "0 failed",
        "could not compile",
        "test failed",
        "previous error",
        "aborting",
    ]
    .iter()
    .any(|said| lower.contains(said));
    if test && !lower.contains("(errors=") && !lower.contains("(failures=") {
        Some(TEST)
    } else if sums_up {
        None
    } else if [
        "error:",
        "error[",
        "error cs",
        "error c",
        "error ts",
        "exception:",
        "panicked at",
    ]
    .iter()
    .any(|said| lower.contains(said))
    {
        Some(ERROR)
    } else {
        (lower.contains("error") || lower.contains("failed")).then_some(WEAK)
    }
}

/// `text` without its terminal colours.
fn without_escapes(text: &str) -> Cow<'_, str> {
    const ESCAPE: char = '\u{1b}';
    if !text.contains(ESCAPE) {
        return Cow::Borrowed(text);
    }
    let mut parts = text.split(ESCAPE);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        out.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const AT: &str = "2026-01-02T03:04:05.678Z";

    fn message(message: &Value) -> String {
        // Written out, since the order of a line's fields is what tells it.
        format!(
            r#"{{"type":"message","id":"aa11","parentId":"aa10","timestamp":"{AT}","message":{message}}}"#
        )
    }

    fn bash(text: &str, details: &Value, is_error: bool) -> Verdict {
        let line = format!(
            r#"{{"type":"message","id":"aa11","timestamp":"{AT}","message":{{"role":"toolResult","toolCallId":"c1","toolName":"bash","content":[{{"type":"text","text":{}}}],"details":{details},"isError":{is_error}}}}}"#,
            json!(text)
        );
        match decode(line.as_bytes()).expect("a note").what {
            What::Ended {
                end: End::Done(verdict),
                ..
            } => *verdict,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_lines_own_stamp_is_read_wherever_it_stands() {
        let started = format!(
            r#"{{"type":"custom","customType":"tool_execution_start","data":{{"toolCallId":"c1","toolName":"wait","startedAt":"2020-01-01T00:00:00Z"}},"id":"b1","timestamp":"{AT}"}}"#
        );
        let note = decode(started.as_bytes()).expect("a note");
        assert_eq!(note.at_ms, 1_767_323_045_678);
        assert_eq!(
            note.what,
            What::Began(Call {
                key: key("c1"),
                tool: Tool::Wait
            })
        );
        let said = message(&json!({"role": "user", "content": "go"}));
        assert_eq!(stamp(said.as_bytes()), Some(note.at_ms));
    }

    #[test]
    fn a_program_that_fails_is_told_from_a_refusal() {
        let failed = bash("boom\n\n[exit code 2]", &json!({}), true);
        assert_eq!(failed.outcome, Outcome::Failed);
        let refused = bash("Tool \"bash\" is blocked by policy.", &json!({}), true);
        assert_eq!(refused.outcome, Outcome::Unknown);
        let stopped = bash("", &json!({"exitCode": 130}), true);
        assert_eq!(stopped.outcome, Outcome::Unknown);
        assert_eq!(bash("fine", &json!({}), false).outcome, Outcome::Passed);
    }

    /// `cargo test | tail` exits as `tail` does; the shell's trace knows better.
    #[test]
    fn a_failure_a_pipe_hides_is_read_from_the_trace() {
        let script = "cargo test | tail -3";
        let node = |lo: usize, hi: usize, st: i64, seq: u64| json!({"k": "simple", "lo": lo, "hi": hi, "state": "ok", "st": st, "end_seq": seq});
        let details = json!({"trace": {"script": script, "units": [{"at": 0, "nodes": [
            {"k": "pipeline", "lo": 0, "hi": 20, "state": "ok"},
            node(13, 20, 0, 2),
            node(0, 10, 101, 1),
        ]}]}});
        let verdict = bash("test shop::pays ... FAILED", &details, false);
        assert_eq!(verdict.outcome, Outcome::Passed);
        let ran = verdict.ran.expect("a trace");
        assert_eq!(ran.len(), 2);
        assert_eq!((ran[0].0.program.as_str(), ran[0].1), ("cargo test", false));
        assert_eq!(verdict.error.as_deref(), Some("test shop::pays ... FAILED"));
    }

    #[test]
    fn what_failed_is_the_test_before_the_tally() {
        let text = "error: nope\n\u{1b}[31mtest a::b ... FAILED\u{1b}[0m\nerror: test failed\n";
        assert_eq!(error_line(text).as_deref(), Some("test a::b ... FAILED"));
        assert_eq!(error_line("Build ok, 0 errors"), None);
        assert_eq!(
            error_line("x\nsrc/a.rs(3): error C2065: 'n'").as_deref(),
            Some("src/a.rs(3): error C2065: 'n'")
        );
    }

    #[test]
    fn a_message_to_another_agent_is_told_from_a_setting() {
        let to = |path: &str| {
            let line = message(
                &json!({"role": "assistant", "stopReason": "toolUse", "content": [
                    {"type": "toolCall", "id": "c1", "name": "write", "arguments": {"path": path}}
                ]}),
            );
            match decode(line.as_bytes()).expect("a note").what {
                What::Turn { mut calls, .. } => calls.remove(0).tool,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(to("agent://Main"), Tool::Tell("Main".into()));
        assert_eq!(to("agent://Helper/model"), Tool::Other);
        assert_eq!(to("src/main.rs"), Tool::Other);
    }

    #[test]
    fn a_command_cut_short_is_left_to_the_turn_that_has_it_whole() {
        let line = format!(
            r#"{{"type":"custom","customType":"tool_execution_start","data":{{"toolCallId":"c1","toolName":"bash","args":{{"command":"cargo te…"}}}},"id":"b1","timestamp":"{AT}"}}"#
        );
        let What::Began(call) = decode(line.as_bytes()).expect("a note").what else {
            panic!("a start");
        };
        assert_eq!(call.tool, Tool::Script(None));
    }

    /// Told by the head alone, so nothing of a line past the cap is held.
    #[test]
    fn a_result_too_long_to_hold_still_ends_its_call() {
        let line = message(&json!({"role": "x"})).replace(
            r#""role":"x""#,
            r#""role":"toolResult","toolCallId":"c1","toolName":"bash","content":[{"text":"aaaa"#,
        );
        let note = decode_cut(line.as_bytes(), 7).expect("a note");
        assert_eq!(
            note.what,
            What::Ended {
                call: key("c1"),
                end: End::Done(Box::default())
            }
        );
        assert_ne!(note.at_ms, 7);
    }

    #[test]
    fn a_line_that_says_nothing_is_none() {
        for line in [
            "",
            "{",
            "null",
            r#"{"type":"model_change","id":"x"}"#,
            r#"{"type":"message"}"#,
        ] {
            assert_eq!(decode(line.as_bytes()), None, "{line}");
        }
    }
}
