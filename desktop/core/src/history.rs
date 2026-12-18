//! A day of session history: the records the service keeps per agent, and
//! the per-project summary the app and `agentstat today` show.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// One agent on one day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    /// Its display name ("agentstat", "agentstat · Explore").
    pub name: String,
    /// First and last activity that day (ms since the epoch).
    pub first: f64,
    pub last: f64,
    /// Time spent working (not finished), in ms.
    pub working_ms: f64,
    pub output_tokens: f64,
    pub cost_usd: f64,
    pub tools: u64,
    pub errors: u64,
    pub stalls: u64,
    pub runaways: u64,
    pub thrash: u64,
    /// Times it was caught going in circles.
    pub loops: u64,
    /// Times it stopped to wait on the person (a permission prompt, a question).
    pub asks: u64,
}

impl Record {
    /// The project: the name without a subagent or session suffix.
    pub fn project(&self) -> &str {
        self.name.split(" · ").next().unwrap_or(&self.name)
    }
}

/// A day's records, by agent id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub date: String,
    pub agents: BTreeMap<String, Record>,
    /// Budget alerts already sent that day: step and limit ("cost-80@20", …).
    pub alerts: Vec<String>,
}

/// Daily limits. Unset ones don't apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Budget {
    pub daily_cost_usd: Option<f64>,
    pub daily_output_tokens: Option<f64>,
}

/// Alert at these shares of a limit.
pub const BUDGET_STEPS: [u32; 2] = [80, 100];

/// One budget alert due: its key (for [`Day::alerts`]) and what to say.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetAlert {
    /// Which limit: "cost" or "tokens".
    pub what: &'static str,
    /// The step and the limit it was for: changing the limit starts afresh.
    pub key: String,
    pub message: String,
}

impl Budget {
    pub fn is_set(&self) -> bool {
        self.daily_cost_usd.is_some() || self.daily_output_tokens.is_some()
    }

    /// The day's alerts that are due and not yet sent: only the highest step
    /// crossed per limit (a day that jumps past 100% doesn't also say 80%).
    pub fn due(&self, day: &Day) -> Vec<BudgetAlert> {
        let total = summarize(day).1;
        let mut out = Vec::new();
        let limits =
            [("cost", self.daily_cost_usd, total.cost_usd), ("tokens", self.daily_output_tokens, total.output_tokens)];
        for (what, limit, used) in limits {
            let Some(limit) = limit.filter(|l| l.is_finite() && *l > 0.0) else { continue };
            let Some(step) = BUDGET_STEPS.iter().rev().find(|s| used >= limit * **s as f64 / 100.0) else {
                continue;
            };
            let key = format!("{what}-{step}@{limit}");
            // Already sent for this limit, or a higher step was.
            let sent = |s: u32| day.alerts.contains(&format!("{what}-{s}@{limit}"));
            if BUDGET_STEPS.iter().any(|s| s >= step && sent(*s)) {
                continue;
            }
            let (used, limit) = match what {
                "cost" => (format!("${used:.2}"), format!("${limit:.2}")),
                _ => (format_tokens(used), format_tokens(limit)),
            };
            let noun = if what == "cost" { "cost" } else { "output tokens" };
            let message = if *step >= 100 {
                format!("Today's {noun} reached {used}, over the {limit} budget")
            } else {
                format!("Today's {noun} reached {used}, {step}% of the {limit} budget")
            };
            out.push(BudgetAlert { what, key, message });
        }
        out
    }
}

/// "1.2k", "2.0M".
pub fn format_tokens(v: f64) -> String {
    if v >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if v >= 1e3 {
        format!("{:.1}k", v / 1e3)
    } else {
        format!("{v:.0}")
    }
}

/// Whether `s` looks like a date this module wrote (so it's safe in a path).
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// One project's day: its sessions and subagents added up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub project: String,
    /// Top-level sessions (subagents counted apart).
    pub sessions: usize,
    pub subagents: usize,
    pub first: f64,
    pub last: f64,
    pub working_ms: f64,
    pub output_tokens: f64,
    pub cost_usd: f64,
    pub tools: u64,
    pub errors: u64,
    pub anomalies: u64,
}

