//! AgentStat for the desktop: every agent on this machine, live. Reads the
//! local service's stream (starting the service if needed) into the same core
//! store the npm chart uses, and draws a fleet list, the selected agent's
//! token rate and recent anomalies.

mod chart;
mod feed;
mod focus;
mod menubar;
mod notify;
mod theme;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use agentstat_core::statuslog::StatusLog;
use agentstat_core::{AnomalyConfig, Event, Status, Store, StoreEvent, StoreOptions};
use futures::StreamExt;
use gpui::{
    AnyView, App, Application, Bounds, ClickEvent, Context, FocusHandle, Font, FontFeatures, FontStyle, FontWeight,
    Hsla, IntoElement, KeyBinding, MouseMoveEvent, Pixels, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, actions, canvas, div, point, prelude::*, px, size,
};

use crate::chart::{Block, Layer, Overlay, Series, Span};
use crate::feed::{Feed, Message};
use crate::theme::{DARK, LIGHT, Theme};

/// What the chart and sparklines show.
const WINDOW_MS: f64 = 60_000.0;
/// Health, detection and the status timers refresh this often.
const TICK: Duration = Duration::from_millis(500);
const RECENT_MAX: usize = 30;
/// An attention message older than this when it arrives (replayed history)
/// isn't notified.
const ATTENTION_FRESH_MS: f64 = 30_000.0;
/// How often to check whether macOS lets AgentStat notify.
const NOTIFY_CHECK_MS: f64 = 30_000.0;
const BUNDLE_ID: &str = "io.github.dan-build.agentstat";
/// Agents listed in the menu bar item's menu.
const MENU_LINES: usize = 15;
/// History is re-read this often while the Today view shows, else this often
/// (for the sidebar's summary).
const HISTORY_SHOWN_MS: f64 = 5_000.0;
const HISTORY_HIDDEN_MS: f64 = 60_000.0;
/// Redraw interval while the chart scrolls: a 60 s window moves under half a
/// pixel per frame at this rate, so it looks continuous for a fraction of the
/// cost of every display frame.
const SCROLL_FRAME: Duration = Duration::from_millis(40);

actions!(agentstat, [SelectNext, SelectPrevious, TogglePause, Quit, Hide]);

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

#[derive(Clone, Copy, PartialEq)]
enum Conn {
    Connecting,
    Live,
    Reconnecting,
    NoService,
}

struct Recent {
    name: String,
    message: String,
    critical: bool,
    resolved: bool,
    at: f64,
}

/// What a paused view shows: every agent's data and statuses as of `at`, kept
/// so the frozen chart doesn't age while new data keeps arriving.
struct Frozen {
    at: f64,
    series: HashMap<String, Rc<Series>>,
    status: HashMap<String, StatusLog>,
}

/// macOS "Reduce motion", from the system's accessibility settings.
// The Objective-C macros check a cfg this crate doesn't declare.
#[allow(unexpected_cfgs)]
fn reduce_motion() -> bool {
    use objc::runtime::{NO, Object};
    use objc::{class, msg_send, sel, sel_impl};
    unsafe {
        let ws: *mut Object = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return false;
        }
        let on: objc::runtime::BOOL = msg_send![ws, accessibilityDisplayShouldReduceMotion];
        on != NO
    }
}

/// Per-agent calls reported as blocks (what Claude Code sends).
#[derive(Default)]
struct Calls {
    /// Calls in the window, in order of their end.
    blocks: Vec<Block>,
    /// The latest call, kept after it leaves the window.
    last: Option<Block>,
    total: u64,
}

struct AgentStatApp {
    store: Store,
    /// Post macOS notifications (off with AGENTSTAT_NOTIFY=0).
    notifications: bool,
    /// Attention messages already notified: (agent, time bits).
    notified: HashSet<(String, u64)>,
    /// macOS has notifications off for AgentStat (checked every 30 s).
    notify_off: bool,
    notify_checked: f64,
    /// Agents waiting on the person: (since, message, app it runs in).
    needs: HashMap<String, (f64, String, Option<String>)>,
    /// Agents going in circles (since, what it's repeating, its app), until
    /// that turn ends or the person starts the next one.
    looping: HashMap<String, (f64, String, Option<String>)>,
    menubar: menubar::MenuBar,
    /// The service's port and the feed's sender (history answers arrive there).
    port: u16,
    feed_tx: futures::channel::mpsc::UnboundedSender<Feed>,
    /// The Today view is showing (instead of an agent).
    today: bool,
    /// The day shown (None: today), its records, and when they were asked for.
    history_date: Option<String>,
    history: Option<feed::HistoryView>,
    history_asked: f64,
    /// The latest history request; answers to older ones are dropped.
    history_request: u64,
    calls: HashMap<String, Calls>,
    /// When each agent's last event arrived (app clock), so a silent agent
    /// doesn't keep the chart redrawing fast.
    heard: HashMap<String, f64>,
    cfg: AnomalyConfig,
    selected: Option<String>,
    conn: Conn,
    instance: Option<String>,
    recent: Vec<Recent>,
    /// A scroll redraw is already scheduled.
    frame_pending: bool,
    focus: FocusHandle,
    /// The selection last moved by keyboard: show the focus ring (until a click).
    keyboard: bool,
    /// The paused view (Space or the Pause button).
    frozen: Option<Frozen>,
    /// When pause was last toggled (a held Space repeats; one toggle per press).
    toggled_at: f64,
    /// Each agent's line, built once per update and shared by the list and the chart.
    cache: HashMap<String, Rc<Series>>,
    cache_dirty: bool,
    /// Pointer x over the chart, and the chart's bounds from its last paint.
    hover_x: Option<f32>,
    chart_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// macOS "Reduce motion": no continuous scroll, no breathing halo.
    reduce_motion: bool,
    /// AGENTSTAT_DEBUG: redraws since the last report, and whether the window was in front.
    debug: Option<(u32, bool, u32)>,
}

