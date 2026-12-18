//! The HTTP service: OTLP ingest, the agent list, the live stream.
//!
//! Listens on 127.0.0.1 only, and refuses requests whose Host isn't this
//! machine, so a web page can't reach it through DNS rebinding.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentstat_core::{AnomalyConfig, AnomalyKind, Severity, Store, StoreEvent, StoreOptions};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::ReceiverStream;

use crate::claude::{Mapper, Output, Reason, Tool, is_claude, is_codex, is_gemini};
use crate::history::{self, Budget, Day, History};
use crate::now_ms;
use crate::otlp::log_records;
use crate::stream::{Body as MsgBody, EventLog, Message};

/// Health and detection run this often (as in the chart).
const TICK_MS: u64 = 500;
/// Keep-alive comment on idle streams, so proxies don't close them.
const HEARTBEAT: Duration = Duration::from_secs(15);
/// Agents without events for this long leave the list.
const IDLE_REMOVE_MS: f64 = 30.0 * 60_000.0;
/// Anomaly openings kept for the list's "recent" feed.
const RECENT_ANOMALIES: usize = 50;
/// Largest OTLP request accepted (exporters send small batches).
const MAX_BODY: usize = 512 * 1024;
/// Largest hook call accepted: it carries the tool's whole input and output
/// (read and dropped; only names and ids are kept), and a lost tool end would
/// leave the agent "waiting" forever.
const MAX_HOOK_BODY: usize = 16 * 1024 * 1024;
/// An unfinished agent counts as working for the day's history only while
/// it was heard from this recently (an agent that went quiet isn't working).
const WORKING_QUIET_MS: f64 = 5.0 * 60_000.0;
/// Longest gap between ticks counted as working time (a sleep isn't work).
const MAX_TICK_GAP_MS: f64 = 2_000.0;
/// The budget file is looked at this often.
const BUDGET_CHECK_MS: f64 = 2_000.0;
/// Budget alerts go out under this id (they're about the day, not an agent).
pub const BUDGET_ID: &str = "agentstat:budget";
/// Live streams served at once.
const MAX_STREAMS: usize = 16;
static STREAMS: AtomicUsize = AtomicUsize::new(0);

