//! A coding agent that loops (tool, model call, tool, …) with its output
//! suddenly four times higher is a runaway, even though it spends most of its
//! time in tools and thinking between calls.

use agentstat_core::{
    AnomalyConfig, Event, StoreEvent,
    anomaly::AnomalyKind,
    store::{Store, StoreOptions},
};

/// One cycle as Claude Code reports it: a model call's output arrives as a
/// block covering the call (`since`), then a tool runs and returns, and the
/// agent thinks before the next call. Ticks every 500 ms throughout.
fn cycle(store: &mut Store, cfg: &AnomalyConfig, t0: f64, tokens: f64, out: &mut Vec<StoreEvent>) {
    let call_ms = 1_000.0;
    store.push("a", &Event::Start { time: Some(t0) }, t0);
    let done = t0 + call_ms;
    store.push("a", &Event::Tokens { count: Some(tokens), total: None, since: Some(t0), time: Some(done) }, done);
    out.extend(store.health_tick(done, true, cfg));
    store.push("a", &Event::ToolStart { name: Some("Edit".into()), time: Some(done + 100.0) }, done + 100.0);
    out.extend(store.health_tick(done + 500.0, true, cfg));
    store.push("a", &Event::ToolEnd { name: Some("Edit".into()), error: None, time: Some(done + 600.0) }, done + 600.0);
    out.extend(store.health_tick(done + 1_000.0, true, cfg));
}

fn runaways(events: &[StoreEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            StoreEvent::Anomaly { anomaly, .. } if anomaly.kind == AnomalyKind::Spike => {
                Some(format!("{:?}: {}", anomaly.severity, anomaly.message))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_looping_tool_heavy_agent_with_4x_output_is_a_runaway() {
    let cfg = AnomalyConfig::default();
    let mut store = Store::new(vec![], StoreOptions { window_seconds: None, max_history_points: 10_000 }, 0.0);
    store.ensure("a", 0.0, 0.0);
    let mut t = 1_000.0;
    let mut before = Vec::new();
    // Two minutes of normal work: ~45 tokens a call, a call every 2 s.
    for i in 0..60 {
        cycle(&mut store, &cfg, t, 40.0 + (i % 5) as f64 * 3.0, &mut before);
        t += 2_000.0;
    }
    assert!(runaways(&before).is_empty(), "no runaway while normal: {:?}", runaways(&before));
    // Then it loops on one file: the same rhythm, ~4x the output.
    let mut after = Vec::new();
    for i in 0..15 {
        cycle(&mut store, &cfg, t, 175.0 + (i % 4) as f64 * 10.0, &mut after);
        t += 2_000.0;
    }
    assert!(!runaways(&after).is_empty(), "the 4x loop should raise a runaway within 30 s");
}

/// The pattern Claude Code's telemetry gives: one block per model call, about
/// a second each, with the agent active in between; a Read every 4 s. Then it
/// loops on one file, an Edit every second and ~4x the output.
#[test]
fn output_reported_in_one_second_blocks_still_raises_a_runaway() {
    let cfg = AnomalyConfig::default();
    let mut store = Store::new(vec![], StoreOptions { window_seconds: None, max_history_points: 10_000 }, 0.0);
    store.ensure("a", 0.0, 0.0);
    store.push("a", &Event::Start { time: Some(0.0) }, 0.0);
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for s in 0..90u32 {
        let t = 1_000.0 + s as f64 * 1_000.0;
        let looping = s >= 60;
        let n = if looping { 170.0 + (s % 5) as f64 * 10.0 } else { 38.0 + (s % 5) as f64 * 3.0 };
        let out = if looping { &mut after } else { &mut before };
        store.push("a", &Event::Tokens { count: Some(n), total: None, since: Some(t - 1_000.0), time: Some(t) }, t);
        if looping {
            store.push("a", &Event::ToolStart { name: Some("Edit".into()), time: Some(t + 20.0) }, t + 20.0);
            store.push("a", &Event::ToolEnd { name: Some("Edit".into()), error: None, time: Some(t + 40.0) }, t + 40.0);
        } else if s % 4 == 0 {
            store.push("a", &Event::ToolStart { name: Some("Read".into()), time: Some(t + 20.0) }, t + 20.0);
        } else if s % 4 == 1 {
            store.push("a", &Event::ToolEnd { name: Some("Read".into()), error: None, time: Some(t + 20.0) }, t + 20.0);
        }
        out.extend(store.health_tick(t + 250.0, true, &cfg));
        out.extend(store.health_tick(t + 750.0, true, &cfg));
    }
    assert!(runaways(&before).is_empty(), "no runaway while normal: {:?}", runaways(&before));
    assert!(!runaways(&after).is_empty(), "the 4x loop should raise a runaway");
}
