//! `agentstat connect grok` / `disconnect grok`: Grok Build's hooks (turns,
//! tools, permission prompts), pointed at the local service.
//!
//! Grok Build reads every `*.json` in `~/.grok/hooks/`, so ours are a file of
//! their own, `~/.grok/hooks/agentstat.json`: nothing of the person's is
//! edited, and disconnect deletes that one file. Each hook posts its input
//! with Grok's session id and event from the environment (in case the body
//! lacks them), prints nothing and exits 0, which Grok treats as no opinion.
//! Grok Build has no token telemetry AgentStat can read: turns, tools and
//! alerts only.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Confirm, Out, apply_service, confirm, home, service_step, tilde, which, write_atomic};

/// The events AgentStat listens to.
pub const EVENTS: [&str; 12] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionDenied",
    "Notification",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
];

/// How AgentStat's hook file is recognized (any port): its commands post here.
const MARKER: &str = "/v1/hooks/grok";

pub fn grok_dir(home: &Path) -> PathBuf {
    home.join(".grok")
}

pub fn hook_file(home: &Path) -> PathBuf {
    grok_dir(home).join("hooks").join("agentstat.json")
}

fn installed(home: &Path) -> bool {
    grok_dir(home).is_dir()
        || which("grok", &[home.join(".local/bin"), home.join(".grok/bin"), PathBuf::from("/opt/homebrew/bin")])
            .is_some()
}

pub fn hook_command(port: u16) -> String {
    format!(
        "curl -s -m 1 -o /dev/null -H \"Content-Type: application/json\" -H \"X-AgentStat-App: ${{__CFBundleIdentifier:-}}\" -H \"X-AgentStat-Grok-Session: ${{GROK_SESSION_ID:-}}\" -H \"X-AgentStat-Grok-Event: ${{GROK_HOOK_EVENT:-}}\" --data-binary @- \"http://127.0.0.1:{port}{MARKER}\" >/dev/null 2>&1 || true"
    )
}

/// The whole of `~/.grok/hooks/agentstat.json`.
pub fn hooks(port: u16) -> Value {
    // No matcher: in Claude Code's format that matches every tool (and "*"
    // may not be a valid pattern to Grok).
    let hook = json!({"type": "command", "command": hook_command(port), "timeout": 2});
    let mut map = serde_json::Map::new();
    for e in EVENTS {
        map.insert(e.into(), json!([{"hooks": [hook.clone()]}]));
    }
    json!({"hooks": map})
}

pub fn text(port: u16) -> String {
    let mut t = serde_json::to_string_pretty(&hooks(port)).expect("plain JSON");
    t.push('\n');
    t
}

/// Where the hook file stands.
#[derive(Debug, PartialEq)]
pub enum State {
    Missing,
    Present,
    /// Ours, from another port or an older version: rewritten.
    Stale,
    /// A file of that name that isn't ours: left alone.
    Foreign,
}

/// Whether a file's text is one AgentStat wrote (any port).
fn ours(text: &str) -> bool {
    text.contains(MARKER)
}

pub fn state(existing: Option<&str>, port: u16) -> State {
    match existing {
        None => State::Missing,
        Some(t) if serde_json::from_str::<Value>(t).ok() == Some(hooks(port)) => State::Present,
        Some(t) if ours(t) => State::Stale,
        Some(_) => State::Foreign,
    }
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read {}: {e}", tilde(path))),
    }
}

pub fn connect(out: &Out, port: u16, c: Confirm) -> Result<bool, String> {
    let home = home()?;
    if !installed(&home) {
        return Err(
            "Grok Build isn't installed here (no `grok` command, no ~/.grok). Install it, then run this again.".into(),
        );
    }
    let path = hook_file(&home);
    let st = state(read(&path)?.as_deref(), port);
    if st == State::Foreign {
        return Err(format!("{} exists and isn't AgentStat's; move it, then run this again", tilde(&path)));
    }
    let service = service_step(port)?;

    println!("Connect Grok Build to AgentStat (everything stays on 127.0.0.1):\n");
    let mut n = 0;
    let mut step = |title: &str| {
        n += 1;
        println!("  {n}. {title}");
    };
    match &service {
        Some((p, _)) => {
            step("Start the AgentStat service at login");
            println!("     {}", out.dim(&format!("write {} and load it with launchctl", tilde(p))));
        }
        None => out.ok("The service starts at login"),
    }
    if st == State::Present {
        out.ok("AgentStat's Grok Build hooks are in place");
    } else {
        step("Add hooks: live turns, tools and permission prompts (Grok Build reports no tokens)");
        println!("     {}", out.dim(&format!("write {} (a file of its own):", tilde(&path))));
        println!("     {}", out.dim(&format!("  {} → {}", EVENTS.join(", "), hook_command(port))));
    }
    if service.is_none() && st == State::Present {
        println!("\nAll set. Check any time with: agentstat doctor");
        return Ok(true);
    }
    println!("  {}", out.dim("undo: agentstat disconnect grok · agentstat service uninstall"));
    if !confirm(c) {
        return Ok(c.dry_run);
    }
    println!();
    if let Some((p, plist)) = &service {
        apply_service(p, plist)?;
        out.ok("The service starts at login");
    }
    if st != State::Present {
        write_atomic(&path, &text(port))?;
        out.ok("AgentStat's hooks are added");
    }
    println!("\nDone. New Grok Build sessions report to AgentStat; check with: agentstat doctor");
    Ok(true)
}

