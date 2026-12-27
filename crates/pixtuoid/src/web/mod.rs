//! `pixtuoid web`: the live office as a page on this machine. The headless
//! pipeline, like `serve`, with its scene leaving as [`pixtuoid_core::remote`]
//! lines over server-sent events
//! (<https://html.spec.whatwg.org/multipage/server-sent-events.html>) to the
//! wasm office embedded here.
//!
//! It binds loopback alone, and answers only a request addressed to loopback by
//! name: a site that rebinds its own name to 127.0.0.1 is refused, and any other
//! site's script is kept from reading a reply by the same-origin policy. That is
//! what lets it tell the page the office's [`Signals`], which hold text of the
//! transcripts and go nowhere else.

use std::io::Write;
use std::net::Ipv4Addr;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, ensure};
use pixtuoid_core::remote::{self, HEARTBEAT, Machine, Os};
use pixtuoid_core::signals::{self, Day, Signals};
use pixtuoid_core::source::claude_code::ClaudeCodeSource;
use pixtuoid_core::source::omp;
use pixtuoid_core::state::MAX_FLOORS;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::time::{Instant, interval_at, sleep, timeout};

use crate::runtime::pipeline::{Pipeline, SceneSink, spawn_pipeline};
use crate::runtime::project::project_at;
use crate::runtime::{
    ConnectedSources, FALLBACK_DESKS, QuitArms, QuitSignal, RunConfig, SceneRx,
    format_source_death, unseen_deaths,
};

/// Beside `serve`'s, in the same unassigned range.
pub(crate) const DEFAULT_PORT: u16 = 47_821;

/// Connections at once: a few tabs, each its stream and its files.
const MAX_CONNS: usize = 32;

/// The longest request head read.
const MAX_HEAD_BYTES: u64 = 16 * 1024;

/// What a peer gets to send its request, and to drain a write.
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// The least time between two lines of one stream: a page renders a scene, not
/// each event of a busy reducer.
const MIN_LINE_GAP: Duration = Duration::from_millis(100);

/// The page's own files and its wasm, and nothing from anywhere else.
const HEADERS: &str = "Cache-Control: no-store\r\n\
    X-Content-Type-Options: nosniff\r\n\
    Referrer-Policy: no-referrer\r\n\
    Cross-Origin-Resource-Policy: same-origin\r\n\
    Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; \
    form-action 'none'; frame-ancestors 'none'\r\n";

/// The page's files: its path, type and bytes. The last two are
/// `scripts/build-web-app.sh`'s.
const FILES: [(&str, &str, &[u8]); 6] = [
    (
        "/",
        "text/html; charset=utf-8",
        include_bytes!("index.html"),
    ),
    (
        "/app.css",
        "text/css; charset=utf-8",
        include_bytes!("app.css"),
    ),
    (
        "/app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("app.js"),
    ),
    (
        "/link.js",
        "text/javascript; charset=utf-8",
        include_bytes!("link.js"),
    ),
    (
        "/pixtuoid_web.js",
        "text/javascript; charset=utf-8",
        include_bytes!("dist/pixtuoid_web.js"),
    ),
    (
        "/pixtuoid_web_bg.wasm",
        "application/wasm",
        include_bytes!("dist/pixtuoid_web_bg.wasm"),
    ),
];

/// Where the page reads the office from.
const EVENTS: &str = "/events";

/// The name of the event that carries the signals. The scene's have none, so a
/// page that knows no other passes these over.
const SIGNALS: &str = "signals";

/// Where the page asks for a stretch of time to replay, and the epoch
/// milliseconds it starts at, the last day's without.
const DAY: &str = "/day";
const SINCE: &str = "since=";

/// Serve the page until a quit signal, which the caller re-raises, or with
/// `until_eof` until standard input closes: a host that starts this holds the
/// other end, and even one that is killed lets go of it.
///
/// # Errors
///
/// If the port is taken.
pub(crate) fn run(
    cfg: RunConfig,
    port: u16,
    open: bool,
    until_eof: bool,
) -> Result<Option<QuitSignal>> {
    crate::runtime::on_runtime(|rt| rt.block_on(serve(cfg, port, open, until_eof)))?
}