/// The day by project, most recently active first, and the day's total
/// (its `project` is empty).
pub fn summarize(day: &Day) -> (Vec<Row>, Row) {
    let mut rows: BTreeMap<&str, Row> = BTreeMap::new();
    let mut total = Row::default();
    let mut sessions: HashSet<&str> = HashSet::new();
    for (id, r) in &day.agents {
        let row = rows.entry(r.project()).or_insert_with(|| Row {
            project: r.project().to_string(),
            first: r.first,
            ..Row::default()
        });
        // A subagent's id is its session's id and its own: `<session>/<agent>`.
        let session = id.split('/').next().unwrap_or(id);
        if id.contains('/') {
            row.subagents += 1;
            total.subagents += 1;
        }
        if sessions.insert(session) {
            row.sessions += 1;
            total.sessions += 1;
        }
        for x in [&mut *row, &mut total] {
            x.first = if x.first == 0.0 { r.first } else { x.first.min(r.first) };
            x.last = x.last.max(r.last);
            x.working_ms += r.working_ms;
            x.output_tokens += r.output_tokens;
            x.cost_usd += r.cost_usd;
            x.tools += r.tools;
            x.errors += r.errors;
            x.anomalies += r.stalls + r.runaways + r.thrash;
        }
    }
    let mut rows: Vec<Row> = rows.into_values().collect();
    rows.sort_by(|a, b| b.last.total_cmp(&a.last));
    (rows, total)
}

/// Several days added up: what `agentstat week` and its card show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Week {
    /// The first and last date with anything recorded.
    pub first: String,
    pub last: String,
    /// Days with anything recorded.
    pub active_days: usize,
    pub sessions: usize,
    pub subagents: usize,
    pub working_ms: f64,
    pub output_tokens: f64,
    pub cost_usd: f64,
    pub tools: u64,
    pub errors: u64,
    /// Stalls and runaways caught.
    pub stalls: u64,
    pub loops: u64,
    pub asks: u64,
    /// Time working by agent ("Claude Code", "Codex", …), most first.
    pub by_agent: Vec<(String, f64)>,
    /// Time working by project, most first.
    pub projects: Vec<(String, f64)>,
    /// The day with the most time working, and how much.
    pub busiest: Option<(String, f64)>,
}

/// Which coding agent an agent id belongs to, for people.
pub fn agent_label(id: &str) -> &'static str {
    match id.split(':').next().unwrap_or("") {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "cursor" => "Cursor",
        "gemini" => "Gemini CLI",
        "grok" => "Grok Build",
        _ => "Other",
    }
}

