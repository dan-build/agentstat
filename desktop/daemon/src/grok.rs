//! Grok Build's hooks (its terminal agent), in Claude Code's shape for the
//! shared mapper.
//!
//! Grok Build's hook events have Claude Code's names (SessionStart,
//! UserPromptSubmit, PreToolUse, PostToolUse, PostToolUseFailure, Stop,
//! StopFailure, Notification, SubagentStart, SubagentStop, SessionEnd), but
//! its documented input is camelCase: `hookEventName`, `sessionId`, `cwd`,
//! `workspaceRoot`, `toolName`, `toolInput`. The rest (tool output, errors,
//! ids, notification kinds) isn't documented, so each field is read under
//! either spelling and the likely names. Every hook also gets
//! `GROK_SESSION_ID` and `GROK_HOOK_EVENT` in its environment; our hook
//! command sends them as headers, and they stand in when the body lacks them.
//!
//! Grok Build also runs hooks from Claude Code's `.claude/settings.json`.
//! AgentStat's Claude Code hooks live in its plugin, not there; and a
//! camelCase body that reaches the Claude endpoint anyway is ignored (no
//! `session_id`). Whether Grok sends snake_case to those hooks is unknown.

use serde_json::{Map, Value, json};

/// Where the hook command's headers are put into the body (not Grok's own fields).
pub const SESSION_FALLBACK: &str = "agentstat_grok_session";
pub const EVENT_FALLBACK: &str = "agentstat_grok_event";

/// The first of `keys` present and not null.
fn pick<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().filter_map(|k| v.get(*k)).find(|x| !x.is_null())
}

fn pick_str<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().filter_map(|k| v.get(*k).and_then(Value::as_str)).find(|s| !s.is_empty())
}

/// Tool inputs with camelCase keys get the snake_case ones the loop
/// detector reads (`filePath` → `file_path`, …); everything else is kept.
fn input(v: &Value) -> Value {
    let Some(o) = v.as_object() else { return v.clone() };
    let mut out = o.clone();
    for (camel, snake) in [("filePath", "file_path"), ("oldString", "old_string"), ("newString", "new_string")] {
        if !out.contains_key(snake)
            && let Some(x) = o.get(camel)
        {
            out.insert(snake.into(), x.clone());
        }
    }
    Value::Object(out)
}

/// Claude Code's notification kinds, from whatever Grok calls them.
fn notification_type(t: &str) -> &str {
    let l = t.to_ascii_lowercase();
    let done = ["denied", "granted", "approved", "rejected", "received", "answered"].iter().any(|w| l.contains(w));
    if done {
        "other"
    } else if l.contains("permission") || l.contains("approval") {
        "permission_prompt"
    } else if l.contains("idle") {
        "idle_prompt"
    } else if l.contains("elicitation") || l.contains("question") {
        "elicitation_dialog"
    } else {
        "other"
    }
}