pub fn disconnect(out: &Out, c: Confirm) -> Result<bool, String> {
    let home = home()?;
    let path = hook_file(&home);
    match read(&path)? {
        Some(t) if ours(&t) => {}
        Some(_) => {
            out.ok(&format!("{} isn't AgentStat's, so it's left alone; nothing to undo.", tilde(&path)));
            return Ok(true);
        }
        None => {
            out.ok("Grok Build isn't connected; nothing to undo.");
            return Ok(true);
        }
    }
    println!("Disconnect Grok Build from AgentStat:\n");
    println!("  delete   {}", tilde(&path));
    println!("  {}", out.dim("the service keeps running; to stop it at login: agentstat service uninstall"));
    if !confirm(c) {
        return Ok(c.dry_run);
    }
    println!();
    std::fs::remove_file(&path).map_err(|e| format!("couldn't delete {}: {e}", tilde(&path)))?;
    out.ok("Grok Build no longer reports to AgentStat");
    Ok(true)
}

/// `agentstat doctor`'s Grok Build checks.
pub fn doctor(out: &Out, home: &Path, port: u16) {
    if !installed(home) {
        out.note("Grok Build not found (skipping its checks)");
        return;
    }
    let path = hook_file(home);
    match read(&path).map(|t| state(t.as_deref(), port)) {
        Err(e) => out.warn(&e),
        Ok(State::Present) => out.ok("AgentStat's Grok Build hooks are in place"),
        Ok(State::Missing) => {
            out.warn("AgentStat's Grok Build hooks aren't set up: no live turns or tools (agentstat connect grok)")
        }
        Ok(State::Stale) => out.warn("AgentStat's Grok Build hooks are out of date: agentstat connect grok"),
        Ok(State::Foreign) => out.warn(&format!("{} isn't AgentStat's: no live turns or tools", tilde(&path))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_has_every_event_in_claude_code_s_format() {
        let h = hooks(4318);
        for e in EVENTS {
            let group = &h["hooks"][e][0];
            let hook = &group["hooks"][0];
            assert_eq!(hook["type"], "command");
            assert_eq!(hook["timeout"], 2, "seconds, so a stopped service never holds Grok up");
            assert!(hook["command"].as_str().unwrap().contains("127.0.0.1:4318/v1/hooks/grok"));
            assert!(group.get("matcher").is_none(), "{e}: every tool");
        }
        assert_eq!(h["hooks"].as_object().unwrap().len(), EVENTS.len());
    }

    #[test]
    fn the_command_sends_grok_s_session_and_event_and_never_fails() {
        let c = hook_command(4318);
        assert!(c.contains("${GROK_SESSION_ID:-}") && c.contains("${GROK_HOOK_EVENT:-}"));
        assert!(c.ends_with("|| true") && c.contains("-m 1"));
    }

    #[test]
    fn the_state_of_the_file() {
        assert_eq!(state(None, 4318), State::Missing);
        assert_eq!(state(Some(&text(4318)), 4318), State::Present);
        assert_eq!(state(Some(&text(4422)), 4318), State::Stale);
        assert_eq!(state(Some(r#"{"hooks": {"Stop": []}}"#), 4318), State::Foreign);
        assert_eq!(state(Some("not json"), 4318), State::Foreign);
    }

    #[test]
    fn the_command_posts_a_hook_input_with_its_headers() {
        // Run the real command against a stand-in server, the way Grok would:
        // JSON on stdin, Grok's variables in the environment.
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = s.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                let t = String::from_utf8_lossy(&buf);
                if t.contains("\r\n\r\n") && t.ends_with('}') {
                    break;
                }
            }
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
            String::from_utf8_lossy(&buf).to_string()
        });
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(hook_command(port))
            .env("GROK_SESSION_ID", "gk-9")
            .env("GROK_HOOK_EVENT", "Stop")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(br#"{"hookEventName":"Stop","sessionId":"gk-9"}"#).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty(), "prints nothing, so Grok reads no decision");
        let req = got.join().unwrap().to_ascii_lowercase();
        assert!(req.starts_with("post /v1/hooks/grok "), "{req}");
        assert!(req.contains("x-agentstat-grok-session: gk-9"));
        assert!(req.contains("x-agentstat-grok-event: stop"));
        assert!(req.contains(r#"{"hookeventname":"stop","sessionid":"gk-9"}"#));
    }

    #[test]
    fn a_stopped_service_still_exits_0_quickly() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let started = std::time::Instant::now();
        let status = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("echo '{{}}' | {}", hook_command(port)))
            .status()
            .unwrap();
        assert!(status.success());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
