//! Replays your own Claude Code history through the loop detector, to see
//! what it would have said: `cargo run -q --example replay_loops [dir]`
//! (default ~/.claude/projects). Reads transcripts locally and prints only
//! counts and the alerts' messages.

use std::collections::{HashMap, HashSet};

use agentstat_daemon::loops::Loops;
use serde_json::Value;

fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

fn time(s: &str) -> f64 {
    // "2026-12-06T10:17:37.564Z" → ms since the day began is enough within a session.
    let (date, t) = s.split_once('T').unwrap_or(("", ""));
    let day: f64 = date.replace('-', "").parse().unwrap_or(0.0);
    let mut parts = t.trim_end_matches('Z').split(':').map(|x| x.parse::<f64>().unwrap_or(0.0));
    let (h, m, sec) = (parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0));
    day * 86_400_000.0 + ((h * 60.0 + m) * 60.0 + sec) * 1000.0
}

fn main() {
    // AGENTSTAT_VERBOSE=1 also prints the calls before each alert (your own text: keep it local).
    let verbose = std::env::var("AGENTSTAT_VERBOSE").is_ok();
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = std::env::args().nth(1).unwrap_or(format!("{home}/.claude/projects"));
    let mut all = Vec::new();
    files(std::path::Path::new(&dir), &mut all);
    let (mut calls, mut turns, mut alerts) = (0, 0, Vec::new());
    for f in &all {
        let mut loops = Loops::default();
        let mut uses: HashMap<String, (String, Value)> = HashMap::new();
        let mut seen = HashSet::new();
        let mut recent: Vec<String> = Vec::new();
        for line in std::fs::read_to_string(f).unwrap_or_default().lines() {
            let Ok(d) = serde_json::from_str::<Value>(line) else { continue };
            let t = time(d["timestamp"].as_str().unwrap_or(""));
            let content = &d["message"]["content"];
            // A prompt from the person starts a new turn.
            if d["type"] == "user" && (content.is_string() || content[0]["type"] == "text") {
                loops.reset();
                turns += 1;
            }
            for x in content.as_array().into_iter().flatten() {
                match x["type"].as_str() {
                    Some("tool_use") => {
                        let id = x["id"].as_str().unwrap_or("").to_string();
                        uses.insert(id, (x["name"].as_str().unwrap_or("").to_string(), x["input"].clone()));
                    }
                    Some("tool_result") => {
                        let id = x["tool_use_id"].as_str().unwrap_or("");
                        let Some((name, input)) = uses.get(id) else { continue };
                        if !seen.insert(id.to_string()) {
                            continue;
                        }
                        calls += 1;
                        let result = if d["toolUseResult"].is_null() { &x["content"] } else { &d["toolUseResult"] };
                        let error = x["is_error"].as_bool().unwrap_or(false);
                        // Live, a denial is its own hook (PermissionDenied), which the detector never sees.
                        if error && result.to_string().contains("Permission for this") {
                            continue;
                        }
                        if verbose {
                            let short = |v: &Value| v.to_string().chars().take(90).collect::<String>();
                            recent.push(format!(
                                "{name}{} {} => {}",
                                if error { " ERR" } else { "" },
                                short(input),
                                short(result)
                            ));
                        }
                        if let Some(m) = loops.observe(name, input, Some(result), error, t) {
                            alerts.push(format!("{m}  ({})", f.file_name().unwrap().to_string_lossy()));
                            if verbose {
                                for r in &recent[recent.len().saturating_sub(10)..] {
                                    alerts.push(format!("      {r}"));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    println!("{} transcripts, {turns} prompts, {calls} tool calls, {} alerts", all.len(), alerts.len());
    for a in alerts {
        println!("  {a}");
    }
}
