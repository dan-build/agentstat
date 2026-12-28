//! Going in circles: an agent repeating itself with nothing to show for it.
//!
//! Built from finished tool calls (their input and result), not from rates.
//! Four patterns, each judged within one turn and within [`WINDOW_MS`]:
//!
//! - **The same failure**: a tool fails with the same error [`REPEATS`]
//!   times, whatever the agent tried in between and however it varied the
//!   call (`npm install`, `npm install --force`, … all with the same 404).
//!
//! Messages are plain text, for a notification: "npm test failed the same
//! way 3 times".
//! - **The same call, nothing new**: the same call gets the same result for
//!   the [`REPEATS`]th time, and every call since the last one repeated an
//!   earlier call and its result too: the agent is cycling.
//! - **Back and forth**: the same edit made and undone, [`REPEATS`] edits in all.
//! - **Searching in vain**: [`EMPTY_SEARCHES`] searches in a row that found
//!   nothing, with no edit between them.
//!
//! Waiting isn't looping: a shell command that sleeps or watches never counts
//! as cycling, and its failure only after one more repeat.
//! Results are compared with durations ("2.31s", "120ms") blanked, so a test
//! run that only differs in its timing still counts as the same result.
//! Only hashes are kept, never the calls' text.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;

/// Repeats within this long count together.
pub const WINDOW_MS: f64 = 600_000.0;
/// How many times a call repeats before it counts as a loop.
pub const REPEATS: usize = 3;
/// Searches in a row that found nothing before it counts as searching in vain.
pub const EMPTY_SEARCHES: usize = 6;
/// A failure's output must be at least this long to identify it by itself
/// (shorter, like "Exit code 1", the call has to match too).
const MIN_FAILURE_LEN: usize = 24;

/// The told-key for searching in vain (one per turn; hashes are never this).
const EMPTY_KEY: u64 = u64::MAX;
/// Calls remembered per agent (a busy turn can't grow it without bound).
const MAX_CALLS: usize = 400;

struct Call {
    time: f64,
    /// The call: tool, input and result.
    key: u64,
    /// A failure: the tool and its error, whatever the input was.
    failure: Option<u64>,
    /// Its first time in the window.
    novel: bool,
    /// For an edit: the change, whichever way round it was made.
    change: Option<u64>,
}

/// One agent's recent tool calls.
#[derive(Default)]
pub struct Loops {
    calls: VecDeque<Call>,
    /// Loops already reported, until they leave the window.
    told: Vec<(u64, f64)>,
    /// Searches in a row that found nothing.
    empty: usize,
}

impl Loops {
    /// A new turn: the person has stepped in, so what came before doesn't count.
    pub fn reset(&mut self) {
        self.calls.clear();
        self.told.clear();
        self.empty = 0;
    }

