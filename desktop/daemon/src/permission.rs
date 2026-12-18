//! Answer Claude Code's permission prompts from a notification (opt in:
//! `agentstat answer on`).
//!
//! The plugin's PermissionRequest hook posts here and waits. Claude Code shows
//! its own prompt in the terminal meanwhile, and the first answer wins: one
//! typed there releases the hook (the session's next event says so), and one
//! clicked on the notification is the hook's reply. The notification itself
//! is Claude Code's own "needs your permission" (about 6 s in, so a prompt
//! answered at the keyboard never pops one up), with Allow and Deny added and
//! the command shown.
//!
//! Rejecting the prompt in the terminal (or Esc) sends no event: Claude Code
//! kills the hook instead. Its request ends with it (the reply channel
//! closes), so a click on that notification afterwards changes nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::sync::oneshot;

/// How long a prompt can wait on a notification; then the hook gives up and
/// the terminal's prompt is all there is.
pub const WAIT_MS: u64 = 600_000;

/// Longest command shown on a notification.
const MAX_DETAIL: usize = 300;

struct Pending {
    request: String,
    tool: String,
    detail: String,
    tx: oneshot::Sender<Option<Value>>,
}

/// Prompts waiting on an answer: one per agent (an agent asks one thing at a time).
#[derive(Default)]
pub struct Permissions {
    by_agent: HashMap<String, Pending>,
}

impl Permissions {
    /// A prompt from `agent` for `tool`; replaces any earlier one (released
    /// without an answer). The receiver gets the hook's reply, or None.
    pub fn ask(&mut self, agent: &str, tool: &str, detail: String) -> (String, oneshot::Receiver<Option<Value>>) {
        let (tx, rx) = oneshot::channel();
        let request = random_id();
        let p = Pending { request: request.clone(), tool: tool.to_string(), detail, tx };
        if let Some(old) = self.by_agent.insert(agent.to_string(), p) {
            let _ = old.tx.send(None);
        }
        (request, rx)
    }

    /// Forget prompts whose hook is gone (killed by Claude Code when the
    /// prompt was rejected in the terminal, or timed out).
    fn sweep(&mut self) {
        self.by_agent.retain(|_, p| !p.tx.is_closed());
    }

    /// The person's answer to `request`; false if it's no longer waiting.
    pub fn answer(&mut self, request: &str, allow: bool) -> bool {
        self.sweep();
        let Some(agent) = self.by_agent.iter().find(|(_, p)| p.request == request).map(|(a, _)| a.clone()) else {
            return false;
        };
        let p = self.by_agent.remove(&agent).expect("found above");
        p.tx.send(Some(decision(allow))).is_ok()
    }

    /// The agent moved on (answered in the terminal, or its turn ended):
    /// release its hook without an answer. `tool` limits it to that tool's
    /// prompt (another call finishing says nothing about this one).
    pub fn release(&mut self, agent: &str, tool: Option<&str>) {
        if self.by_agent.get(agent).is_some_and(|p| tool.is_none_or(|t| t == p.tool))
            && let Some(p) = self.by_agent.remove(agent)
        {
            let _ = p.tx.send(None);
        }
    }

    /// Forget `request` if it's still the agent's (its hook gave up).
    pub fn expire(&mut self, agent: &str, request: &str) {
        if self.by_agent.get(agent).is_some_and(|p| p.request == request) {
            self.by_agent.remove(agent);
        }
    }

    /// The prompt an agent is waiting on: its id and what it would run.
    pub fn waiting(&mut self, agent: &str) -> Option<(&str, &str)> {
        self.sweep();
        self.by_agent.get(agent).map(|p| (p.request.as_str(), p.detail.as_str()))
    }
}

/// The hook's reply to Claude Code.
pub fn decision(allow: bool) -> Value {
    let d = if allow {
        json!({"behavior": "allow"})
    } else {
        json!({"behavior": "deny", "message": "The person denied this from an AgentStat notification."})
    };
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": d}})
}