async fn serve(
    cfg: RunConfig,
    port: u16,
    open: bool,
    until_eof: bool,
) -> Result<Option<QuitSignal>> {
    let RunConfig {
        socket, connected, ..
    } = cfg;
    // Before the pipeline: a second server fails here, with the hook plane untouched.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .with_context(|| {
            format!("could not listen on port {port}; is `pixtuoid web` already running?")
        })?;
    let mut quit = pin!(QuitArms::arm().signalled());
    let mut eof = pin!(stdin_closed(until_eof));

    let capacities = [FALLBACK_DESKS; MAX_FLOORS];
    let (sink, scene) = SceneSink::latest(capacities);
    let reads_omp = connected.contains(omp::SOURCE_NAME);
    let signals = if reads_omp {
        signals::watch(project_at)
    } else {
        watch::channel(Arc::default()).1
    };
    let Pipeline { mut deaths_rx, .. } = spawn_pipeline(
        socket.unwrap_or_else(ClaudeCodeSource::default_socket_path),
        ConnectedSources::new(connected),
        capacities,
        sink,
    );

    let port = listener.local_addr()?.port();
    let url = format!("http://localhost:{port}/");
    let mut out = crate::cli_stdout();
    writeln!(out, "The office is at {url}")?;
    if open {
        crate::open_url(&url);
    }
    let page = Page {
        scene,
        signals,
        days: reads_omp.then(|| Arc::new(Semaphore::new(1))),
        machine: Arc::new(Machine::new("this machine", Os::here())),
        port,
    };
    let slots = Arc::new(Semaphore::new(MAX_CONNS));
    let mut deaths_seen = 0;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((tcp, _)) = accepted else {
                    sleep(Duration::from_secs(1)).await;
                    continue;
                };
                let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
                    continue;
                };
                let page = page.clone();
                tokio::spawn(async move {
                    if let Err(error) = page.answer(tcp).await {
                        tracing::debug!(error = ?error, "connection ended");
                    }
                    drop(slot);
                });
            }
            Ok(()) = deaths_rx.changed() => {
                let deaths = deaths_rx.borrow_and_update().clone();
                for death in unseen_deaths(&deaths, &mut deaths_seen) {
                    let _ = writeln!(out, "{}", format_source_death(death));
                }
            }
            signal = &mut quit => return Ok(Some(signal)),
            () = &mut eof => return Ok(None),
        }
    }
}

/// Ends once standard input does; never, unless `watched`.
async fn stdin_closed(watched: bool) {
    if !watched {
        return std::future::pending().await;
    }
    let (closed, wait) = tokio::sync::oneshot::channel();
    // Its own thread: a read of standard input can't be cancelled, and one of the
    // runtime's would hold up its shutdown.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        let _ = closed.send(());
    });
    let _ = wait.await;
}

/// What a connection reads from.
#[derive(Clone)]
struct Page {
    scene: SceneRx,
    signals: watch::Receiver<Arc<Signals>>,
    /// Held while a [`Day`] is made, for it reads gigabytes; `None` with no
    /// transcripts to make one from.
    days: Option<Arc<Semaphore>>,
    machine: Arc<Machine>,
    port: u16,
}

/// The header the page's own script sends with a request that acts. A form can't
/// send one, and a script of another origin only once a preflight allows it
/// (<https://fetch.spec.whatwg.org/#cors-preflight-fetch>), which none here does.
const OURS: &str = "x-pixtuoid";

/// Where the page asks for an agent's terminal, before the agent's id.
const FOCUS: &str = "/focus/";

/// A request's method, path, query and `Host`, and whether it carries [`OURS`].
#[derive(Debug, PartialEq, Eq)]
struct Request {
    method: String,
    path: String,
    query: String,
    host: String,
    ours: bool,
}

impl Request {
    /// The request `head` opens; `None` if it isn't one.
    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.lines();
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?, first.next()?);
        let (mut host, mut ours) = (None, false);
        for (name, value) in lines.filter_map(|line| line.split_once(':')) {
            if name.eq_ignore_ascii_case("host") {
                // Two would leave which one counts to the reader.
                if host.replace(value.trim().to_ascii_lowercase()).is_some() {
                    return None;
                }
            }
            ours |= name.eq_ignore_ascii_case(OURS);
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Some(Self {
            method: method.to_owned(),
            path: path.to_owned(),
            query: query.to_owned(),
            host: host?,
            ours,
        })
    }

    /// The agent whose terminal it asks for.
    fn focuses(&self) -> Option<u64> {
        self.path.strip_prefix(FOCUS)?.parse().ok()
    }

    /// The moment it asks for a replay since.
    fn since(&self) -> Option<u64> {
        let mut asked = self.query.split('&');
        asked
            .find_map(|part| part.strip_prefix(SINCE))?
            .parse()
            .ok()
    }

    /// Whether it is addressed to this machine by a loopback name at `port`.
    fn is_local(&self, port: u16) -> bool {
        ["localhost", "127.0.0.1"]
            .iter()
            .any(|name| self.host == format!("{name}:{port}"))
    }
}