    /// A finished tool call. Returns what to tell the person when it closes a loop.
    pub fn observe(
        &mut self,
        tool: &str,
        input: &Value,
        result: Option<&Value>,
        error: bool,
        now: f64,
    ) -> Option<String> {
        if tool.is_empty() {
            return None;
        }
        let waiting = waits(tool, input);
        self.calls.retain(|c| now - c.time <= WINDOW_MS);
        while self.calls.len() >= MAX_CALLS {
            self.calls.pop_front();
        }
        self.told.retain(|(_, t)| now - t <= WINDOW_MS);

        let mut h = DefaultHasher::new();
        tool.hash(&mut h);
        hash_value(input, &mut h, true);
        hash_value(result.unwrap_or(&Value::Null), &mut h, false);
        error.hash(&mut h);
        let key = h.finish();
        let change = change_of(tool, input);
        let failure = error.then(|| failure_of(tool, input, result)).flatten().or(error.then_some(key));

        // Searching in vain: an edit or a search that found something starts over.
        match search_found(tool, input, result) {
            Some(false) => self.empty += 1,
            Some(true) => self.empty = 0,
            None if change.is_some() || matches!(tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") => {
                self.empty = 0
            }
            None => {}
        }

        let before: Vec<usize> = (0..self.calls.len()).filter(|&i| self.calls[i].key == key).collect();
        let novel = before.is_empty();
        let repeats = before.len() + 1;
        let failures = failure.map_or(0, |f| self.calls.iter().filter(|c| c.failure == Some(f)).count() + 1);
        let cycling = before.last().is_some_and(|&last| self.calls.iter().skip(last + 1).all(|c| !c.novel));
        let flips = change.map_or(0, |c| self.calls.iter().filter(|x| x.change == Some(c)).count() + 1);
        self.calls.push_back(Call { time: now, key, failure, novel, change });

        let target = target(tool, input);
        let (loop_key, message) = if change.is_some() && flips >= REPEATS {
            let file = input.get("file_path").or_else(|| input.get("path")).and_then(|f| f.as_str()).unwrap_or("");
            (change.unwrap_or_default(), format!("made and undid the same edit in {} {flips} times", file_name(file)))
        } else if failures >= REPEATS + usize::from(waiting) {
            (failure.unwrap_or(key), format!("{target} failed the same way {failures} times"))
        } else if repeats >= REPEATS && cycling && !waiting {
            (key, format!("repeated {target} {repeats} times, same result each time"))
        } else if self.empty >= EMPTY_SEARCHES {
            (EMPTY_KEY, format!("searched {} times in a row and found nothing", self.empty))
        } else {
            return None;
        };
        if self.told.iter().any(|(k, _)| *k == loop_key) {
            return None;
        }
        self.told.push((loop_key, now));
        Some(message)
    }
}

/// A shell command that waits on purpose (sleep, watch, a polling loop).
fn waits(tool: &str, input: &Value) -> bool {
    shell(tool) && {
        let c = command(input);
        ["sleep ", "watch ", "until ", "while ", "--watch", " wait"].iter().any(|w| c.contains(w))
    }
}