fn new_store() -> Store {
    // History for 1.5× the window: a minute on screen, ninety seconds kept.
    Store::new(
        Vec::new(),
        StoreOptions { window_seconds: Some(WINDOW_MS / 1000.0), max_history_points: 100_000 },
        now_ms(),
    )
}

impl AgentStatApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = std::env::var("AGENTSTAT_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(4318);
        focus::set_port(port);
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let feed_tx = tx.clone();
        feed::spawn(port, tx);
        cx.spawn(async move |this, cx| {
            while let Some(f) = rx.next().await {
                if this.update(cx, |app, cx| app.on_feed(f, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |app, cx| app.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus);
        AgentStatApp {
            store: new_store(),
            calls: HashMap::new(),
            heard: HashMap::new(),
            cfg: AnomalyConfig::default(),
            selected: None,
            conn: Conn::Connecting,
            instance: None,
            recent: Vec::new(),
            frame_pending: false,
            focus,
            keyboard: false,
            frozen: None,
            toggled_at: 0.0,
            cache: HashMap::new(),
            cache_dirty: true,
            hover_x: None,
            chart_bounds: Rc::new(Cell::new(None)),
            reduce_motion: reduce_motion(),
            debug: std::env::var_os("AGENTSTAT_DEBUG").map(|_| (0, false, 0)),
            notifications: std::env::var("AGENTSTAT_NOTIFY").map_or(true, |v| v != "0") && {
                notify::prepare();
                true
            },
            notified: HashSet::new(),
            notify_off: false,
            notify_checked: 0.0,
            needs: HashMap::new(),
            looping: HashMap::new(),
            menubar: menubar::MenuBar::new(),
            port,
            feed_tx,
            today: false,
            history_date: None,
            history: None,
            history_asked: f64::NEG_INFINITY,
            history_request: 0,
        }
    }

    fn on_feed(&mut self, f: Feed, cx: &mut Context<Self>) {
        let now = now_ms();
        match f {
            Feed::Connected { instance } => {
                // A different service run: what we had is gone (it replays its history).
                if self.instance.as_ref().is_some_and(|i| *i != instance) {
                    self.store = new_store();
                    self.calls.clear();
                    self.heard.clear();
                    self.recent.clear();
                }
                self.instance = Some(instance);
                self.conn = Conn::Live;
            }
            Feed::Disconnected => self.conn = Conn::Reconnecting,
            Feed::NoService => self.conn = Conn::NoService,
            Feed::History(request, view) => {
                // Only the latest request's answer: an older one is for a day no longer shown.
                if request == self.history_request
                    && let Some(v) = view
                {
                    self.history = Some(v);
                }
            }
            Feed::Message(m) => {
                if self.conn != Conn::Live {
                    self.conn = Conn::Live;
                    cx.notify();
                }
                match m {
                    Message::Event { id, event } => {
                        let t = event.time().unwrap_or(now);
                        // A call reported when it ended (validated as the store does).
                        if let Event::Tokens { count: Some(count), total: None, since: Some(since), time: Some(t) } =
                            event
                            && count.is_finite()
                            && count > 0.0
                            && since.is_finite()
                            && t.is_finite()
                        {
                            let b = Block { since: since.min(t), t, count };
                            let c = self.calls.entry(id.clone()).or_default();
                            let at = c.blocks.partition_point(|x| x.t <= b.t);
                            c.blocks.insert(at, b);
                            if c.last.is_none_or(|l| b.t >= l.t) {
                                c.last = Some(b);
                            }
                            c.total += 1;
                        }
                        // Anything the agent does after asking means it was answered.
                        if self.needs.get(&id).is_some_and(|(since, ..)| t > *since) {
                            self.needs.remove(&id);
                            // Its Allow and Deny would do nothing now.
                            notify::withdraw(&format!("{id}|needs-you|"));
                        }
                        // A new turn (the person stepped in), or the turn is over.
                        if matches!(event, agentstat_core::Event::Start { .. } | agentstat_core::Event::Finish { .. })
                            && self.looping.get(&id).is_some_and(|(since, ..)| t > *since)
                        {
                            self.looping.remove(&id);
                        }
                        self.heard.insert(id.clone(), now);
                        self.store.ensure(&id, t, now);
                        self.store.push(&id, &event, now);
                    }
                    Message::Agent { id, name, color, config } => {
                        let band = config.map(|c| c.expected_tokens_per_sec);
                        self.store.describe(&id, name, color, band, now);
                    }
                    Message::Attention { id, reason, message, app, time, request, detail } => {
                        if reason == "needs-you" {
                            self.needs.insert(id.clone(), (time, message.clone(), app.clone()));
                        }
                        if reason == "looping" {
                            self.looping.insert(id.clone(), (time, message.clone(), app.clone()));
                        }
                        // Live ones only: history replayed on (re)connect was
                        // either seen already or is too old to act on.
                        if self.notified.len() > 1_000 {
                            self.notified.clear();
                        }
                        // Waiting on the person looks like a stall: they already
                        // heard it needs them.
                        let repeat = reason == "stalled" && self.needs.contains_key(&id);
                        if self.notifications
                            && !repeat
                            && now - time < ATTENTION_FRESH_MS
                            && self.notified.insert((id.clone(), time.to_bits()))
                        {
                            let name = self.store.agent(&id).map(|a| a.name.clone()).unwrap_or_else(|| id.clone());
                            let what = match reason.as_str() {
                                "needs-you" => "needs you",
                                "done" => "done",
                                "failed" => "failed",
                                "stalled" => "stalled",
                                "runaway" => "running away",
                                "looping" => "going in circles",
                                _ => "",
                            };
                            let title = if reason == "budget" {
                                "Daily budget".to_string()
                            } else if what.is_empty() {
                                name
                            } else {
                                format!("{name} · {what}")
                            };
                            let agent = (reason != "budget").then_some(id.as_str());
                            let key = format!("{id}|{reason}|{time}");
                            let _ = match &request {
                                Some(r) => notify::ask(
                                    &key,
                                    &title,
                                    &message,
                                    detail.as_deref().unwrap_or(""),
                                    &id,
                                    app.as_deref(),
                                    r,
                                ),
                                None => notify::post(&key, &title, &message, agent, app.as_deref()),
                            };
                        }
                    }
                    Message::Remove { id } => {
                        self.needs.remove(&id);
                        self.looping.remove(&id);
                        self.store.remove(&id);
                        self.calls.remove(&id);
                        self.heard.remove(&id);
                        if self.selected.as_deref() == Some(id.as_str()) {
                            self.selected = None;
                        }
                    }
                }
                // Data is drawn on the next tick (or frame, while animating), not
                // per message: a busy fleet would otherwise redraw constantly.
                self.cache_dirty = true;
                return;
            }
        }
        cx.notify();
    }

    /// The menu bar item's counts and lines: who needs you first, then who is working.
    fn menubar_state(&self, now: f64) -> menubar::State {
        let mut state = menubar::State::default();
        let mut working = Vec::new();
        for a in self.store.agents() {
            // Going in circles needs the person as much as a question does.
            if let Some((_, message, app)) = self.needs.get(&a.id).or_else(|| self.looping.get(&a.id)) {
                state.needs_you += 1;
                state.lines.push(menubar::Line {
                    text: format!("{} — {message}", a.name),
                    id: Some(a.id.clone()),
                    app: app.clone(),
                    needs_you: true,
                });
            } else if matches!(a.current.status, Status::Active | Status::Thinking | Status::Waiting) {
                state.working += 1;
                let stats = self.store.stats(&a.id, now);
                let tool = stats.as_ref().and_then(|s| s.tool.clone());
                // Whole minutes: the menu is rebuilt only when its text changes.
                let mins = stats.as_ref().map_or(0.0, |s| (s.status_ms / 60_000.0).floor());
                let word = status_line(a.current.status, tool.as_deref(), 0.0);
                let word = word.split(" · ").next().unwrap_or_default();
                let text = if mins >= 1.0 {
                    format!("{} — {word} · {mins}m", a.name)
                } else {
                    format!("{} — {word}", a.name)
                };
                working.push(menubar::Line { text, id: None, app: None, needs_you: false });
            }
        }
        state.lines.extend(working);
        state.lines.truncate(MENU_LINES);
        state
    }

    /// Ask the service for the shown day's history.
    fn ask_history(&mut self, now: f64) {
        self.history_asked = now;
        self.history_request += 1;
        feed::fetch_history(self.port, self.history_date.clone(), self.history_request, self.feed_tx.clone());
    }

    /// Show another day: `delta` days back (+) or forward (-) among those kept.
    fn step_day(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(h) = &self.history else { return };
        let at = h.dates.iter().position(|d| *d == h.day.date).unwrap_or(0);
        let next = (at as isize + delta).clamp(0, h.dates.len() as isize - 1) as usize;
        // Dates are newest first: index 0 is today.
        let date = (next > 0).then(|| h.dates[next].clone());
        if date != self.history_date {
            self.history_date = date;
            self.ask_history(now_ms());
            cx.notify();
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        let every = if self.today { HISTORY_SHOWN_MS } else { HISTORY_HIDDEN_MS };
        // Out of the Today view, the sidebar's summary is today's.
        if !self.today && self.history_date.is_some() {
            self.history_date = None;
            self.ask_history(now);
        } else if now - self.history_asked >= every {
            self.ask_history(now);
        }
        let state = self.menubar_state(now);
        self.menubar.update(&state);
        if self.notifications && now - self.notify_checked >= NOTIFY_CHECK_MS {
            self.notify_checked = now;
            let off = agentstat_core::macos::notifications_allowed_here(BUNDLE_ID) == Some(false);
            if off != self.notify_off {
                self.notify_off = off;
                cx.notify();
            }
        }
        if let Some((renders, active, ticks)) = &mut self.debug {
            *ticks += 1;
            if *ticks == 10 {
                eprintln!("agentstat-app: {:.1} redraws/s, window in front: {active}", *renders as f64 / 5.0);
                (*renders, *ticks) = (0, 0);
            }
        }
        for e in self.store.health_tick(now, true, &self.cfg) {
            let (name, a, resolved) = match e {
                StoreEvent::Anomaly { name, anomaly, .. } => (name, anomaly, false),
                StoreEvent::Resolved { name, anomaly, .. } => (name, anomaly, true),
                StoreEvent::Health { .. } => continue,
            };
            self.recent.push(Recent {
                name,
                message: a.message,
                critical: a.severity == agentstat_core::Severity::Critical,
                resolved,
                at: now,
            });
        }
        for c in self.calls.values_mut() {
            c.blocks.retain(|b| b.t >= now - WINDOW_MS);
        }
        let excess = self.recent.len().saturating_sub(RECENT_MAX);
        self.recent.drain(..excess);
        // Cheap (one system call), and follows the setting within half a second.
        self.reduce_motion = reduce_motion();
        self.cache_dirty = true;
        if self.selected.as_ref().is_none_or(|id| self.store.agent(id).is_none()) {
            self.selected = self.store.agents().next().map(|a| a.id.clone());
        }
        cx.notify();
    }
}

impl AgentStatApp {
    /// What to draw for an agent: its calls when it reports them as blocks,
    /// else its rate samples (a little before the window, for the curve's entry).
    fn build_series(&self, id: &str, now: f64) -> Series {
        match self.calls.get(id) {
            Some(c) => Series::Blocks(c.blocks.clone()),
            None => {
                Series::Samples(self.store.tokens(id).map(|t| t.since(now - WINDOW_MS - 2_000.0)).unwrap_or_default())
            }
        }
    }

    /// Rebuild every agent's line if data or time moved on since the last build.
    fn refresh(&mut self, now: f64) {
        if !self.cache_dirty {
            return;
        }
        let ids: Vec<String> = self.store.agents().map(|a| a.id.clone()).collect();
        self.cache = ids.into_iter().map(|id| (id.clone(), Rc::new(self.build_series(&id, now)))).collect();
        self.cache_dirty = false;
    }

    /// An agent's line as shown: frozen while paused, else current.
    fn series(&self, id: &str) -> Rc<Series> {
        let from = self.frozen.as_ref().map_or(&self.cache, |f| &f.series);
        from.get(id).cloned().unwrap_or_else(|| Rc::new(Series::Samples(Vec::new())))
    }

    fn paused_at(&self) -> Option<f64> {
        self.frozen.as_ref().map(|f| f.at)
    }
}

// ── Formatting ──────────────────────────────────────────────────────────────

fn ui_font(weight: FontWeight) -> Font {
    Font {
        family: ".SystemUIFont".into(),
        // Tabular figures, so live numbers don't jitter as they change.
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

fn fmt_rate(v: f64) -> String {
    let v = v + 0.0;
    if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") }
}

/// Axis labels: whole numbers, thousands as "k".
fn fmt_axis(v: f64) -> String {
    if v >= 1000.0 {
        format!("{}k", v / 1000.0)
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

fn fmt_count(v: f64) -> String {
    let s = format!("{:.0}", v.max(0.0));
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn fmt_cost(usd: f64) -> String {
    if usd < 0.01 { "<$0.01".into() } else { format!("${usd:.2}") }
}

fn fmt_duration(ms: f64) -> String {
    let s = (ms / 1000.0).floor().max(0.0) as u64;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

/// "active · 12s", "waiting on Bash · 4s".
fn status_line(status: Status, tool: Option<&str>, ms: f64) -> String {
    let word = match (status, tool) {
        (Status::Waiting, Some(t)) if !t.is_empty() => format!("waiting on {t}"),
        (s, _) => s.as_str().to_string(),
    };
    format!("{word} · {}", fmt_duration(ms))
}

// ── View ────────────────────────────────────────────────────────────────────

/// Height of the top bar: standard window chrome. It holds the window buttons
/// (placed so they sit fully inside the system title bar) and moves the window.
const BAR: f32 = 38.0;

/// An agent's identity: its series color, as on the chart.
fn swatch(color: Hsla) -> impl IntoElement {
    div().size(px(8.)).flex_shrink_0().rounded(px(2.)).bg(color)
}

/// Which agent a session is, when it isn't Claude Code (the default):
/// sessions of two agents in one project otherwise read the same.
fn source_tag(id: &str) -> Option<&'static str> {
    if id.starts_with("codex:") {
        Some("Codex")
    } else if id.starts_with("cursor:") {
        Some("Cursor")
    } else if id.starts_with("gemini:") {
        Some("Gemini")
    } else if id.starts_with("grok:") {
        Some("Grok")
    } else {
        None
    }
}

fn tag_label(tag: &'static str, theme: &Theme) -> impl IntoElement {
    div().flex_shrink_0().text_size(px(11.)).text_color(theme.text_tertiary).child(tag)
}

fn dot(color: impl Into<Hsla>) -> impl IntoElement {
    div().size(px(6.)).flex_shrink_0().rounded_full().bg(color.into())
}

/// A tooltip with the full text of something truncated.
struct Tip {
    text: SharedString,
    theme: Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(self.theme.surface)
            .border_1()
            .border_color(self.theme.border)
            .text_size(px(12.))
            .text_color(self.theme.text)
            .font(ui_font(FontWeight::NORMAL))
            .child(self.text.clone())
    }
}

fn tip(text: String, theme: Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip { text: text.clone(), theme }).into()
}

impl AgentStatApp {
    /// Move the selection up or down the list (from the keyboard: no animation).
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.store.agents().map(|a| a.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let at = self.selected.as_ref().and_then(|s| ids.iter().position(|i| i == s));
        let next = match at {
            Some(i) => (i as isize + delta).clamp(0, ids.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected = Some(ids[next].clone());
        self.today = false;
        self.keyboard = true;
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        // Holding Space repeats the key; one toggle per press.
        if now - self.toggled_at < 250.0 {
            return;
        }
        self.toggled_at = now;
        self.frozen = match self.frozen {
            Some(_) => None,
            None => {
                self.cache_dirty = true;
                self.refresh(now);
                let ids: Vec<String> = self.store.agents().map(|a| a.id.clone()).collect();
                Some(Frozen {
                    at: now,
                    series: self.cache.clone(),
                    status: ids
                        .iter()
                        .filter_map(|id| Some((id.clone(), self.store.status_log(id)?.clone())))
                        .collect(),
                })
            }
        };
        cx.notify();
    }

    fn sidebar(&self, theme: &Theme, now: f64, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (conn_color, conn_text) = match self.conn {
            Conn::Live => (theme.ok, "Live"),
            Conn::Connecting => (theme.text_tertiary, "Connecting…"),
            Conn::Reconnecting => (theme.warning, "Reconnecting…"),
            Conn::NoService => (theme.critical, "No service"),
        };
        let span = Span { now: self.paused_at().unwrap_or(now), window_ms: WINDOW_MS };
        let today = self.today_row(theme, cx);
        let rows = self.store.agents().enumerate().map(|(i, a)| {
            let id = a.id.clone();
            let selected = !self.today && self.selected.as_deref() == Some(a.id.as_str());
            let stats = self.store.stats(&a.id, now);
            let tool = stats.as_ref().and_then(|s| s.tool.clone());
            let status_ms = stats.as_ref().map_or(0.0, |s| s.status_ms);
            let anomalies = self.store.anomalies(&a.id);
            let critical = anomalies.iter().any(|x| x.severity == agentstat_core::Severity::Critical);
            let series = self.series(&a.id);
            let color = theme.series(i);
            // Per-call agents have no instantaneous rate: show their output.
            let figure = if self.calls.contains_key(&a.id) {
                format!("{} tok", fmt_count(stats.as_ref().map_or(0.0, |s| s.total_tokens)))
            } else {
                format!("{} t/s", fmt_rate(a.current.tokens_rate))
            };
            let ring = selected && self.keyboard && focused;
            div()
                .id(SharedString::from(format!("agent-{}", a.id)))
                .mx_2()
                .px_3()
                .py_2()
                .rounded_md()
                // Always a 1px border, so showing the focus ring never shifts the row.
                .border_1()
                .border_color(if ring { theme.focus } else { gpui::transparent_black().into() })
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .when(selected, |d| d.bg(theme.selected))
                .hover(|d| d.bg(theme.selected))
                .tooltip(tip(a.name.clone(), *theme))
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.selected = Some(id.clone());
                    app.today = false;
                    app.keyboard = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(swatch(color))
                                .child(
                                    div().min_w_0().truncate().font(ui_font(FontWeight::MEDIUM)).child(a.name.clone()),
                                )
                                .when_some(source_tag(&a.id), |d, tag| d.child(tag_label(tag, theme)))
                                .when(!anomalies.is_empty(), |d| {
                                    let c = if critical { theme.critical } else { theme.warning };
                                    d.child(div().text_color(c).text_size(px(11.)).child(if critical {
                                        "◆"
                                    } else {
                                        "▲"
                                    }))
                                }),
                        )
                        .child(
                            div()
                                .pl(px(16.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(theme.status_text(a.current.status, theme.text_tertiary))
                                .child(status_line(a.current.status, tool.as_deref(), status_ms)),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap_1()
                        .child(div().text_size(px(12.)).text_color(theme.text_secondary).child(figure))
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |b: Bounds<Pixels>, _, window, _| {
                                    chart::paint_sparkline(window, b, &series, span, color)
                                },
                            )
                            .w(px(64.))
                            .h(px(18.)),
                        ),
                )
        });
        div()
            .w(px(288.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                // The window buttons sit at the left of this bar; it also moves the window.
                div()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .px_5()
                    .flex()
                    .items_center()
                    .justify_end()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(12.))
                            .text_color(theme.text_tertiary)
                            .child(dot(conn_color))
                            .child(conn_text),
                    ),
            )
            .child(
                div()
                    .id("fleet")
                    .flex_1()
                    .overflow_y_scroll()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(today)
                    .children(rows),
            )
            .when(self.notifications && self.notify_off, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .mx_2()
                        .mb_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_size(px(12.))
                        .child(div().text_color(theme.text_secondary).child("Notifications are off for AgentStat"))
                        .child(
                            div()
                                .text_color(theme.text_tertiary)
                                .child("You won't hear when an agent needs you or finishes."),
                        )
                        .child(
                            div()
                                .id("notify-settings")
                                .text_color(theme.focus)
                                .cursor_pointer()
                                .on_click(|_: &ClickEvent, _, _| {
                                    let _ = std::process::Command::new("/usr/bin/open")
                                        .arg("x-apple.systempreferences:com.apple.preference.notifications")
                                        .spawn();
                                })
                                .child("Turn on in Notifications settings…"),
                        ),
                )
            })
    }

    /// The sidebar's first row: today so far, and the way into the Today view.
    fn today_row(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let today = self.history.as_ref().filter(|_| self.history_date.is_none());
        let summary = today.map(|h| agentstat_core::history::summarize(&h.day).1).filter(|t| t.sessions > 0);
        let line = match &summary {
            Some(t) if t.cost_usd > 0.0 => format!("{} working · {}", fmt_duration(t.working_ms), fmt_cost(t.cost_usd)),
            Some(t) => format!("{} working · {} sessions", fmt_duration(t.working_ms), t.sessions),
            None => "Nothing recorded yet".into(),
        };
        div()
            .id("today")
            .mx_2()
            .mb_1()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(gpui::transparent_black())
            .flex()
            .flex_col()
            .gap_0p5()
            .cursor_pointer()
            .when(self.today, |d| d.bg(theme.selected))
            .hover(|d| d.bg(theme.selected))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.today = true;
                app.keyboard = false;
                app.history_date = None;
                app.ask_history(now_ms());
                cx.notify();
            }))
            .child(div().font(ui_font(FontWeight::MEDIUM)).child("Today"))
            .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child(line))
            .into_any_element()
    }

    /// A day's work by project: the Today view (and the week before it).
    fn today_view(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        use agentstat_core::history::{Row, summarize};
        let (rows, total) = self.history.as_ref().map(|h| summarize(&h.day)).unwrap_or_default();
        let (title, older, newer) = match &self.history {
            Some(h) => {
                let at = h.dates.iter().position(|d| *d == h.day.date).unwrap_or(0);
                let title = if at == 0 { "Today".to_string() } else { h.day.date.clone() };
                (title, at + 1 < h.dates.len(), at > 0)
            }
            None => ("Today".to_string(), false, false),
        };
        let arrow = |id: &'static str, label: &'static str, enabled: bool, delta: isize, cx: &mut Context<Self>| {
            div()
                .id(id)
                .h(px(28.))
                .w(px(28.))
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled { theme.text_secondary } else { theme.text_tertiary })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .bg(theme.selected)
                        .hover(|d| d.text_color(theme.text))
                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.step_day(delta, cx)))
                })
                .child(label)
        };
        let cost = |c: f64| if c > 0.0 { fmt_cost(c) } else { "–".into() };
        // Today's use of the daily budget (it applies to today only).
        let budget_line = self.history.as_ref().filter(|_| self.history_date.is_none()).and_then(|h| {
            let b = h.budget;
            let ok = |l: &f64| l.is_finite() && *l > 0.0;
            let share = |used: f64, limit: f64| format!("{:.0}%", used / limit * 100.0);
            let parts: Vec<String> = [
                b.daily_cost_usd.filter(ok).map(|l| format!("{} of {}", share(total.cost_usd, l), fmt_cost(l))),
                b.daily_output_tokens.filter(ok).map(|l| {
                    format!("{} of {} tok", share(total.output_tokens, l), agentstat_core::history::format_tokens(l))
                }),
            ]
            .into_iter()
            .flatten()
            .collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        });
        // Columns after the project, right-aligned: (label, width).
        const COLS: [(&str, f32); 6] =
            [("Sessions", 64.), ("Working", 76.), ("Tokens", 72.), ("Cost", 64.), ("Tools", 52.), ("Anomalies", 72.)];
        let cells = |r: &Row| {
            [
                r.sessions.to_string(),
                fmt_duration(r.working_ms),
                fmt_count(r.output_tokens),
                cost(r.cost_usd),
                r.tools.to_string(),
                r.anomalies.to_string(),
            ]
        };
        let row = |name: String, values: [String; 6], muted: bool, strong: bool| {
            div()
                .py_2()
                .flex()
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .text_color(if muted { theme.text_tertiary } else { theme.text })
                .when(muted, |d| d.text_size(px(12.)))
                .when(strong, |d| d.font(ui_font(FontWeight::MEDIUM)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .children(
                    COLS.iter()
                        .zip(values)
                        .map(|((_, w), v)| div().w(px(*w)).flex_shrink_0().flex().justify_end().child(v)),
                )
        };
        let table = div()
            .flex()
            .flex_col()
            .child(row("Project".into(), COLS.map(|(l, _)| l.to_string()), true, false))
            .children(rows.iter().map(|r| row(r.project.clone(), cells(r), false, false)))
            .when(rows.len() > 1, |d| d.child(row("All".into(), cells(&total), false, true)));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .px_8()
                    .flex()
                    .items_center()
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().flex_1().font(ui_font(FontWeight::SEMIBOLD)).child(title))
                    .child(arrow("day-older", "‹", older, 1, cx))
                    .child(arrow("day-newer", "›", newer, -1, cx)),
            )
            .child(
                div()
                    .id("today-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_8()
                    .pt_2()
                    .pb_6()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .gap_10()
                            .child(Self::stat(theme, "Sessions", total.sessions.to_string()))
                            .child(Self::stat(theme, "Working", fmt_duration(total.working_ms)))
                            .child(Self::stat(theme, "Output tokens", fmt_count(total.output_tokens)))
                            .child(Self::stat(theme, "Cost", cost(total.cost_usd)))
                            .child(Self::stat(theme, "Anomalies", total.anomalies.to_string()))
                            .when_some(budget_line, |d, line| d.child(Self::stat(theme, "Budget", line))),
                    )
                    .child(if rows.is_empty() {
                        div().text_color(theme.text_tertiary).child("Nothing recorded on this day.").into_any_element()
                    } else {
                        table.into_any_element()
                    })
                    .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child(
                        "Working time adds up every session and subagent. Kept for 7 days, on this Mac only; \
                         no prompt or response text.",
                    )),
            )
    }

    fn stat(theme: &Theme, label: &str, value: String) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child(label.to_string()))
            .child(div().text_size(px(15.)).font(ui_font(FontWeight::MEDIUM)).child(value))
    }

    fn detail(&self, theme: &Theme, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let agent = self.selected.as_deref().and_then(|id| self.store.agent(id));
        let Some(a) = agent else {
            let (title, hint) = match self.conn {
                Conn::NoService => (
                    "The agentstat command isn't installed",
                    "Install it with the script on agentstat.sdaniel.cc/docs/macos-app",
                ),
                _ => (
                    "No agents yet",
                    "Connect an agent in a terminal: agentstat connect claude (or codex, cursor, gemini, grok)",
                ),
            };
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .child(div().h(px(BAR)).flex_shrink_0().window_control_area(WindowControlArea::Drag))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .pb(px(BAR))
                        .child(div().font(ui_font(FontWeight::MEDIUM)).child(title))
                        .child(div().text_color(theme.text_tertiary).child(hint)),
                )
                .into_any_element();
        };
        let span = Span { now: self.paused_at().unwrap_or(now), window_ms: WINDOW_MS };
        let index = self.store.agents().position(|x| x.id == a.id).unwrap_or(0);
        let color = theme.series(index);
        let stats = self.store.stats(&a.id, now);
        let tool = stats.as_ref().and_then(|s| s.tool.clone());
        let layers: Vec<Layer> = self
            .store
            .agents()
            .enumerate()
            .map(|(i, x)| Layer { series: self.series(&x.id), color: theme.series(i), emphasis: x.id == a.id })
            .collect();
        let peak = layers.iter().map(|l| l.series.peak()).fold(0.0, f64::max);
        let ceiling = chart::nice_ceiling(peak.max(5.0) * 1.1);
        // The inspected time under the pointer, and what the selected agent did then.
        let hover_t = match (self.hover_x, self.chart_bounds.get()) {
            (Some(x), Some(b)) => {
                let (bx, bw) = (f32::from(b.origin.x), f32::from(b.size.width));
                (x >= bx && x <= bx + bw && bw > 0.0)
                    .then_some(span.now - span.window_ms + ((x - bx) / bw) as f64 * span.window_ms)
            }
            _ => None,
        };
        let readout = hover_t.map(|t| {
            let value = layers.iter().find(|l| l.emphasis).and_then(|l| l.series.value_at(t));
            let status = match &self.frozen {
                Some(f) => f.status.get(&a.id).and_then(|log| log.status_at(t)),
                None => self.store.status_at(&a.id, t),
            };
            format!(
                "{} ago · {} · {}",
                fmt_duration(span.now - t),
                value.map_or("–".into(), |v| format!("{} t/s", fmt_rate(v))),
                status.map_or("–", |s| s.as_str())
            )
        });
        let animating = self.animating(now) && !self.reduce_motion;
        let pulse = if animating { 0.5 + 0.5 * ((now / 420.0).sin() as f32) } else { 0.5 };
        let overlay = Overlay { hover_t, pulse };
        let theme_c = *theme;
        let bounds_out = self.chart_bounds.clone();
        let y_label = |v: f64| div().text_size(px(11.)).text_color(theme.text_tertiary).child(fmt_axis(v));
        let tokens = fmt_count(stats.as_ref().map_or(0.0, |s| s.total_tokens));
        let errors = fmt_count(a.current.error_count.unwrap_or(0.0));
        let cost_usd = stats.as_ref().map_or(0.0, |s| s.cost_usd);
        let mut stats_row = match self.calls.get(&a.id) {
            // Calls reported when they end: what the last one did, and how many.
            Some(c) => {
                let last = c.last.as_ref();
                vec![
                    ("Output tokens", tokens),
                    ("Calls", fmt_count(c.total as f64)),
                    (
                        "Last call",
                        last.map_or("–".into(), |b| {
                            format!("{} tok · {:.1}s", fmt_count(b.count), (b.t - b.since) / 1000.0)
                        }),
                    ),
                    ("Last call rate", last.map_or("–".into(), |b| format!("{} t/s", fmt_rate(b.rate())))),
                    ("Errors", errors),
                ]
            }
            None => vec![
                ("Rate", format!("{} t/s", fmt_rate(a.current.tokens_rate))),
                ("Output tokens", tokens),
                ("Errors", errors),
            ],
        };
        // What the agent reports it cost, since AgentStat first saw it.
        if cost_usd > 0.0 {
            stats_row.insert(stats_row.len() - 1, ("Cost", fmt_cost(cost_usd)));
        }
        let paused = self.frozen.is_some();

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                // The selected agent names the view; this bar also moves the window.
                div()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .px_8()
                    .flex()
                    .items_center()
                    .gap_4()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(swatch(color))
                            .child(div().min_w_0().truncate().font(ui_font(FontWeight::SEMIBOLD)).child(a.name.clone()))
                            .when_some(source_tag(&a.id), |d, tag| d.child(tag_label(tag, theme)))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(theme.status_text(a.current.status, theme.text_tertiary))
                                    .child(status_line(
                                        a.current.status,
                                        tool.as_deref(),
                                        stats.as_ref().map_or(0.0, |s| s.status_ms),
                                    )),
                            ),
                    )
                    .child(
                        // Anything that keeps moving gets a pause control (also Space).
                        div()
                            .id("pause")
                            .flex_shrink_0()
                            .h(px(28.))
                            .px_3()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme.text_secondary)
                            .bg(theme.selected)
                            .hover(|d| d.text_color(theme.text))
                            .tooltip(tip("Space".into(), *theme))
                            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.toggle_pause(cx)))
                            .child(if paused { "▶" } else { "❚❚" })
                            .child(if paused { "Resume" } else { "Pause" }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px_8()
                    .pt_2()
                    .pb_6()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .gap_10()
                            .children(stats_row.into_iter().map(|(label, value)| Self::stat(theme, label, value))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(180.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                // The axis unit, or what's under the pointer.
                                div()
                                    .h(px(16.))
                                    .pl(px(40.))
                                    .text_size(px(12.))
                                    .text_color(if readout.is_some() {
                                        theme.text_secondary
                                    } else {
                                        theme.text_tertiary
                                    })
                                    .child(readout.unwrap_or_else(|| {
                                        if paused {
                                            "Paused · tokens per second".into()
                                        } else {
                                            "Tokens per second".into()
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .justify_between()
                                            .items_end()
                                            .w(px(28.))
                                            .pb(px(18.))
                                            .child(y_label(ceiling))
                                            .child(y_label(ceiling / 2.0))
                                            .child(y_label(0.0)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("chart")
                                                    .flex_1()
                                                    .on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _, cx| {
                                                        app.hover_x = Some(f32::from(e.position.x));
                                                        cx.notify();
                                                    }))
                                                    .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                                                        if !*hovered {
                                                            app.hover_x = None;
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(
                                                        canvas(
                                                            |_, _, _| {},
                                                            move |b: Bounds<Pixels>, _, window, _| {
                                                                bounds_out.set(Some(b));
                                                                chart::paint_chart(
                                                                    window, b, &layers, span, ceiling, &theme_c,
                                                                    &overlay,
                                                                )
                                                            },
                                                        )
                                                        .size_full(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .justify_between()
                                                    .text_size(px(11.))
                                                    .text_color(theme.text_tertiary)
                                                    .child("−60s")
                                                    .child("−30s")
                                                    .child(if paused { "paused" } else { "now" }),
                                            ),
                                    ),
                            ),
                    )
                    .child(self.recent_list(theme, now)),
            )
            .into_any_element()
    }

    fn recent_list(&self, theme: &Theme, now: f64) -> impl IntoElement {
        let rows = self.recent.iter().rev().take(4).map(|r| {
            let (glyph, c) = match (r.resolved, r.critical) {
                (true, _) => ("✓", theme.text_tertiary),
                (false, true) => ("◆", theme.critical),
                (false, false) => ("▲", theme.warning),
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .child(div().w(px(12.)).text_color(c).child(glyph))
                .child(div().flex_shrink_0().font(ui_font(FontWeight::MEDIUM)).child(r.name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(theme.text_secondary).child(if r.resolved {
                    format!("resolved: {}", r.message)
                } else {
                    r.message.clone()
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.text_tertiary)
                        .child(format!("{} ago", fmt_duration(now - r.at))),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_4()
            .border_t_1()
            .border_color(theme.border)
            .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child("Recent anomalies"))
            .when(self.recent.is_empty(), |d| {
                d.child(div().text_size(px(12.)).text_color(theme.text_tertiary).child("None so far."))
            })
            .children(rows)
    }

    /// Whether anything on the chart is moving: some agent's data is still in
    /// view, so the lines scroll. (A hidden or covered window draws nothing.)
    fn animating(&self, now: f64) -> bool {
        self.frozen.is_none()
            && (self.heard.values().any(|t| now - t < WINDOW_MS)
                || self.store.agents().any(|a| a.current.tokens_rate > 0.0))
    }
}

impl Render for AgentStatApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = match window.appearance() {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => DARK,
            _ => LIGHT,
        };
        let now = now_ms();
        // Each frame moves the view; the lines' data only changes with updates.
        self.refresh(now);
        // Scroll smoothly while anything on the chart moves, focused or not (you
        // watch it while working elsewhere); never with Reduce Motion. The system
        // stops drawing a covered or minimized window, so that costs nothing.
        let smooth = self.animating(now) && !self.reduce_motion;
        if smooth && !self.frame_pending {
            self.frame_pending = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SCROLL_FRAME).await;
                this.update(cx, |app, cx| {
                    app.frame_pending = false;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        if let Some((renders, active, _)) = &mut self.debug {
            *renders += 1;
            *active = window.is_window_active();
        }
        let focused = self.focus.is_focused(window);
        div()
            .size_full()
            .flex()
            .bg(theme.bg)
            .text_color(theme.text)
            .text_size(px(13.))
            .font(ui_font(FontWeight::NORMAL))
            .track_focus(&self.focus)
            .key_context("AgentStat")
            .on_action(cx.listener(|app, _: &SelectNext, _, cx| app.step(1, cx)))
            .on_action(cx.listener(|app, _: &SelectPrevious, _, cx| app.step(-1, cx)))
            .on_action(cx.listener(|app, _: &TogglePause, _, cx| app.toggle_pause(cx)))
            .child(self.sidebar(&theme, now, focused, cx))
            .child(if self.today {
                self.today_view(&theme, cx).into_any_element()
            } else {
                self.detail(&theme, now, cx).into_any_element()
            })
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("down", SelectNext, Some("AgentStat")),
            KeyBinding::new("up", SelectPrevious, Some("AgentStat")),
            KeyBinding::new("j", SelectNext, Some("AgentStat")),
            KeyBinding::new("k", SelectPrevious, Some("AgentStat")),
            KeyBinding::new("space", TogglePause, Some("AgentStat")),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", Hide, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Hide, _| menubar::hide_app());
        let bounds = Bounds::centered(None, size(px(1080.), px(680.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // Content runs to the top: the columns are full height, and the
                    // app's name isn't repeated inside the window.
                    titlebar: Some(TitlebarOptions {
                        title: Some("AgentStat".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.), px(12.))),
                    }),
                    window_min_size: Some(size(px(760.), px(480.))),
                    focus: true,
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| AgentStatApp::new(window, cx)),
            )
            .expect("open window");
        menubar::guard_key_window();
        window
            .update(cx, |_, window, cx| {
                // Closing the window hides AgentStat: it keeps notifying and stays
                // in the menu bar. Quit from there or with Cmd-Q.
                window.on_window_should_close(cx, |_, _| {
                    menubar::hide_app();
                    false
                });
            })
            .ok();
        cx.activate(true);
    });
}