impl Page {
    async fn answer(self, tcp: TcpStream) -> Result<()> {
        let mut stream = BufReader::new(tcp);
        let head = timeout(IO_TIMEOUT, read_head(&mut stream))
            .await
            .context("no request in time")??;
        let Some(request) = Request::parse(&head) else {
            return reply(&mut stream, "400 Bad Request").await;
        };
        if !request.is_local(self.port) {
            return reply(&mut stream, "403 Forbidden").await;
        }
        if let Some(agent) = request.focuses() {
            let status = match (request.method.as_str(), request.ours) {
                ("POST", true) if self.focus(agent).await? => "204 No Content",
                ("POST", true) => "404 Not Found",
                ("POST", false) => "403 Forbidden",
                _ => "405 Method Not Allowed",
            };
            return reply(&mut stream, status).await;
        }
        if request.method != "GET" {
            return reply(&mut stream, "405 Method Not Allowed").await;
        }
        if request.path == EVENTS {
            return self.stream(stream).await;
        }
        if request.path == DAY {
            // It takes seconds of this machine: not for another site to ask.
            if !request.ours {
                return reply(&mut stream, "403 Forbidden").await;
            }
            let day = serde_json::to_vec(&self.day(request.since()).await?)?;
            return send(&mut stream, "application/json", &day).await;
        }
        match FILES.iter().find(|(path, ..)| *path == request.path) {
            Some((_, kind, body)) => send(&mut stream, kind, body).await,
            None => reply(&mut stream, "404 Not Found").await,
        }
    }

    /// Bring the terminal of the agent with raw id `agent` forward; whether one
    /// came.
    async fn focus(&self, agent: u64) -> Result<bool> {
        let scene = Arc::clone(&self.scene.borrow());
        let focused = tokio::task::spawn_blocking(move || {
            (scene.agents.keys().find(|id| id.raw() == agent))
                .is_some_and(|&id| crate::focus::focus_or_lead(&scene, id))
        });
        Ok(focused.await?)
    }

    /// What this machine's agents did since `since`.
    async fn day(&self, since: Option<u64>) -> Result<Day> {
        let Some(days) = &self.days else {
            return Ok(Day::default());
        };
        let _one_at_a_time = days.acquire().await?;
        Ok(tokio::task::spawn_blocking(move || signals::day(project_at, since)).await?)
    }

    /// The office as an event on each change and each [`HEARTBEAT`], and its
    /// signals as one of their own on each change, until the page goes.
    async fn stream(self, mut stream: BufReader<TcpStream>) -> Result<()> {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\
             {HEADERS}\r\nretry: 1000\n\n"
        );
        write(&mut stream, head.as_bytes()).await?;
        let (mut scene, mut signals) = (self.scene, self.signals);
        scene.mark_changed();
        signals.mark_changed();
        let mut heartbeat = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
        let mut gone = [0u8; 64];
        loop {
            tokio::select! {
                read = stream.read(&mut gone) => {
                    if read? == 0 {
                        return Ok(());
                    }
                    continue;
                }
                changed = scene.changed() => changed?,
                // The watcher's end takes the signals' branch away, not the page.
                Ok(()) = signals.changed() => {
                    let latest = Arc::clone(&signals.borrow_and_update());
                    let told = serde_json::to_string(&*latest)?;
                    let event = format!("event: {SIGNALS}\ndata: {told}\n\n");
                    write(&mut stream, event.as_bytes()).await?;
                    continue;
                }
                _ = heartbeat.tick() => {}
            }
            // Out of the watch first: encoding under its read lock holds the writer.
            let latest = Arc::clone(&scene.borrow_and_update());
            let line = remote::encode_local(&latest, &self.machine, SystemTime::now())?;
            // The line ends in its own newline, and a blank one ends the event.
            write(&mut stream, format!("data: {line}\n").as_bytes()).await?;
            sleep(MIN_LINE_GAP).await;
        }
    }
}

/// Read a request up to its blank line.
async fn read_head(stream: &mut BufReader<TcpStream>) -> Result<String> {
    let mut head = Vec::new();
    let mut limited = stream.take(MAX_HEAD_BYTES);
    loop {
        let read = limited.read_until(b'\n', &mut head).await?;
        ensure!(read > 0, "a request cut short or past the cap");
        if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
            return String::from_utf8(head).context("a request that isn't text");
        }
    }
}

/// Answer with `body`.
async fn send(stream: &mut BufReader<TcpStream>, kind: &str, body: &[u8]) -> Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Connection: close\r\n{HEADERS}\r\n",
        body.len()
    );
    write(stream, head.as_bytes()).await?;
    write(stream, body).await?;
    stream.shutdown().await?;
    Ok(())
}