/// A failure by its error alone, when the error says enough to tell it apart.
fn failure_of(tool: &str, input: &Value, result: Option<&Value>) -> Option<u64> {
    let text = match result? {
        Value::String(s) => s.clone(),
        Value::Object(m) => ["stdout", "stderr", "error", "content", "output", "llmContent"]
            .iter()
            .filter_map(|k| m.get(*k).and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = without_durations(text.trim());
    if text.len() < MIN_FAILURE_LEN {
        return None;
    }
    // A shell command's arguments are what a looping agent varies; a file
    // tool's failure is about its file.
    let mut h = DefaultHasher::new();
    if shell(tool) {
        "shell".hash(&mut h);
    } else {
        tool.hash(&mut h);
        input.get("file_path").or_else(|| input.get("path")).map(|f| f.to_string()).hash(&mut h);
    }
    text.hash(&mut h);
    Some(h.finish())
}

fn shell(tool: &str) -> bool {
    matches!(tool, "Bash" | "bash" | "shell" | "exec_command" | "local_shell" | "run_shell_command")
}

/// For a search (Grep, Glob, or a shell `grep`, `rg`, `find`, …): whether it
/// found anything.
fn search_found(tool: &str, input: &Value, result: Option<&Value>) -> Option<bool> {
    let r = result.unwrap_or(&Value::Null);
    let text = |v: Option<&Value>| v.and_then(|x| x.as_str()).map(|s| s.trim().to_string());
    match tool {
        "Grep" | "Glob" | "search_file_content" | "glob" => {
            // Found if any count says so (Grep's content mode reports
            // `numFiles: 0` with matching lines in `content`).
            let counts = [
                r.get("numFiles").and_then(|n| n.as_u64()),
                r.get("numLines").and_then(|n| n.as_u64()),
                r.get("numMatches").and_then(|n| n.as_u64()),
                r.get("filenames").and_then(|f| f.as_array()).map(|f| f.len() as u64),
                text(r.get("content")).map(|c| c.len() as u64),
            ];
            if counts.iter().any(Option::is_some) {
                return Some(counts.iter().flatten().any(|n| *n > 0));
            }
            // Gemini CLI says it in words.
            let said = text(r.get("llmContent")).or(text(Some(r)))?;
            Some(!said.is_empty() && !said.starts_with("No ") && !said.starts_with("Found 0"))
        }
        _ if shell(tool) => {
            let head = command_head(&command(input));
            let program = head.split(' ').next().unwrap_or("");
            let searching = matches!(program, "grep" | "rg" | "ag" | "find" | "fd" | "ack")
                || head == "git grep"
                || (head.starts_with("git log") && command(input).contains(" -S"));
            searching.then(|| {
                let out = text(r.get("stdout")).or(text(Some(r))).unwrap_or_default();
                !out.is_empty()
            })
        }
        _ => None,
    }
}

/// The command of a shell call (Codex sends it as a list of words).
fn command(input: &Value) -> String {
    match input.get("command").or_else(|| input.get("cmd")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(words)) => words.iter().filter_map(|w| w.as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// An edit's change, the same whichever way round it was made.
fn change_of(tool: &str, input: &Value) -> Option<u64> {
    if !matches!(tool, "Edit" | "MultiEdit" | "str_replace" | "replace") {
        return None;
    }
    let file = input.get("file_path").or_else(|| input.get("path"))?.as_str()?;
    let old = input.get("old_string")?.as_str()?;
    let new = input.get("new_string")?.as_str()?;
    if old == new {
        return None;
    }
    let mut h = DefaultHasher::new();
    file.hash(&mut h);
    old.min(new).hash(&mut h);
    old.max(new).hash(&mut h);
    Some(h.finish())
}

/// What the call was about, for the message: "npm test", "app.ts", "Grep".
fn target(tool: &str, input: &Value) -> String {
    let file = input.get("file_path").or_else(|| input.get("path")).and_then(|f| f.as_str());
    let c = command(input);
    if !c.is_empty() {
        command_head(&c)
    } else if let Some(f) = file {
        let name = file_name(f);
        if matches!(tool, "Read" | "read_file") { name } else { format!("{tool} on {name}") }
    } else {
        tool.chars().take(48).collect()
    }
}

/// A path's last part, short enough for a notification.
fn file_name(f: &str) -> String {
    let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned());
    name.unwrap_or_else(|| f.to_string()).chars().take(48).collect()
}

/// Programs whose next word is a subcommand worth naming ("npm test",
/// "git push"). For any other program only its name is shown: its next word
/// could be a password, a token or a path.
const SUBCOMMANDS: [&str; 40] = [
    "npm",
    "npx",
    "pnpm",
    "yarn",
    "bun",
    "bunx",
    "deno",
    "cargo",
    "go",
    "git",
    "gh",
    "docker",
    "docker-compose",
    "podman",
    "kubectl",
    "helm",
    "terraform",
    "tofu",
    "make",
    "pip",
    "pip3",
    "poetry",
    "uv",
    "pipenv",
    "conda",
    "mvn",
    "gradle",
    "gradlew",
    "dotnet",
    "swift",
    "bundle",
    "rails",
    "rake",
    "mix",
    "flutter",
    "dart",
    "composer",
    "brew",
    "alembic",
    "flyway",
];

/// Splits outside quotes at any of `seps`.
fn split_unquoted<'a>(s: &'a str, seps: &[&str]) -> Vec<&'a str> {
    let (mut parts, mut start, mut quote, mut i) = (Vec::new(), 0, None::<char>, 0);
    while i < s.len() {
        let ch = s[i..].chars().next().unwrap_or(' ');
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' || ch == '`' => quote = Some(ch),
            None => {
                if let Some(sep) = seps.iter().find(|sep| s[i..].starts_with(**sep)) {
                    parts.push(&s[start..i]);
                    i += sep.len();
                    start = i;
                    continue;
                }
            }
        }
        i += ch.len_utf8();
    }
    parts.push(&s[start..]);
    parts
}

/// A command's program, and for well-known tools its subcommand ("npm test",
/// "cargo build"), never its arguments: they can hold paths, tokens or secrets.
fn command_head(c: &str) -> String {
    let skip = |p: &str| {
        p.is_empty()
            || ["cd", "true", "done", "fi", "esac", "}", "{"].contains(&p)
            || ["cd ", "sleep ", "for ", "while ", "if ", "export ", "set "].iter().any(|k| p.starts_with(k))
    };
    // The step that decides the result: the last in a chain (`rm -rf x &&
    // npm install`), the first in a pipe (`npm test | tail`). Only the first
    // line: the rest is a heredoc's text or a script.
    let line = c.lines().next().unwrap_or("");
    let part = split_unquoted(line, &["&&", "||", ";"])
        .into_iter()
        .map(|p| split_unquoted(p, &["|"])[0].trim())
        .map(|p| ["do ", "then ", "else "].iter().fold(p, |p, k| p.strip_prefix(k).unwrap_or(p)).trim())
        .rfind(|p| !skip(p))
        .unwrap_or("");
    let words: Vec<&str> = split_unquoted(part, &[" ", "\t"]).into_iter().filter(|w| !w.is_empty()).collect();
    // Leading VAR=value assignments aren't the program.
    let assignment = |w: &str| {
        w.split_once('=')
            .is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
    };
    let mut rest = words.iter().copied().skip_while(|w| assignment(w));
    let Some(program) = rest.next() else { return "a command".into() };
    let program = program.rsplit('/').next().unwrap_or(program);
    let plain = |w: &str, n: usize| {
        !w.is_empty()
            && w.len() <= n
            && w.chars().next().is_some_and(|ch| ch.is_ascii_alphanumeric())
            && w.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-' | ':'))
    };
    if !plain(program, 32) {
        return "a command".into();
    }
    // `bash -lc "npm test"` (how Codex runs commands): name what it runs.
    let next = rest.next();
    if matches!(program, "bash" | "sh" | "zsh")
        && matches!(next, Some("-c" | "-lc" | "-ic" | "-lic"))
        && let Some(script) = rest.next()
    {
        return command_head(script.trim_matches(|ch| ch == '"' || ch == '\''));
    }
    match next {
        Some(sub) if SUBCOMMANDS.contains(&program) && plain(sub, 24) => format!("{program} {sub}"),
        _ => program.to_string(),
    }
}

/// Hashes JSON with object keys in order, leaving out what differs between
/// identical calls: a shell call's description and timeout, a result's
/// timings, and durations written into text.
fn hash_value(v: &Value, h: &mut DefaultHasher, input: bool) {
    const INPUT_SKIP: [&str; 3] = ["description", "timeout", "run_in_background"];
    const RESULT_SKIP: [&str; 6] =
        ["durationMs", "duration_ms", "durationSeconds", "timestamp", "totalDurationMs", "interrupted"];
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for k in keys {
                if (input && INPUT_SKIP.contains(&k.as_str())) || (!input && RESULT_SKIP.contains(&k.as_str())) {
                    continue;
                }
                k.hash(h);
                hash_value(&m[k], h, input);
            }
            0xFFu8.hash(h);
        }
        Value::Array(a) => {
            for x in a {
                hash_value(x, h, input);
            }
            0xFEu8.hash(h);
        }
        Value::String(s) if !input => without_durations(s).hash(h),
        other => other.to_string().hash(h),
    }
}