/// Add up `days` (any order; empty ones are skipped).
pub fn week(days: &[Day]) -> Week {
    let mut w = Week::default();
    let mut by_agent: BTreeMap<&'static str, f64> = BTreeMap::new();
    let mut projects: BTreeMap<String, f64> = BTreeMap::new();
    let mut dates: Vec<&str> = Vec::new();
    // A session that ran past midnight is in two days: counted once.
    let (mut sessions, mut subagents): (HashSet<&str>, HashSet<&str>) = (HashSet::new(), HashSet::new());
    for day in days.iter().filter(|d| !d.agents.is_empty()) {
        dates.push(&day.date);
        let mut day_ms = 0.0;
        for (id, r) in &day.agents {
            w.output_tokens += r.output_tokens;
            w.cost_usd += r.cost_usd;
            w.tools += r.tools;
            w.errors += r.errors;
            w.stalls += r.stalls + r.runaways;
            w.loops += r.loops;
            w.asks += r.asks;
            // Time working is the sessions' own: a subagent works while its
            // session waits on it, so adding both would count that time twice.
            if id.contains('/') {
                subagents.insert(id);
                continue;
            }
            sessions.insert(id);
            day_ms += r.working_ms;
            *by_agent.entry(agent_label(id)).or_default() += r.working_ms;
            *projects.entry(r.project().to_string()).or_default() += r.working_ms;
        }
        w.working_ms += day_ms;
        if w.busiest.as_ref().is_none_or(|(_, ms)| day_ms > *ms) {
            w.busiest = Some((day.date.clone(), day_ms));
        }
    }
    w.sessions = sessions.len();
    w.subagents = subagents.len();
    dates.sort_unstable();
    w.active_days = dates.len();
    w.first = dates.first().map(|d| d.to_string()).unwrap_or_default();
    w.last = dates.last().map(|d| d.to_string()).unwrap_or_default();
    let ranked = |m: Vec<(String, f64)>| {
        let mut v: Vec<(String, f64)> = m.into_iter().filter(|(_, ms)| *ms > 0.0).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    };
    w.by_agent = ranked(by_agent.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
    w.projects = ranked(projects.into_iter().collect());
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_week_adds_up_its_days() {
        let rec = |name: &str, working_ms: f64| Record {
            name: name.into(),
            working_ms,
            output_tokens: 1000.0,
            loops: 1,
            asks: 2,
            stalls: 1,
            ..Record::default()
        };
        let mut mon = Day { date: "2026-12-14".into(), ..Day::default() };
        mon.agents.insert("claude:s1".into(), rec("api", 3_600_000.0));
        mon.agents.insert("claude:s1/a1".into(), rec("api · Explore", 600_000.0));
        mon.agents.insert("codex:c1".into(), rec("web", 1_800_000.0));
        let mut wed = Day { date: "2026-12-16".into(), ..Day::default() };
        wed.agents.insert("claude:s2".into(), rec("api", 7_200_000.0));
        // s1 ran past midnight into Tuesday: still one session.
        let mut tue = Day { date: "2026-12-15".into(), ..Day::default() };
        tue.agents.insert("claude:s1".into(), Record { working_ms: 0.0, ..rec("api", 0.0) });
        let empty = Day { date: "2026-12-13".into(), ..Day::default() };
        let w = week(&[wed, empty, tue, mon]);
        assert_eq!((w.first.as_str(), w.last.as_str(), w.active_days), ("2026-12-14", "2026-12-16", 3));
        assert_eq!((w.sessions, w.subagents), (3, 1));
        // The subagent's 10 minutes were inside its session's hour.
        assert_eq!(w.working_ms, 12_600_000.0);
        assert_eq!((w.loops, w.asks, w.stalls), (5, 10, 5));
        assert_eq!(w.by_agent, vec![("Claude Code".into(), 10_800_000.0), ("Codex".into(), 1_800_000.0)]);
        assert_eq!(w.projects[0], ("api".into(), 10_800_000.0));
        assert_eq!(w.busiest, Some(("2026-12-16".into(), 7_200_000.0)));
        assert_eq!(week(&[]), Week::default());
    }

    #[test]
    fn budget_alerts_come_once_per_step_and_skip_a_passed_step() {
        let mut day = Day::default();
        let rec = |cost: f64, tokens: f64| Record {
            name: "api".into(),
            cost_usd: cost,
            output_tokens: tokens,
            ..Record::default()
        };
        let b = Budget { daily_cost_usd: Some(10.0), daily_output_tokens: Some(1_000_000.0) };
        day.agents.insert("a".into(), rec(5.0, 10.0));
        assert_eq!(b.due(&day), vec![]);
        day.agents.insert("a".into(), rec(8.5, 10.0));
        let due = b.due(&day);
        assert_eq!(due[0].key, "cost-80@10");
        assert_eq!(due[0].message, "Today's cost reached $8.50, 80% of the $10.00 budget");
        day.alerts.push(due[0].key.clone());
        assert_eq!(b.due(&day), vec![]);
        // Straight past 100% on tokens: one alert, not two.
        day.agents.insert("a".into(), rec(8.5, 1_200_000.0));
        let due = b.due(&day);
        assert_eq!(due.len(), 1);
        assert_eq!(
            (due[0].key.as_str(), due[0].message.as_str()),
            ("tokens-100@1000000", "Today's output tokens reached 1.2M, over the 1.0M budget")
        );
        day.alerts.push(due[0].key.clone());
        assert_eq!(b.due(&day), vec![]);
        assert!(Budget::default().due(&day).is_empty());
        // A raised limit starts afresh: its own 80% alerts again.
        let raised = Budget { daily_cost_usd: Some(10.5), daily_output_tokens: Some(1_000_000.0) };
        assert_eq!(raised.due(&day).iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), vec!["cost-80@10.5"]);
    }

    #[test]
    fn the_project_drops_a_subagent_or_session_suffix() {
        let r = |n: &str| Record { name: n.into(), ..Record::default() };
        assert_eq!(r("agentstat · Explore").project(), "agentstat");
        assert_eq!(r("agentstat").project(), "agentstat");
    }

    #[test]
    fn a_day_adds_up_by_project_with_subagents_in_their_session() {
        let rec = |name: &str, last: f64, tokens: f64| Record {
            name: name.into(),
            first: 1.0,
            last,
            output_tokens: tokens,
            working_ms: 1_000.0,
            stalls: 1,
            ..Record::default()
        };
        let mut day = Day::default();
        day.agents.insert("claude:s1".into(), rec("api", 10.0, 100.0));
        day.agents.insert("claude:s1/a1".into(), rec("api · Explore", 12.0, 50.0));
        day.agents.insert("claude:s2".into(), rec("api · s2abcd", 5.0, 10.0));
        day.agents.insert("claude:s3".into(), rec("web", 20.0, 1.0));
        let (rows, total) = summarize(&day);
        assert_eq!(rows.iter().map(|r| r.project.as_str()).collect::<Vec<_>>(), vec!["web", "api"]);
        let api = &rows[1];
        assert_eq!((api.sessions, api.subagents, api.output_tokens, api.anomalies), (2, 1, 160.0, 3));
        assert_eq!((total.sessions, total.subagents, total.working_ms, total.last), (3, 1, 4_000.0, 20.0));
    }
}