async fn reply(stream: &mut BufReader<TcpStream>, status: &str) -> Result<()> {
    let head = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    write(stream, head.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

async fn write(stream: &mut BufReader<TcpStream>, bytes: &[u8]) -> Result<()> {
    timeout(IO_TIMEOUT, stream.write_all(bytes))
        .await
        .context("the page stopped reading")??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(host: &str) -> Request {
        Request::parse(&format!("GET /events?x=1 HTTP/1.1\r\nHost: {host}\r\n\r\n"))
            .expect("a request")
    }

    #[test]
    fn only_a_loopback_name_at_this_port_is_answered() {
        assert_eq!(request("localhost:47821").path, EVENTS);
        for host in ["localhost:47821", "LOCALHOST:47821", "127.0.0.1:47821"] {
            assert!(request(host).is_local(47821), "{host}");
        }
        for host in [
            "localhost",
            "localhost:1",
            "evil.example:47821",
            "localhost.evil.example:47821",
            "127.0.0.1.evil.example:47821",
            "",
        ] {
            assert!(!request(host).is_local(47821), "{host}");
        }
    }

    #[test]
    fn a_replay_starts_where_it_is_asked_to() {
        let since = |target: &str| {
            let head = format!("GET {target} HTTP/1.1\r\nHost: h\r\n\r\n");
            let request = Request::parse(&head).expect("a request");
            assert_eq!(request.path, DAY);
            request.since()
        };
        assert_eq!(since("/day?since=1767323045000"), Some(1_767_323_045_000));
        assert_eq!(since("/day?x=1&since=5"), Some(5));
        assert_eq!(since("/day"), None);
        assert_eq!(since("/day?since=yesterday"), None);
    }

    /// What `target` answers a page with these signals, till it is `enough` or its end.
    async fn answered(
        (target, more): (&str, &str),
        signals: Signals,
        enough: fn(&str) -> bool,
    ) -> String {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (_scenes, scene) = SceneSink::latest([1; MAX_FLOORS]);
        let page = Page {
            scene,
            signals: watch::channel(Arc::new(signals)).1,
            days: None,
            machine: Arc::new(Machine::new("m", Os::here())),
            port,
        };
        tokio::spawn(async move { page.answer(listener.accept().await.unwrap().0).await });
        let mut tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let ask = format!("GET {target} HTTP/1.1\r\nHost: localhost:{port}\r\n{more}\r\n");
        tcp.write_all(ask.as_bytes()).await.unwrap();
        let mut got = Vec::new();
        while !enough(&String::from_utf8_lossy(&got)) {
            let read = timeout(IO_TIMEOUT, tcp.read_buf(&mut got))
                .await
                .expect("in time");
            if read.unwrap() == 0 {
                break;
            }
        }
        String::from_utf8(got).unwrap()
    }

    /// Each kind of event is whole, and only the signals' has a name.
    #[tokio::test]
    async fn the_page_is_told_the_signals_beside_the_scene() {
        let mut told = Signals::default();
        told.projects
            .insert("app\n".into(), signals::Project::default());
        let got = answered((EVENTS, ""), told.clone(), |got| {
            (got.split_once("event: ")).is_some_and(|(_, event)| event.contains("\n\n"))
        })
        .await;
        let event = got
            .split("\n\n")
            .find(|event| event.starts_with("event: "))
            .expect("one");
        let (name, data) = event.split_once('\n').expect("two lines");
        assert_eq!(name, "event: signals");
        let data = data.strip_prefix("data: ").expect("data");
        assert_eq!(serde_json::from_str::<Signals>(data).unwrap(), told);
    }

    #[tokio::test]
    async fn a_replay_is_answered_as_json_with_the_pages_headers() {
        let refused = answered((DAY, ""), Signals::default(), |_| false).await;
        assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
        let got = answered((DAY, "X-Pixtuoid: 1\r\n"), Signals::default(), |_| false).await;
        let (head, body) = got.split_once("\r\n\r\n").expect("a reply");
        assert!(
            head.contains("application/json") && head.contains("same-origin"),
            "{head}"
        );
        assert_eq!(serde_json::from_str::<Day>(body).unwrap(), Day::default());
    }

    #[test]
    fn a_request_names_exactly_one_host() {
        assert_eq!(Request::parse("GET / HTTP/1.1\r\n\r\n"), None);
        let two = "GET / HTTP/1.1\r\nHost: localhost:1\r\nHost: evil.example\r\n\r\n";
        assert_eq!(Request::parse(two), None);
    }

    #[test]
    fn only_the_page_itself_asks_for_a_terminal() {
        let ask = |headers: &str| {
            let head = format!("POST /focus/42 HTTP/1.1\r\nHost: localhost:1\r\n{headers}\r\n");
            Request::parse(&head).expect("a request")
        };
        assert_eq!(ask("").focuses(), Some(42));
        assert!(!ask("Origin: http://evil.example\r\n").ours);
        assert!(ask("X-Pixtuoid: 1\r\n").ours);
        let not_an_id = Request::parse("POST /focus/x HTTP/1.1\r\nHost: h\r\n\r\n");
        assert_eq!(not_an_id.expect("a request").focuses(), None);
    }
}