/// Claude Code-shaped hook inputs for one Grok Build hook call.
pub fn translate(v: &Value) -> Vec<Value> {
    let Some(session) = pick_str(v, &["sessionId", "session_id", SESSION_FALLBACK]) else { return vec![] };
    let event = pick_str(v, &["hookEventName", "hook_event_name", EVENT_FALLBACK]).unwrap_or_default();
    let known = [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "PostToolUseFailure",
        "PermissionDenied",
        "Stop",
        "StopFailure",
        "Notification",
        "SubagentStart",
        "SubagentStop",
        "SessionEnd",
    ];
    if !known.contains(&event) {
        return vec![];
    }
    let mut p = Map::new();
    p.insert("session_id".into(), json!(session));
    p.insert("hook_event_name".into(), json!(event));
    if let Some(cwd) = pick_str(v, &["cwd", "workspaceRoot", "workspace_root"]) {
        p.insert("cwd".into(), json!(cwd));
    }
    let mut copy = |to: &str, from: &[&str]| {
        if let Some(x) = pick(v, from) {
            p.insert(to.into(), x.clone());
        }
    };
    copy("tool_name", &["toolName", "tool_name"]);
    copy("tool_use_id", &["toolUseId", "tool_use_id", "toolCallId", "tool_call_id"]);
    copy("agent_id", &["agentId", "agent_id", "subagentId", "subagent_id"]);
    copy("agent_type", &["agentType", "agent_type", "subagentType", "subagent_type"]);
    copy("is_interrupt", &["isInterrupt", "is_interrupt"]);
    copy("duration_ms", &["durationMs", "duration_ms"]);
    // For loops: what came back (never forwarded).
    copy("tool_response", &["toolResponse", "tool_response", "toolOutput", "tool_output", "toolResult", "tool_result"]);
    copy("error", &["error", "errorMessage", "error_message"]);
    if let Some(x) = pick(v, &["toolInput", "tool_input"]) {
        p.insert("tool_input".into(), input(x));
    }
    if let Some(t) = pick_str(v, &["notificationType", "notification_type"]) {
        p.insert("notification_type".into(), json!(notification_type(t)));
    }
    // An agent id that names the session itself (or "main") is the main
    // agent, not a subagent: keyed as one, its Stop would never end the turn.
    if p.get("agent_id").and_then(Value::as_str).is_some_and(|a| {
        a == session || matches!(a.to_ascii_lowercase().as_str(), "main" | "root" | "primary" | "default")
    }) {
        p.remove("agent_id");
        p.remove("agent_type");
    }
    // A subagent's own events are its agent's; without an id they'd end the
    // parent's turn, so they're dropped.
    if matches!(event, "SubagentStart" | "SubagentStop") && !p.contains_key("agent_id") {
        return vec![];
    }
    vec![Value::Object(p)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::{Mapper, Output, Reason, Tool};
    use agentstat_core::Event;

    /// A hook input with the documented fields (camelCase).
    fn hook(event: &str, extra: Value) -> Value {
        let mut v = json!({"hookEventName": event, "sessionId": "gk-1", "cwd": "/Users/me/code/shop",
            "workspaceRoot": "/Users/me/code/shop"});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    }

    fn events(out: &[Output]) -> Vec<Event> {
        out.iter()
            .filter_map(|o| match o {
                Output::Event { event, .. } => Some(event.clone()),
                _ => None,
            })
            .collect()
    }

    fn attention(out: &[Output]) -> Option<(Reason, String)> {
        out.iter().find_map(|o| match o {
            Output::Attention { reason, message, .. } => Some((*reason, message.clone())),
            _ => None,
        })
    }

    #[test]
    fn a_turn_with_a_tool_call() {
        let mut m = Mapper::new(Tool::Grok);
        let out = m.map_hook(&hook("SessionStart", json!({})), 0.0);
        assert!(
            out.iter().any(|o| matches!(o, Output::New { id, name } if id == "grok:gk-1" && name == "shop")),
            "{out:?}"
        );
        let out = m.map_hook(&hook("UserPromptSubmit", json!({"prompt": "never read"})), 1.0);
        assert!(matches!(events(&out)[..], [Event::Start { .. }]));
        let out = m.map_hook(&hook("PreToolUse", json!({"toolName": "Bash", "toolInput": {"command": "ls"}})), 2.0);
        assert!(matches!(&events(&out)[..], [Event::ToolStart { name: Some(n), .. }] if n == "Bash"));
        let out = m.map_hook(&hook("PostToolUse", json!({"toolName": "Bash", "toolInput": {"command": "ls"}})), 3.0);
        assert!(matches!(&events(&out)[..], [Event::ToolEnd { name: Some(n), error: Some(false), .. }] if n == "Bash"));
        let out = m.map_hook(&hook("Stop", json!({})), 4.0);
        assert!(matches!(events(&out)[..], [Event::Finish { .. }]));
        // No prompt text anywhere in what goes out.
        assert!(!format!("{out:?}").contains("never read"));
    }

    #[test]
    fn a_failed_tool_is_an_error() {
        let mut m = Mapper::new(Tool::Grok);
        m.map_hook(&hook("UserPromptSubmit", json!({})), 0.0);
        m.map_hook(&hook("PreToolUse", json!({"toolName": "Read"})), 1.0);
        let out = m.map_hook(&hook("PostToolUseFailure", json!({"toolName": "Read", "error": "no such file"})), 2.0);
        assert!(matches!(&events(&out)[..], [Event::ToolEnd { error: Some(true), .. }]));
    }

    #[test]
    fn the_same_shell_failure_three_times_is_a_loop() {
        let mut m = Mapper::new(Tool::Grok);
        m.map_hook(&hook("UserPromptSubmit", json!({})), 0.0);
        let fail = |t: f64, m: &mut Mapper| {
            m.map_hook(&hook("PreToolUse", json!({"toolName": "Bash", "toolInput": {"command": "npm test"}})), t);
            m.map_hook(
                &hook(
                    "PostToolUseFailure",
                    json!({"toolName": "Bash", "toolInput": {"command": "npm test"},
                        "error": "FAIL src/cart.test.ts: applies 10% off, expected 90, got 100"}),
                ),
                t + 1.0,
            )
        };
        assert_eq!(attention(&fail(1_000.0, &mut m)), None);
        assert_eq!(attention(&fail(20_000.0, &mut m)), None);
        assert_eq!(
            attention(&fail(40_000.0, &mut m)),
            Some((Reason::Looping, "npm test failed the same way 3 times".into()))
        );
    }

    #[test]
    fn an_edit_made_and_undone_with_camel_case_input_is_a_loop() {
        let mut m = Mapper::new(Tool::Grok);
        m.map_hook(&hook("UserPromptSubmit", json!({})), 0.0);
        let mut said = None;
        for i in 0..3 {
            for (old, new) in [("port: 3000", "port: 8080"), ("port: 8080", "port: 3000")] {
                let input = json!({"filePath": "/Users/me/code/shop/app.yml", "oldString": old, "newString": new});
                let out = m.map_hook(
                    &hook("PostToolUse", json!({"toolName": "Edit", "toolInput": input, "toolResponse": "ok"})),
                    (i * 10_000) as f64,
                );
                said = said.or(attention(&out));
            }
        }
        assert_eq!(said, Some((Reason::Looping, "made and undid the same edit in app.yml 3 times".into())));
    }

    #[test]
    fn a_permission_notification_needs_you() {
        let mut m = Mapper::new(Tool::Grok);
        m.map_hook(&hook("UserPromptSubmit", json!({})), 0.0);
        m.map_hook(&hook("PreToolUse", json!({"toolName": "Bash"})), 1.0);
        let out = m.map_hook(&hook("Notification", json!({"notificationType": "permission_request"})), 2.0);
        assert_eq!(attention(&out), Some((Reason::NeedsYou, "needs your permission for Bash".into())));
        // Other notifications say nothing, permission ones that are settled included.
        for t in ["info", "permission_denied", "permission_granted", "user_input_received"] {
            let out = m.map_hook(&hook("Notification", json!({"notificationType": t})), 3.0);
            assert_eq!(attention(&out), None, "{t}");
        }
    }

    #[test]
    fn a_turn_that_ends_in_an_api_error_failed() {
        let mut m = Mapper::new(Tool::Grok);
        m.map_hook(&hook("UserPromptSubmit", json!({})), 0.0);
        let out = m.map_hook(&hook("StopFailure", json!({})), 1.0);
        assert_eq!(attention(&out), Some((Reason::Failed, "turn ended with an error".into())));
    }

    #[test]
    fn a_main_agent_id_is_not_a_subagent() {
        let mut m = Mapper::new(Tool::Grok);
        for id in ["main", "gk-1"] {
            m.map_hook(&hook("UserPromptSubmit", json!({"agentId": id})), 0.0);
            let out = m.map_hook(&hook("Stop", json!({"agentId": id})), 1.0);
            assert!(out.iter().all(|o| !matches!(o, Output::Event { id, .. } if id != "grok:gk-1")), "{out:?}");
            assert!(events(&out).iter().any(|e| matches!(e, Event::Finish { .. })), "{id}");
        }
        // A real subagent is its own agent.
        let out = m.map_hook(&hook("SubagentStart", json!({"agentId": "sub-1", "agentType": "explore"})), 2.0);
        assert!(out.iter().any(|o| matches!(o, Output::Event { id, .. } if id == "grok:gk-1/sub-1")), "{out:?}");
    }

    #[test]
    fn snake_case_bodies_work_too() {
        let v = json!({"hook_event_name": "PostToolUseFailure", "session_id": "s", "cwd": "/a/b",
            "tool_name": "Bash", "tool_input": {"command": "make"}, "error_message": "boom", "is_interrupt": true});
        let p = &translate(&v)[0];
        assert_eq!(p["session_id"], "s");
        assert_eq!(p["error"], "boom");
        assert_eq!(p["is_interrupt"], true);
        assert_eq!(p["tool_input"]["command"], "make");
    }

    #[test]
    fn the_environment_stands_in_for_a_missing_session_or_event() {
        let v = json!({"cwd": "/a/shop", SESSION_FALLBACK: "env-1", EVENT_FALLBACK: "Stop"});
        let p = &translate(&v)[0];
        assert_eq!(p["session_id"], "env-1");
        assert_eq!(p["hook_event_name"], "Stop");
        // The body wins when it has them.
        let v = json!({"sessionId": "body", "hookEventName": "Stop", SESSION_FALLBACK: "env"});
        assert_eq!(translate(&v)[0]["session_id"], "body");
    }

    #[test]
    fn unknown_events_and_sessionless_calls_are_dropped() {
        assert!(translate(&json!({"hookEventName": "Stop"})).is_empty());
        assert!(translate(&hook("PreCompact", json!({}))).is_empty());
        assert!(translate(&hook("SubagentStop", json!({}))).is_empty());
        assert_eq!(translate(&hook("SubagentStop", json!({"agentId": "a1"})))[0]["agent_id"], "a1");
    }

    #[test]
    fn a_grok_body_posted_to_the_claude_hook_is_ignored() {
        // Grok Build runs hooks from .claude/settings.json too.
        let mut claude = Mapper::new(Tool::Claude);
        assert!(claude.map_hook(&hook("UserPromptSubmit", json!({})), 0.0).is_empty());
    }
}
