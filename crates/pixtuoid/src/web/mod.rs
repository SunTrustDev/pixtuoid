//! `pixtuoid web`: the live office as a page on this machine. The headless
//! pipeline, like `serve`, with its scene leaving as [`pixtuoid_core::remote`]
//! lines over server-sent events
//! (<https://html.spec.whatwg.org/multipage/server-sent-events.html>) to the
//! wasm office embedded here.
//!
//! It binds loopback alone, and answers only a request addressed to loopback by
//! name: a site that rebinds its own name to 127.0.0.1 is refused, and any other
//! site's script is kept from reading a reply by the same-origin policy.

use std::io::Write;
use std::net::Ipv4Addr;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, ensure};
use pixtuoid_core::remote::{self, HEARTBEAT, Machine, Os};
use pixtuoid_core::source::claude_code::ClaudeCodeSource;
use pixtuoid_core::state::MAX_FLOORS;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::{Instant, interval_at, sleep, timeout};

use crate::runtime::pipeline::{Pipeline, SceneSink, spawn_pipeline};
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
    form-action 'none'\r\n";

/// The page's files: its path, type and bytes. The last two are
/// `scripts/build-web-app.sh`'s.
const FILES: [(&str, &str, &[u8]); 5] = [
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

/// Serve the page until a quit signal, which the caller re-raises.
///
/// # Errors
///
/// If the port is taken.
pub(crate) fn run(cfg: RunConfig, port: u16, open: bool) -> Result<QuitSignal> {
    crate::runtime::on_runtime(|rt| rt.block_on(serve(cfg, port, open)))?
}

async fn serve(cfg: RunConfig, port: u16, open: bool) -> Result<QuitSignal> {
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

    let capacities = [FALLBACK_DESKS; MAX_FLOORS];
    let (sink, scene) = SceneSink::latest(capacities);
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
            signal = &mut quit => return Ok(signal),
        }
    }
}

/// What a connection reads from.
#[derive(Clone)]
struct Page {
    scene: SceneRx,
    machine: Arc<Machine>,
    port: u16,
}

/// A request's method, path and `Host`.
#[derive(Debug, PartialEq, Eq)]
struct Request {
    method: String,
    path: String,
    host: String,
}

impl Request {
    /// The request `head` opens; `None` if it isn't one.
    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.lines();
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?, first.next()?);
        let mut hosts = lines
            .filter_map(|line| line.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim());
        let host = hosts.next()?;
        // Two would leave which one counts to the reader.
        hosts.next().is_none().then(|| Self {
            method: method.to_owned(),
            path: target.split('?').next().unwrap_or(target).to_owned(),
            host: host.to_ascii_lowercase(),
        })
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
        if request.method != "GET" {
            return reply(&mut stream, "405 Method Not Allowed").await;
        }
        if request.path == EVENTS {
            return self.stream(stream).await;
        }
        match FILES.iter().find(|(path, ..)| *path == request.path) {
            Some((_, kind, body)) => {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n{HEADERS}\r\n",
                    body.len()
                );
                write(&mut stream, head.as_bytes()).await?;
                write(&mut stream, body).await?;
                stream.shutdown().await?;
                Ok(())
            }
            None => reply(&mut stream, "404 Not Found").await,
        }
    }

    /// The office as an event on each change and each [`HEARTBEAT`], until the
    /// page goes.
    async fn stream(self, mut stream: BufReader<TcpStream>) -> Result<()> {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\
             {HEADERS}\r\nretry: 1000\n\n"
        );
        write(&mut stream, head.as_bytes()).await?;
        let mut scene = self.scene;
        scene.mark_changed();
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
    fn a_request_names_exactly_one_host() {
        assert_eq!(Request::parse("GET / HTTP/1.1\r\n\r\n"), None);
        let two = "GET / HTTP/1.1\r\nHost: localhost:1\r\nHost: evil.example\r\n\r\n";
        assert_eq!(Request::parse(two), None);
    }
}
