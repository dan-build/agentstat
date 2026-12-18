//! The service's live stream, read on a background thread: Server-Sent Events
//! from `GET /v1/stream`, resumed after a drop from the last id, with the
//! service started if it isn't running.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use agentstat_core::Event;
use futures::channel::mpsc::UnboundedSender;
use serde::Deserialize;

/// What the app hears from the feed.
#[derive(Debug)]
pub enum Feed {
    /// Connected to a service (a new `instance` means everything before is gone).
    Connected {
        instance: String,
    },
    /// Lost the service; reconnecting.
    Disconnected,
    /// No `agentstat` binary to start the service with.
    NoService,
    Message(Message),
    /// A day of history (see [`fetch_history`]); None when it couldn't be read.
    /// Tagged with its request, so a late answer can't replace a newer one.
    History(u64, Option<HistoryView>),
}

/// `GET /v1/history`: a day's records and the dates there are.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct HistoryView {
    #[serde(default)]
    pub dates: Vec<String>,
    #[serde(default)]
    pub budget: agentstat_core::history::Budget,
    #[serde(flatten)]
    pub day: agentstat_core::history::Day,
}

/// One short GET to the service; the body on 200.
pub(crate) fn get(port: u16, path: &str) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let ok = head.lines().next().is_some_and(|l| l.split_whitespace().nth(1) == Some("200"));
    (ok && !head.to_ascii_lowercase().contains("transfer-encoding: chunked")).then(|| body.to_string())
}

/// One short JSON POST to the service; its status code.
pub(crate) fn post_json(port: u16, path: &str, body: &str) -> Option<u16> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    String::from_utf8_lossy(&raw).lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