/// Text with timestamps ("2026-12-06T10_17_37_564Z", "10:17:37"), random
/// ids ("req_3bb81e3c29b6") and durations ("2.31s", "120 ms", "1.5 min")
/// blanked to `#`.
fn without_durations(s: &str) -> String {
    without_units(&without_times(s))
}

/// Blanks dates with an optional time, and clock times.
fn without_times(s: &str) -> String {
    let b = s.as_bytes();
    let digits = |i: usize, n: usize| b.get(i..i + n).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let sep = |i: usize, set: &[u8]| b.get(i).is_some_and(|c| set.contains(c));
    // A clock time at i ("10:17:37", "10_17_37", with fractions): its length.
    let clock = |i: usize| -> Option<usize> {
        if !(digits(i, 2) && sep(i + 2, b":_") && digits(i + 3, 2) && sep(i + 5, b":_") && digits(i + 6, 2)) {
            return None;
        }
        let mut j = i + 8;
        if sep(j, b"._") && digits(j + 1, 1) {
            j += 1;
            while digits(j, 1) {
                j += 1;
            }
        }
        Some(j - i)
    };
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if boundary && digits(i, 4) && sep(i + 4, b"-") && digits(i + 5, 2) && sep(i + 7, b"-") && digits(i + 8, 2) {
            let mut j = i + 10;
            if sep(j, b"T ")
                && let Some(n) = clock(j + 1)
            {
                j += 1 + n;
                if sep(j, b"Z") {
                    j += 1;
                }
            }
            out.push('#');
            i = j;
            continue;
        }
        if boundary && let Some(n) = clock(i) {
            out.push('#');
            i += n;
            continue;
        }
        // A random id (a request id, an operation id, a uuid): hex of 8 or
        // more with both digits and letters.
        // (A run is scanned once: when it isn't an id it's copied whole, so
        // output like "a-a-a-…" stays linear.)
        if boundary && b[i].is_ascii_hexdigit() {
            // Ids are short; looking at most 80 bytes ahead keeps this linear.
            let n = b[i..].iter().take(80).take_while(|c| c.is_ascii_hexdigit() || **c == b'-').count();
            let id = &b[i..i + n];
            let hex = id.iter().filter(|c| c.is_ascii_hexdigit()).count();
            let ends = b.get(i + n).is_none_or(|c| !c.is_ascii_alphanumeric());
            if ends
                && n < 80
                && hex >= 8
                && id.iter().any(u8::is_ascii_digit)
                && id.iter().any(|c| c.is_ascii_alphabetic())
            {
                out.push('#');
                i += n;
                continue;
            }
            // Not an id: copy the run up to its last digit-free stretch, so a
            // date or clock time starting inside it is still seen.
            let stop = (1..n).find(|&k| b[i + k - 1] == b'-' && b[i + k].is_ascii_digit()).unwrap_or(n);
            out.push_str(&s[i..i + stop]);
            i += stop;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
}

/// Blanks durations.
fn without_units(s: &str) -> String {
    const UNITS: [&str; 7] = ["seconds", "secs", "sec", "min", "ms", "s", "m"];
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        let starts = b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'.');
        if starts {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            let k = if j < b.len() && b[j] == b' ' { j + 1 } else { j };
            let unit = UNITS.iter().find(|u| {
                let end = k + u.len();
                b.get(k..end) == Some(u.as_bytes()) && b.get(end).is_none_or(|c| !c.is_ascii_alphanumeric())
            });
            if let Some(u) = unit {
                out.push('#');
                i = k + u.len();
                continue;
            }
            out.push_str(&s[i..j]);
            i = j;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bash(cmd: &str) -> Value {
        json!({ "command": cmd, "description": "run it" })
    }

    fn out(stdout: &str) -> Value {
        json!({ "stdout": stdout, "stderr": "", "interrupted": false })
    }

    #[test]
    fn the_same_failure_three_times_whatever_came_between() {
        let mut l = Loops::default();
        let fail = out("FAIL src/sum.test.ts > adds\nexpected 3, got 4\nDuration 2.31s");
        assert_eq!(l.observe("Bash", &bash("cd app && npm test"), Some(&fail), true, 0.0), None);
        l.observe(
            "Edit",
            &json!({"file_path": "/a/sum.ts", "old_string": "a", "new_string": "b"}),
            None,
            false,
            10_000.0,
        );
        let fail2 = out("FAIL src/sum.test.ts > adds\nexpected 3, got 4\nDuration 1.9s");
        assert_eq!(l.observe("Bash", &bash("cd app && npm test"), Some(&fail2), true, 40_000.0), None);
        l.observe(
            "Edit",
            &json!({"file_path": "/a/sum.ts", "old_string": "c", "new_string": "d"}),
            None,
            false,
            50_000.0,
        );
        assert_eq!(
            l.observe("Bash", &bash("cd app && npm test"), Some(&fail), true, 80_000.0),
            Some("npm test failed the same way 3 times".into())
        );
        // Told once.
        assert_eq!(l.observe("Bash", &bash("cd app && npm test"), Some(&fail), true, 90_000.0), None);
    }

    #[test]
    fn progress_between_failures_is_not_a_loop() {
        let mut l = Loops::default();
        for (i, n) in [5, 3, 1].iter().enumerate() {
            let r = out(&format!("{n} failed"));
            assert_eq!(l.observe("Bash", &bash("pytest"), Some(&r), true, i as f64 * 30_000.0), None);
        }
    }

    #[test]
    fn a_cycle_of_identical_calls() {
        let mut l = Loops::default();
        let read = json!({"file_path": "/repo/src/lib.rs"});
        let content = json!({"type": "text", "file": {"content": "fn main() {}"}});
        let build = out("error[E0308]: mismatched types");
        let mut said = None;
        for i in 0..3 {
            let t = i as f64 * 20_000.0;
            said = said.or(l.observe("Read", &read, Some(&content), false, t));
            said = said.or(l.observe("Bash", &bash("cargo check"), Some(&build), false, t + 5_000.0));
        }
        assert_eq!(said, Some("repeated lib.rs 3 times, same result each time".into()));
    }

    #[test]
    fn a_repeat_with_new_work_between_is_not_a_cycle() {
        let mut l = Loops::default();
        let status = out("nothing to commit");
        for i in 0..4 {
            let t = i as f64 * 30_000.0;
            assert_eq!(l.observe("Bash", &bash("git status"), Some(&status), false, t), None);
            l.observe("Bash", &bash(&format!("git log -{i}")), Some(&out(&format!("log {i}"))), false, t + 1.0);
        }
    }

    #[test]
    fn an_edit_made_undone_and_made_again() {
        let mut l = Loops::default();
        let e = |o: &str, n: &str| json!({"file_path": "/a/config.ts", "old_string": o, "new_string": n});
        assert_eq!(l.observe("Edit", &e("port: 3000", "port: 8080"), None, false, 0.0), None);
        assert_eq!(l.observe("Edit", &e("port: 8080", "port: 3000"), None, false, 9_000.0), None);
        assert_eq!(
            l.observe("Edit", &e("port: 3000", "port: 8080"), None, false, 18_000.0),
            Some("made and undid the same edit in config.ts 3 times".into())
        );
    }

    #[test]
    fn waiting_old_calls_and_a_new_turn_dont_count() {
        let mut l = Loops::default();
        let r = out("in_progress");
        for i in 0..5 {
            assert_eq!(l.observe("Bash", &bash("sleep 30 && gh run view 1"), Some(&r), false, i as f64), None);
        }
        let fail = out("boom");
        l.observe("Bash", &bash("make"), Some(&fail), true, 0.0);
        l.observe("Bash", &bash("make"), Some(&fail), true, 1.0);
        assert_eq!(l.observe("Bash", &bash("make"), Some(&fail), true, WINDOW_MS + 2.0), None);
        l.reset();
        assert_eq!(l.observe("Bash", &bash("make"), Some(&fail), true, WINDOW_MS + 3.0), None);
    }

    #[test]
    fn command_heads_leave_arguments_out() {
        assert_eq!(command_head("cd /x && FOO=1 npm test -- --run"), "npm test");
        assert_eq!(command_head("/usr/bin/curl -H 'Authorization: x' https://a"), "curl");
        assert_eq!(command_head("cargo build --release"), "cargo build");
        assert_eq!(command_head("rm -rf node_modules && npm install --force"), "npm install");
        assert_eq!(command_head("npm test 2>&1 | tail -20"), "npm test");
        assert_eq!(command_head("for r in a b; do gh api repos/$r; done"), "gh api");
        assert_eq!(command_head("cat > x.ts <<'EOF'\nexport const a = 1;\nEOF"), "cat");
        assert_eq!(command_head("python3 /tmp/secret_script.py"), "python3");
        assert_eq!(command_head("git commit -m \"fix; sk_live_abc123\""), "git commit");
        assert_eq!(command_head("TOKEN=\"abc def\" npm test"), "npm test");
        assert_eq!(command_head("echo hunter2"), "echo");
        assert_eq!(command_head("mysql s3cr3t"), "mysql");
        assert_eq!(command_head("`whoami` x"), "a command");
        assert_eq!(command_head("--tok=abc cmd"), "a command");
        assert_eq!(command_head("bash -lc \"cd /x && cargo test --all\""), "cargo test");
    }

    #[test]
    fn searching_in_vain_is_told_once_and_content_matches_count() {
        let mut l = Loops::default();
        let none = json!({"mode": "files_with_matches", "filenames": [], "numFiles": 0});
        let said: Vec<_> = (0..9)
            .filter_map(|i| l.observe("Grep", &json!({"pattern": format!("p{i}")}), Some(&none), false, i as f64))
            .collect();
        assert_eq!(said, vec!["searched 6 times in a row and found nothing".to_string()]);
        let mut l = Loops::default();
        let lines = json!({"mode": "content", "numFiles": 0, "content": "a.rs:1:foo", "numLines": 1});
        for i in 0..8 {
            assert_eq!(l.observe("Grep", &json!({"pattern": format!("p{i}")}), Some(&lines), false, i as f64), None);
        }
    }

    /// The cases the npm package's detector runs too (tests/loops.test.ts):
    /// both must say the same thing.
    #[test]
    fn shared_cases() {
        let all: Value = serde_json::from_str(include_str!("../../../fixtures/loops/cases.json")).unwrap();
        let cases = all["cases"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let mut l = Loops::default();
            for call in c["calls"].as_array().unwrap() {
                if call["reset"] == json!(true) {
                    l.reset();
                    continue;
                }
                let said = l.observe(
                    call["tool"].as_str().unwrap(),
                    &call["input"],
                    call.get("result"),
                    call["error"] == json!(true),
                    call["time"].as_f64().unwrap(),
                );
                assert_eq!(said.as_deref(), call["said"].as_str(), "case {}", c["name"]);
            }
        }
    }

    #[test]
    fn long_runs_stay_fast() {
        let start = std::time::Instant::now();
        without_durations(&"a-".repeat(30_000));
        without_durations(&"0a".repeat(30_000));
        without_durations(&"a-1-".repeat(15_000));
        without_durations(&"1-".repeat(30_000));
        // Linear takes well under a second even in a debug build; a quadratic
        // scan of these would take minutes. The slack is for a busy machine
        // (tests run in parallel).
        assert!(start.elapsed().as_secs_f64() < 5.0);
    }

    #[test]
    fn durations_are_blanked_and_counts_kept() {
        assert_eq!(without_durations("3 failed in 2.31s (120 ms)"), "3 failed in # (#)");
        assert_eq!(without_durations("v1.2s3 and 10 items, 5min"), "v1.2s3 and 10 items, #");
        assert_eq!(
            without_durations("log: _logs/2026-12-06T10_17_37_564Z-debug-0.log at 10:17:37"),
            "log: _logs/#-debug-0.log at #"
        );
        assert_eq!(without_durations("[request-id req_3bb81e3c29b6] op 1721a278f64f7fd6"), "[request-id req_#] op #");
        assert_eq!(
            without_durations("id 3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b, 12345678 rows, deadbeefcafe"),
            "id #, 12345678 rows, deadbeefcafe"
        );
    }
}