pub struct Daemon {
    log: EventLog,
    store: Store,
    claude: Mapper,
    codex: Mapper,
    cursor: Mapper,
    gemini: Mapper,
    grok: Mapper,
    cfg: AnomalyConfig,
    /// When each agent was last heard from, for idle removal.
    last_seen: HashMap<String, f64>,
    /// Agents waiting on the person: since when (event time), and why. Until
    /// the agent does anything after asking, or is removed.
    needs: HashMap<String, (f64, String)>,
    recent: Vec<RecentAnomaly>,
    /// What each agent did today (and the past week's files).
    history: History,
    /// The previous tick, for working time.
    ticked_at: f64,
    /// The daily budget, from its file (re-read when it changes).
    budget: Budget,
    budget_file: Option<std::path::PathBuf>,
    budget_seen: Option<std::time::SystemTime>,
    budget_checked: f64,
    /// Permission prompts waiting on a notification, and whether that's on.
    permissions: crate::permission::Permissions,
    answer_file: Option<std::path::PathBuf>,
    /// Anomaly episodes open now, so one counts once in history (the store
    /// reports an episode again when it escalates).
    open_episodes: std::collections::HashSet<(String, &'static str)>,
    /// Random per run, so clients can tell a restart from a resume.
    pub instance: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentAnomaly {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub severity: String,
    pub message: String,
    pub t: f64,
    pub resolved: bool,
}

pub type Shared = Arc<Mutex<Daemon>>;

impl Daemon {
    /// A service whose history stays in memory.
    pub fn new() -> Self {
        Self::with_history(None)
    }

    /// A service whose history is kept in `dir` and budget read from
    /// `budget_file` (see [`history`]).
    pub fn with_files(dir: Option<std::path::PathBuf>, budget_file: Option<std::path::PathBuf>) -> Self {
        Daemon { budget_file, ..Self::with_history(dir) }
    }

    /// A service whose history is kept in `dir` (see [`history`]).
    pub fn with_history(dir: Option<std::path::PathBuf>) -> Self {
        let now = now_ms();
        let seed = now.to_bits() ^ ((std::process::id() as u64) << 32);
        Daemon {
            history: History::open(dir, now),
            ticked_at: now,
            budget: Budget::default(),
            budget_file: None,
            budget_seen: None,
            budget_checked: f64::NEG_INFINITY,
            permissions: Default::default(),
            answer_file: None,
            open_episodes: Default::default(),
            log: EventLog::default(),
            store: Store::new(Vec::new(), StoreOptions::default(), now_ms()),
            claude: Mapper::new(Tool::Claude),
            codex: Mapper::new(Tool::Codex),
            cursor: Mapper::new(Tool::Cursor),
            gemini: Mapper::new(Tool::Gemini),
            grok: Mapper::new(Tool::Grok),
            cfg: AnomalyConfig::default(),
            last_seen: HashMap::new(),
            needs: HashMap::new(),
            recent: Vec::new(),
            instance: format!("{:08x}", (seed.wrapping_mul(0x9e3779b97f4a7c15) >> 32) as u32),
        }
    }

    /// Record a message in the store (the stream already has it).
    fn apply(&mut self, m: &Message, now: f64) {
        match &m.body {
            MsgBody::Event { id, event } => {
                let t = event.time().unwrap_or(now);
                // Cost is a total, not activity: it never adds an agent that
                // is gone, or counts as hearing from one.
                let cost = matches!(event, agentstat_core::Event::Cost { .. });
                if !cost {
                    self.store.ensure(id, t, now);
                }
                self.store.push(id, event, now);
                if !cost {
                    self.last_seen.insert(id.clone(), now);
                    // Anything the agent does after asking means it was answered.
                    if self.needs.get(id).is_some_and(|(since, _)| t > *since) {
                        self.needs.remove(id);
                    }
                }
                let name = self.store.agent(id).map(|a| a.name.as_str());
                if let Some(r) = self.history.record(id, name, now) {
                    match event {
                        agentstat_core::Event::Tokens { count: Some(c), .. } if c.is_finite() && *c > 0.0 => {
                            r.output_tokens += c
                        }
                        agentstat_core::Event::ToolStart { .. } => r.tools += 1,
                        agentstat_core::Event::Cost { usd: Some(u), .. } if u.is_finite() && *u > 0.0 => {
                            r.cost_usd += u
                        }
                        agentstat_core::Event::ToolEnd { error: Some(true), .. }
                        | agentstat_core::Event::Error { .. } => r.errors += 1,
                        _ => {}
                    }
                }
            }
            MsgBody::Agent { id, name, color, config } => {
                let band = config.as_ref().map(|c| c.expected_tokens_per_sec);
                self.store.describe(id, name.clone(), color.clone(), band, now);
                self.last_seen.insert(id.clone(), now);
                self.history.record(id, name.as_deref(), now);
            }
            MsgBody::Remove { id } => {
                self.needs.remove(id);
                self.open_episodes.retain(|(a, _)| a != id);
                self.store.remove(id);
                self.last_seen.remove(id);
                self.claude.forget(id);
                self.codex.forget(id);
                self.cursor.forget(id);
                self.gemini.forget(id);
                self.grok.forget(id);
            }
            MsgBody::Attention { id, reason: Reason::NeedsYou, message, time, .. } => {
                if self.store.agent(id).is_some() {
                    // One wait, one count (a prompt can be reported twice).
                    let fresh = self.needs.insert(id.clone(), (*time, message.clone())).is_none();
                    if fresh && let Some(r) = self.history.record(id, None, now) {
                        r.asks += 1;
                    }
                }
            }
            MsgBody::Attention { id, reason: Reason::Looping, .. } => {
                if self.store.agent(id).is_some()
                    && let Some(r) = self.history.record(id, None, now)
                {
                    r.loops += 1;
                }
            }
            MsgBody::Attention { .. } => {}
        }
    }

    /// Ingest an OTLP logs request; returns how many events it produced.
    pub fn ingest_logs(&mut self, body: &Value, now: f64) -> usize {
        let mut n = 0;
        for r in log_records(body) {
            let out = if is_codex(&r) {
                self.codex.map(&r, now)
            } else if is_gemini(&r) {
                self.gemini.map(&r, now)
            } else if is_claude(&r) {
                self.claude.map(&r, now)
            } else {
                continue;
            };
            n += self.emit(out, now);
        }
        n
    }

    /// Ingest one Claude Code hook call; returns how many events it produced.
    pub fn ingest_hook(&mut self, body: &Value, now: f64) -> usize {
        self.ingest_hook_in(body, None, now)
    }

    /// [`ingest_hook`](Self::ingest_hook), with the app the session runs in.
    pub fn ingest_hook_in(&mut self, body: &Value, app: Option<&str>, now: f64) -> usize {
        self.ingest_hook_from(Tool::Claude, body, app, now)
    }

    /// One hook call from `tool` (Claude Code or Codex), with the app the session runs in.
    pub fn ingest_hook_from(&mut self, tool: Tool, body: &Value, app: Option<&str>, now: f64) -> usize {
        // A Claude Code prompt waiting on a notification is over once its call
        // ran or was denied, or the turn ended: answered in the terminal.
        if tool == Tool::Claude
            && let Some(key) = crate::claude::hook_key(body)
        {
            let id = tool.agent_id(&key);
            let name = body.get("tool_name").and_then(Value::as_str);
            match body.get("hook_event_name").and_then(Value::as_str).unwrap_or_default() {
                "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => self.permissions.release(&id, name),
                "Stop" | "StopFailure" | "UserPromptSubmit" | "SessionEnd" | "SubagentStop" => {
                    self.permissions.release(&id, None)
                }
                _ => {}
            }
        }
        let mapper = match tool {
            Tool::Claude => &mut self.claude,
            Tool::Codex => &mut self.codex,
            Tool::Cursor => &mut self.cursor,
            Tool::Gemini => &mut self.gemini,
            Tool::Grok => &mut self.grok,
        };
        let out = mapper.map_hook_in(body, app, now);
        self.emit(out, now)
    }

    /// Send mapper output to the stream and the store; returns the event count.
    fn emit(&mut self, out: Vec<Output>, now: f64) -> usize {
        let mut n = 0;
        for o in out {
            let m = match o {
                Output::New { id, name } => self.log.describe(&id, Some(name), None, None, now),
                Output::Event { id, event } => {
                    n += 1;
                    self.log.push(&id, event, now)
                }
                // Claude Code's "needs your permission", for a prompt that can be
                // answered from the notification: with the request and command.
                Output::Attention { id, reason: Reason::NeedsYou, message, app, time } => {
                    match self.permissions.waiting(&id).map(|(r, d)| (r.to_string(), d.to_string())) {
                        Some((request, detail)) => self.log.ask(&id, message, app, request, detail, time),
                        None => self.log.attention(&id, Reason::NeedsYou, message, app, time),
                    }
                }
                Output::Attention { id, reason, message, app, time } => {
                    self.log.attention(&id, reason, message, app, time)
                }
                // On the stream too, so every client can show what an agent cost;
                // for an agent already gone, in the day's history only.
                Output::Cost { id, usd } => {
                    if self.store.agent(&id).is_none() {
                        if let Some(r) = self.history.record(&id, None, now) {
                            r.cost_usd += usd;
                        }
                        continue;
                    }
                    self.log.push(&id, agentstat_core::Event::Cost { usd: Some(usd), time: None }, now)
                }
            };
            self.apply(&m, now);
        }
        n
    }

    /// Health, detection and idle removal.
    pub fn tick(&mut self, now: f64) {
        let mut finished = self.claude.flush(now);
        finished.extend(self.codex.flush(now));
        finished.extend(self.cursor.flush(now));
        finished.extend(self.gemini.flush(now));
        finished.extend(self.grok.flush(now));
        self.emit(finished, now);
        for e in self.store.health_tick(now, true, &self.cfg) {
            let (id, name, a, resolved) = match e {
                StoreEvent::Anomaly { id, name, anomaly } => (id, name, anomaly, false),
                StoreEvent::Resolved { id, name, anomaly } => (id, name, anomaly, true),
                StoreEvent::Health { .. } => continue,
            };
            // A critical stall or runaway is worth a notification (once per
            // episode: the store reports an episode when it opens or escalates).
            if !resolved && a.severity == Severity::Critical {
                let reason = if a.kind == AnomalyKind::Stall {
                    Some(Reason::Stalled)
                } else if a.kind == AnomalyKind::Spike {
                    Some(Reason::Runaway)
                } else {
                    None
                };
                if let Some(reason) = reason {
                    let app = self
                        .claude
                        .app_of(&id)
                        .or_else(|| self.codex.app_of(&id))
                        .or_else(|| self.cursor.app_of(&id))
                        .or_else(|| self.gemini.app_of(&id))
                        .or_else(|| self.grok.app_of(&id));
                    self.log.attention(&id, reason, a.message.clone(), app, now);
                }
            }
            let kind = match a.kind {
                AnomalyKind::Stall => "stall",
                AnomalyKind::Spike => "spike",
                AnomalyKind::Thrash => "thrash",
            };
            if resolved {
                self.open_episodes.remove(&(id.clone(), kind));
            } else if self.open_episodes.insert((id.clone(), kind))
                && let Some(r) = self.history.record(&id, Some(&name), now)
            {
                match a.kind {
                    AnomalyKind::Stall => r.stalls += 1,
                    AnomalyKind::Spike => r.runaways += 1,
                    AnomalyKind::Thrash => r.thrash += 1,
                }
            }
            let label = |v: Value| v.as_str().unwrap_or_default().to_string();
            self.recent.push(RecentAnomaly {
                id,
                name,
                kind: label(serde_json::to_value(a.kind).unwrap_or_default()),
                severity: label(serde_json::to_value(a.severity).unwrap_or_default()),
                message: a.message,
                t: a.t,
                resolved,
            });
        }
        let dt = (now - self.ticked_at).clamp(0.0, MAX_TICK_GAP_MS);
        self.ticked_at = now;
        let working: Vec<(String, String)> = self
            .store
            .agents()
            .filter(|a| a.current.status != agentstat_core::Status::Complete)
            .filter(|a| self.last_seen.get(&a.id).is_some_and(|t| now - t < WORKING_QUIET_MS))
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        for (id, name) in working {
            if let Some(r) = self.history.record(&id, Some(&name), now) {
                r.working_ms += dt;
            }
        }
        self.check_budget(now);
        self.history.maybe_save(now);
        let excess = self.recent.len().saturating_sub(RECENT_ANOMALIES);
        self.recent.drain(..excess);
        let idle: Vec<String> =
            // An agent waiting on the person is quiet, not gone.
            self.last_seen
                .iter()
                .filter(|(id, t)| now - **t > IDLE_REMOVE_MS && !self.needs.contains_key(*id))
                .map(|(id, _)| id.clone())
                .collect();
        for id in idle {
            let m = self.log.remove(&id, now);
            self.apply(&m, now);
        }
    }

    /// Re-read the budget file if it changed, and send alerts that are due.
    fn check_budget(&mut self, now: f64) {
        if now - self.budget_checked >= BUDGET_CHECK_MS {
            self.budget_checked = now;
            if let Some(path) = &self.budget_file {
                let seen = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                if seen != self.budget_seen {
                    self.budget_seen = seen;
                    // A file that can't be read keeps the budget there was.
                    match history::read_budget(path) {
                        Ok(b) => self.budget = b,
                        Err(e) => eprintln!("agentstat: ignoring {}: {e}", path.display()),
                    }
                }
            }
        }
        if self.budget.is_set() {
            for a in self.history.alerts_due(&self.budget, now) {
                // One id per limit: two alerts in one tick are two notifications.
                let id = format!("{BUDGET_ID}:{}", a.what);
                self.log.attention(&id, Reason::Budget, a.message, None, now);
            }
        }
    }

    /// Set the budget directly (tests; the service reads its file).
    pub fn set_budget(&mut self, b: Budget) {
        self.budget = b;
    }

    /// A day's history (today when `date` is None), and the dates there are.
    pub fn history(&self, date: Option<&str>) -> Option<HistoryView> {
        let day = match date {
            None => self.history.today().clone(),
            Some(d) => self.history.day(d)?,
        };
        Some(HistoryView { dates: self.history.dates(), budget: self.budget, day })
    }

    /// Write history that hasn't been saved yet (on shutdown).
    pub fn save_history(&mut self, now: f64) {
        self.history.save(now);
    }

    /// Where an agent runs (its subagents run where it does).
    pub fn place(&self, id: &str) -> Option<crate::claude::Place> {
        let main = match id.split_once('/') {
            Some((m, _)) => m,
            None => id,
        };
        [&self.claude, &self.codex, &self.cursor, &self.gemini, &self.grok]
            .iter()
            .find_map(|m| m.place_of(id).filter(|p| *p != Default::default()).or_else(|| m.place_of(main)))
    }

    /// Answer permission prompts from notifications while `file` exists.
    pub fn set_answer_file(&mut self, file: Option<std::path::PathBuf>) {
        self.answer_file = file;
    }

    /// A Claude Code permission prompt, to wait on (None: not answering
    /// from notifications, so the hook returns at once).
    pub fn ask(&mut self, body: &Value) -> Option<(String, String, tokio::sync::oneshot::Receiver<Option<Value>>)> {
        if !crate::permission::enabled(self.answer_file.as_deref()) {
            return None;
        }
        let id = Tool::Claude.agent_id(&crate::claude::hook_key(body)?);
        let tool = body.get("tool_name").and_then(Value::as_str).unwrap_or_default();
        let detail = crate::permission::detail(tool, body.get("tool_input").unwrap_or(&Value::Null));
        let (request, rx) = self.permissions.ask(&id, tool, detail);
        Some((id, request, rx))
    }

    /// The person's answer from a notification; false if it no longer waits.
    pub fn answer(&mut self, request: &str, allow: bool) -> bool {
        self.permissions.answer(request, allow)
    }

    /// A hook that gave up waiting.
    pub fn expire(&mut self, id: &str, request: &str) {
        self.permissions.expire(id, request);
    }

    /// The list served at /v1/agents.
    pub fn snapshot(&self, now: f64) -> Snapshot {
        let agents = self
            .store
            .agents()
            .map(|a| {
                let stats = self.store.stats(&a.id, now);
                AgentView {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    status: a.current.status.as_str().to_string(),
                    status_ms: stats.as_ref().map_or(0.0, |s| s.status_ms),
                    // + 0.0 turns a -0 into 0.
                    rate: a.current.tokens_rate + 0.0,
                    total_tokens: stats.as_ref().map_or(0.0, |s| s.total_tokens),
                    ttft_ms: stats.as_ref().and_then(|s| s.ttft_ms),
                    tool: stats.as_ref().and_then(|s| s.tool.clone()),
                    errors: a.current.error_count.unwrap_or(0.0),
                    health: self.store.health(&a.id).map(|h| h.score),
                    anomalies: self.store.anomalies(&a.id).iter().map(|x| x.message.clone()).collect(),
                    needs_you: self.needs.get(&a.id).map(|(_, m)| m.clone()),
                    cost_usd: stats.as_ref().map_or(0.0, |s| s.cost_usd),
                }
            })
            .collect();
        Snapshot { agents, recent: self.recent.clone() }
    }
}

impl Default for Daemon {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub id: String,
    pub name: String,
    pub status: String,
    pub status_ms: f64,
    pub rate: f64,
    pub total_tokens: f64,
    pub ttft_ms: Option<f64>,
    pub tool: Option<String>,
    pub errors: f64,
    pub health: Option<f64>,
    pub anomalies: Vec<String>,
    /// Waiting on the person: why ("needs your permission for Bash").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_you: Option<String>,
    /// US dollars reported for it since the service first saw it.
    #[serde(default)]
    pub cost_usd: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HistoryView {
    /// Dates with history, newest first.
    pub dates: Vec<String>,
    /// The daily budget now (it applies to today).
    #[serde(default)]
    pub budget: Budget,
    #[serde(flatten)]
    pub day: Day,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub agents: Vec<AgentView>,
    #[serde(default)]
    pub recent: Vec<RecentAnomaly>,
}

// ── HTTP ─────────────────────────────────────────────────────────────────────

pub fn router(state: Shared, port: u16) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/logs", post(logs))
        .route("/v1/hooks/claude", post(hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        .route("/v1/hooks/claude/permission", post(permission_hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        .route("/v1/permission", post(answer))
        .route("/v1/hooks/codex", post(codex_hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        .route("/v1/hooks/cursor", post(cursor_hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        .route("/v1/hooks/gemini", post(gemini_hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        .route("/v1/hooks/grok", post(grok_hook).layer(DefaultBodyLimit::max(MAX_HOOK_BODY)))
        // Accepted so exporters configured for every signal don't error; not read yet.
        .route("/v1/metrics", post(|| async { Json(serde_json::json!({})) }))
        .route("/v1/traces", post(|| async { Json(serde_json::json!({})) }))
        .route("/v1/agents", get(agents))
        .route("/v1/place", get(place))
        .route("/v1/history", get(history_day))
        .route("/v1/stream", get(stream))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn(move |req: Request, next: Next| local_only(req, next, port)))
        .with_state(state)
}

/// Refuse any Host that isn't this machine (DNS rebinding), and any write from
/// a web page: browsers mark those with Origin, and a page can only send JSON
/// after a preflight this service never approves.
async fn local_only(req: Request, next: Next, port: u16) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let ok = ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host == *h || host == format!("{h}:{port}"));
    if !ok {
        return (StatusCode::FORBIDDEN, "agentstat only answers requests for localhost").into_response();
    }
    if req.method() == axum::http::Method::POST {
        if req.headers().contains_key(header::ORIGIN) {
            return (StatusCode::FORBIDDEN, "agentstat doesn't accept data from web pages").into_response();
        }
        let ctype = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
        let json = ctype.to_ascii_lowercase().starts_with("application/json");
        let protobuf = ctype.to_ascii_lowercase().starts_with("application/x-protobuf");
        if !json && !protobuf {
            return (StatusCode::UNSUPPORTED_MEDIA_TYPE, "send application/json").into_response();
        }
    }
    next.run(req).await
}

async fn logs(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let text =
        |h| headers.get(h).and_then(|v: &header::HeaderValue| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if !matches!(text(header::CONTENT_ENCODING).as_str(), "" | "identity") {
        let msg = "agentstat reads uncompressed OTLP: set OTEL_EXPORTER_OTLP_COMPRESSION=none";
        return (StatusCode::UNSUPPORTED_MEDIA_TYPE, msg).into_response();
    }
    if !text(header::CONTENT_TYPE).starts_with("application/json") {
        let msg = "agentstat reads OTLP/HTTP JSON: set OTEL_EXPORTER_OTLP_PROTOCOL=http/json";
        return (StatusCode::UNSUPPORTED_MEDIA_TYPE, msg).into_response();
    }
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid JSON").into_response();
    };
    state.lock().unwrap_or_else(|e| e.into_inner()).ingest_logs(&v, now_ms());
    Json(serde_json::json!({})).into_response()
}

/// A Claude Code hook (the AgentStat plugin posts each one's JSON input).
async fn hook(state: State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    hook_from(Tool::Claude, state, headers, body)
}

/// Claude Code's PermissionRequest hook: waits for an answer from a
/// notification (when that's on), replying with Claude Code's decision; an
/// empty reply leaves the prompt to the terminal.
async fn permission_hook(State(state): State<Shared>, body: Bytes) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid JSON").into_response();
    };
    let asked = state.lock().unwrap_or_else(|e| e.into_inner()).ask(&v);
    let Some((id, request, rx)) = asked else { return StatusCode::NO_CONTENT.into_response() };
    match tokio::time::timeout(Duration::from_millis(crate::permission::WAIT_MS), rx).await {
        Ok(Ok(Some(decision))) => Json(decision).into_response(),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => {
            state.lock().unwrap_or_else(|e| e.into_inner()).expire(&id, &request);
            StatusCode::NO_CONTENT.into_response()
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    request: String,
    behavior: String,
}

/// The person's answer to a permission prompt, from a notification.
async fn answer(State(state): State<Shared>, Json(a): Json<Answer>) -> Response {
    let allow = match a.behavior.as_str() {
        "allow" => true,
        "deny" => false,
        _ => return (StatusCode::BAD_REQUEST, "behavior is allow or deny").into_response(),
    };
    if state.lock().unwrap_or_else(|e| e.into_inner()).answer(&a.request, allow) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        (StatusCode::GONE, "that prompt was answered or is over").into_response()
    }
}

/// A Codex hook (the commands `agentstat connect codex` adds post each one's JSON input).
async fn codex_hook(state: State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    hook_from(Tool::Codex, state, headers, body)
}

/// A Cursor hook (the commands `agentstat connect cursor` adds post each one's JSON input).
async fn cursor_hook(state: State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    hook_from(Tool::Cursor, state, headers, body)
}

/// A Gemini CLI hook (the commands `agentstat connect gemini` adds post each one's JSON input).
async fn gemini_hook(state: State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    hook_from(Tool::Gemini, state, headers, body)
}

/// A Grok Build hook (the commands `agentstat connect grok` adds post each
/// one's JSON input, with Grok's session id and event from the environment).
async fn grok_hook(state: State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    hook_from(Tool::Grok, state, headers, body)
}

fn hook_from(tool: Tool, State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(mut v) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid JSON").into_response();
    };
    // Where the session runs (the plugin sends its terminal and tab).
    if let Some(o) = v.as_object_mut() {
        for (header, key) in [
            ("x-agentstat-tty", "agentstat_tty"),
            ("x-agentstat-term", "agentstat_term"),
            ("x-agentstat-term-session", "agentstat_term_session"),
        ] {
            o.remove(key);
            if let Some(h) =
                headers.get(header).and_then(|h| h.to_str().ok()).and_then(|h| crate::claude::place_value(key, h))
            {
                o.insert(key.into(), Value::String(h));
            }
        }
    }
    if tool == Tool::Grok
        && let Some(o) = v.as_object_mut()
    {
        for (header, key) in [
            ("x-agentstat-grok-session", crate::grok::SESSION_FALLBACK),
            ("x-agentstat-grok-event", crate::grok::EVENT_FALLBACK),
        ] {
            if let Some(h) = headers.get(header).and_then(|h| h.to_str().ok()).filter(|h| !h.is_empty()) {
                o.insert(key.into(), Value::String(h.into()));
            }
        }
    }
    // The app the session runs in (the plugin sends its bundle id), to bring it forward.
    let app = headers.get("x-agentstat-app").and_then(|h| h.to_str().ok());
    state.lock().unwrap_or_else(|e| e.into_inner()).ingest_hook_from(tool, &v, app, now_ms());
    // An empty 2xx: nothing for the agent to act on.
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct PlaceQuery {
    id: String,
}

/// Where an agent runs, for the app to bring it forward on a click. Not
/// readable from a web page: no CORS headers, and the Host check above.
async fn place(State(state): State<Shared>, Query(q): Query<PlaceQuery>) -> Response {
    match state.lock().unwrap_or_else(|e| e.into_inner()).place(&q.id) {
        Some(p) => Json(p).into_response(),
        None => (StatusCode::NOT_FOUND, "no such agent").into_response(),
    }
}

async fn agents(State(state): State<Shared>) -> Json<Snapshot> {
    Json(state.lock().unwrap_or_else(|e| e.into_inner()).snapshot(now_ms()))
}

#[derive(Deserialize)]
struct HistoryQuery {
    date: Option<String>,
}

async fn history_day(State(state): State<Shared>, Query(q): Query<HistoryQuery>) -> Response {
    let view = state.lock().unwrap_or_else(|e| e.into_inner()).history(q.date.as_deref());
    match view {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::NOT_FOUND, "no history for that date").into_response(),
    }
}

#[derive(Deserialize)]
struct StreamQuery {
    #[serde(rename = "lastEventId")]
    last_event_id: Option<String>,
}

/// What travels per message, as the npm library's `connectSse` reads it: the
/// message, its event's age when sent (and its `since`'s), and the send time.
fn frame(instance: &str, m: &Message, now: f64) -> Bytes {
    let mut wire = serde_json::json!({ "m": m, "sent": now });
    if let MsgBody::Attention { time, .. } = &m.body {
        wire["age"] = (now - time).max(0.0).into();
    }
    if let MsgBody::Event { event, .. } = &m.body {
        if let Some(t) = event.time() {
            wire["age"] = (now - t).max(0.0).into();
        }
        if let agentstat_core::Event::Tokens { since: Some(s), .. } = event {
            wire["sinceAge"] = (now - s).max(0.0).into();
        }
    }
    Bytes::from(format!("id: {instance}:{}\ndata: {wire}\n\n", m.seq))
}

/// Server-Sent Events: history after the client's last id (if it came from this
/// run), then live messages. A client that falls far behind is disconnected; it
/// reconnects and resumes.
/// Counts a live stream for as long as it exists.
struct StreamSlot;

impl StreamSlot {
    fn take() -> Option<Self> {
        let n = STREAMS.fetch_add(1, Ordering::SeqCst);
        if n >= MAX_STREAMS {
            STREAMS.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(StreamSlot)
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        STREAMS.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn stream(State(state): State<Shared>, headers: HeaderMap, Query(q): Query<StreamQuery>) -> Response {
    let Some(slot) = StreamSlot::take() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many live streams").into_response();
    };
    let last = headers.get("last-event-id").and_then(|v| v.to_str().ok()).map(str::to_string).or(q.last_event_id);
    let (instance, sub) = {
        let mut d = state.lock().unwrap_or_else(|e| e.into_inner());
        let after = last
            .as_deref()
            .and_then(|l| l.split_once(':'))
            .filter(|(inst, _)| *inst == d.instance)
            .and_then(|(_, seq)| seq.parse().ok())
            .unwrap_or(0);
        (d.instance.clone(), d.log.subscribe(after, now_ms()))
    };
    let instance_header = instance.clone();
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(64);
    tokio::spawn(async move {
        let _slot = slot;
        let send = |b: Bytes| tx.send(Ok(b));
        if send(Bytes::from_static(b"retry: 2000\n\n")).await.is_err() {
            return;
        }
        for m in &sub.replay {
            if send(frame(&instance, m, now_ms())).await.is_err() {
                return;
            }
        }
        let mut live = sub.live;
        let mut beat = tokio::time::interval(HEARTBEAT);
        beat.tick().await;
        loop {
            let bytes = tokio::select! {
                m = live.recv() => match m {
                    Ok(m) => frame(&instance, &m, now_ms()),
                    // Too far behind (or shutting down): let the client reconnect.
                    Err(broadcast::error::RecvError::Lagged(_) | broadcast::error::RecvError::Closed) => return,
                },
                _ = beat.tick() => Bytes::from_static(b": keep-alive\n\n"),
            };
            if send(bytes).await.is_err() {
                return;
            }
        }
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header("x-accel-buffering", "no")
        // Which run this is, before any message: a client can tell a restart at once.
        .header("x-agentstat-instance", instance_header)
        .body(Body::from_stream(ReceiverStream::new(rx)))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Health, detection, pending finishes and idle removal, every 500 ms.
pub fn spawn_ticker(state: Shared) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_millis(TICK_MS));
        loop {
            every.tick().await;
            state.lock().unwrap_or_else(|e| e.into_inner()).tick(now_ms());
        }
    });
}

/// Run the service until Ctrl-C (or SIGTERM).
pub async fn serve(port: u16) -> std::io::Result<()> {
    let mut daemon = Daemon::with_files(history::dir_for(port), history::budget_file(port));
    daemon.set_answer_file(crate::permission::answer_file(port));
    let state: Shared = Arc::new(Mutex::new(daemon));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    spawn_ticker(state.clone());
    let shutdown = async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
    };
    // Open streams never end on their own, so shutting down doesn't wait for them.
    let r = tokio::select! {
        r = axum::serve(listener, router(state.clone(), port)) => r,
        _ = shutdown => Ok(()),
    };
    state.lock().unwrap_or_else(|e| e.into_inner()).save_history(now_ms());
    r
}