/// What the prompt would allow, for the person to judge on the notification:
/// a command (with Claude's description of it), a file, else the tool.
pub fn detail(tool: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|x| !x.is_empty());
    let text = match (s("command"), s("file_path").or(s("path")).or(s("notebook_path")), s("url")) {
        (Some(c), _, _) => match s("description") {
            Some(d) => format!("{d}\n$ {c}"),
            None => format!("$ {c}"),
        },
        (None, Some(f), _) => format!("{tool} {f}"),
        (None, None, Some(u)) => format!("{tool} {u}"),
        _ => tool.to_string(),
    };
    let mut t: String = text.chars().take(MAX_DETAIL).collect();
    if t.len() < text.len() {
        t.push('…');
    }
    t
}

/// The file whose presence turns this on (per port, like the budget).
pub fn answer_file(port: u16) -> Option<PathBuf> {
    let name = if port == crate::DEFAULT_PORT { "answer".into() } else { format!("answer-{port}") };
    Some(crate::history::support_dir()?.join(name))
}

pub fn enabled(file: Option<&Path>) -> bool {
    file.is_some_and(Path::exists)
}

/// 128 random bits, hex: a request id nothing else can guess.
fn random_id() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // No /dev/urandom: still unique, if guessable (the endpoint is local only).
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        b.copy_from_slice(&t.to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_reaches_the_waiting_hook() {
        let mut p = Permissions::default();
        let (req, mut rx) = p.ask("claude:s1", "Bash", "$ touch x".into());
        assert_eq!(p.waiting("claude:s1"), Some((req.as_str(), "$ touch x")));
        assert!(!p.answer("not-it", true));
        assert!(p.answer(&req, true));
        assert_eq!(rx.try_recv().unwrap(), Some(decision(true)));
        assert_eq!(p.waiting("claude:s1"), None);
        assert!(!p.answer(&req, false), "answered once");
    }

    #[test]
    fn moving_on_releases_without_an_answer() {
        let mut p = Permissions::default();
        let (_, mut rx) = p.ask("claude:s1", "Bash", String::new());
        // Another tool finishing isn't this prompt's answer.
        p.release("claude:s1", Some("Read"));
        assert!(rx.try_recv().is_err());
        p.release("claude:s1", Some("Bash"));
        assert_eq!(rx.try_recv().unwrap(), None);
        // A new prompt from the same agent replaces the old one.
        let (_, mut first) = p.ask("claude:s1", "Bash", String::new());
        let (second, _still_waiting) = p.ask("claude:s1", "Edit", String::new());
        assert_eq!(first.try_recv().unwrap(), None);
        p.expire("claude:s1", "stale");
        assert_eq!(p.waiting("claude:s1").map(|w| w.0.to_string()), Some(second));
    }

    #[test]
    fn a_prompt_whose_hook_is_gone_can_t_be_answered() {
        // Rejected in the terminal: Claude Code kills the hook, the reply channel closes.
        let mut p = Permissions::default();
        let (req, rx) = p.ask("claude:s1", "Bash", String::new());
        drop(rx);
        assert_eq!(p.waiting("claude:s1"), None);
        let (req2, rx2) = p.ask("claude:s2", "Bash", String::new());
        drop(rx2);
        assert!(!p.answer(&req2, true));
        assert!(!p.answer(&req, true));
    }

    #[test]
    fn decisions_are_claude_code_s_shape() {
        assert_eq!(decision(true)["hookSpecificOutput"]["decision"]["behavior"], "allow");
        let deny = decision(false);
        assert_eq!(deny["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
    }

    #[test]
    fn the_detail_shows_what_would_run() {
        let bash = json!({"command": "rm -rf build", "description": "Remove the build folder"});
        assert_eq!(detail("Bash", &bash), "Remove the build folder\n$ rm -rf build");
        assert_eq!(detail("Write", &json!({"file_path": "/a/b.ts", "content": "x"})), "Write /a/b.ts");
        assert_eq!(detail("WebFetch", &json!({"url": "https://x.dev"})), "WebFetch https://x.dev");
        assert_eq!(detail("mcp__x__y", &json!({})), "mcp__x__y");
        let long = detail("Bash", &json!({"command": "x".repeat(1000)}));
        assert!(long.chars().count() <= MAX_DETAIL + 1 && long.ends_with('…'));
    }

    #[test]
    fn request_ids_are_random_and_long() {
        let (a, b) = (random_id(), random_id());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