/// Read a day of history (today when `date` is None) on a background thread;
/// the answer arrives as [`Feed::History`].
pub fn fetch_history(port: u16, date: Option<String>, request: u64, tx: UnboundedSender<Feed>) {
    std::thread::spawn(move || {
        let path = match &date {
            Some(d) if agentstat_core::history::is_date(d) => format!("/v1/history?date={d}"),
            _ => "/v1/history".to_string(),
        };
        let view = get(port, &path).and_then(|b| serde_json::from_str::<HistoryView>(&b).ok());
        let _ = tx.unbounded_send(Feed::History(request, view));
    });
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    Event {
        id: String,
        event: Event,
    },
    Agent {
        id: String,
        name: Option<String>,
        color: Option<String>,
        config: Option<Config>,
    },
    Remove {
        id: String,
    },
    /// Something the person should know about now (needs-you, done, failed,
    /// stalled, runaway), with the app the session runs in.
    Attention {
        id: String,
        reason: String,
        message: String,
        app: Option<String>,
        time: f64,
        /// A permission prompt that can be answered from the notification,
        /// and what it would run.
        #[serde(default)]
        request: Option<String>,
        #[serde(default)]
        detail: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub expected_tokens_per_sec: Option<(f64, f64)>,
}

#[derive(Deserialize)]
struct Wire {
    m: Message,
}

/// The `agentstat` command: next to this app, else on PATH.
fn agentstat_binary() -> Option<PathBuf> {
    let sibling = std::env::current_exe().ok()?.with_file_name("agentstat");
    if sibling.is_file() {
        return Some(sibling);
    }
    // Apps opened from Finder get a minimal PATH, so also look where the
    // installers put it (read at run time: the build machine's HOME is no use).
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .chain(home.iter().flat_map(|h| [h.join(".local/bin"), h.join(".cargo/bin")]))
        .map(|d| d.join("agentstat"))
        .find(|p| p.is_file())
}

fn is_up(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// Start `agentstat serve` detached, if it isn't running. Returns false when
/// there's no binary to start.
fn ensure_service(port: u16) -> bool {
    if is_up(port) {
        return true;
    }
    let Some(bin) = agentstat_binary() else { return false };
    let mut cmd = Command::new(bin);
    cmd.args(["serve", "--port", &port.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own session, so it outlives the app (agents keep reporting).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let Ok(mut child) = cmd.spawn() else { return false };
    // Reap it if it ever exits while the app runs (no zombie).
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    for _ in 0..60 {
        if is_up(port) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// The body of a `Transfer-Encoding: chunked` response, de-chunked.
struct Chunked<R> {
    inner: R,
    /// Bytes left in the current chunk.
    left: usize,
    done: bool,
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut size = String::new();
            // Skip the CRLF that ends the previous chunk.
            while size.trim().is_empty() {
                size.clear();
                if self.inner.read_line(&mut size)? == 0 {
                    self.done = true;
                    return Ok(0);
                }
            }
            let hex = size.trim().split(';').next().unwrap_or("");
            self.left = usize::from_str_radix(hex, 16)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "bad chunk size"))?;
            if self.left == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let n = buf.len().min(self.left);
        let n = self.inner.read(&mut buf[..n])?;
        if n == 0 {
            self.done = true;
        }
        self.left -= n;
        Ok(n)
    }
}

/// Read one connection until it drops. Updates `last_id`.
fn read_stream(port: u16, last_id: &mut Option<String>, instance: &mut Option<String>, tx: &UnboundedSender<Feed>) {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else { return };
    // The service sends a keep-alive every 15 s; silence for longer is a dead link.
    let _ = s.set_read_timeout(Some(Duration::from_secs(40)));
    let resume = last_id.as_ref().map(|id| format!("Last-Event-ID: {id}\r\n")).unwrap_or_default();
    if write!(s, "GET /v1/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/event-stream\r\n{resume}\r\n")
        .is_err()
    {
        return;
    }
    let mut r = BufReader::new(s);
    let mut line = String::new();
    // Status line and headers.
    let (mut ok, mut chunked, mut run) = (false, false, None);
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("http/") {
            ok = lower.split_whitespace().nth(1) == Some("200");
        } else if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            chunked = true;
        } else if let Some(v) = lower.strip_prefix("x-agentstat-instance:") {
            run = Some(v.trim().to_string());
        }
        if line.trim().is_empty() {
            break;
        }
    }
    if !ok {
        return;
    }
    // Connected, even before any message: a different run means everything we had is gone.
    if let Some(run) = run {
        if instance.as_deref() != Some(run.as_str()) {
            *last_id = None;
        }
        *instance = Some(run.clone());
        if tx.unbounded_send(Feed::Connected { instance: run }).is_err() {
            return;
        }
    }
    let mut body: Box<dyn BufRead> =
        if chunked { Box::new(BufReader::new(Chunked { inner: r, left: 0, done: false })) } else { Box::new(r) };
    let mut id = None;
    let mut data = String::new();
    loop {
        line.clear();
        if body.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let l = line.trim_end_matches(['\r', '\n']);
        if let Some(v) = l.strip_prefix("id: ") {
            id = Some(v.to_string());
        } else if let Some(v) = l.strip_prefix("data: ") {
            data.push_str(v);
        } else if l.is_empty() && !data.is_empty() {
            // Resume only after a message that was understood.
            if let Ok(w) = serde_json::from_str::<Wire>(&data) {
                if let Some(i) = id.take() {
                    *last_id = Some(i);
                }
                if tx.unbounded_send(Feed::Message(w.m)).is_err() {
                    return;
                }
            }
            id = None;
            data.clear();
        }
    }
}

/// Run the feed until the app goes away.
pub fn spawn(port: u16, tx: UnboundedSender<Feed>) {
    std::thread::spawn(move || {
        let mut last_id = None;
        let mut instance = None;
        loop {
            if !ensure_service(port) {
                let _ = tx.unbounded_send(Feed::NoService);
            } else {
                read_stream(port, &mut last_id, &mut instance, &tx);
                if tx.unbounded_send(Feed::Disconnected).is_err() {
                    return;
                }
            }
            if tx.is_closed() {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
