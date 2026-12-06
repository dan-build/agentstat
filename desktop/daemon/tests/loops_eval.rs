//! The loop detector against labelled scenarios, each set written by a
//! separate session that never saw the detector: tests/loops (scored once,
//! then used for tuning) and tests/loops2 (written after the tuning, scored
//! once, kept as the honest number).
//!
//! `cargo test --test loops_eval -- --nocapture` prints each scenario's result.
//! A loop counts as caught when the alert comes by its `alert_by` call; a
//! healthy scenario fails on any alert.

use agentstat_daemon::loops::Loops;
use serde_json::Value;

#[test]
fn first_set() {
    score("loops", 12, 0);
}

#[test]
fn second_set() {
    // Scored once before the random-id fix: 10 of 15, 2 false alarms.
    score("loops2", 12, 2);
}

#[test]
fn third_set() {
    // Written after all tuning, scored once: the honest number.
    score("loops3", 12, 0);
}

/// Fails if the detector does worse than it did when the set was recorded.
fn score(set: &str, min_caught: u32, max_false_alarms: u32) {
    let dir = format!("{}/tests/{set}", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let (mut caught, mut loops, mut false_alarms, mut healthy) = (0, 0, 0, 0);
    for f in files {
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let mut l = Loops::default();
        let mut first = None;
        for (i, c) in s["calls"].as_array().unwrap().iter().enumerate() {
            let said = l.observe(
                c["tool"].as_str().unwrap(),
                &c["input"],
                Some(&c["result"]),
                c["error"].as_bool().unwrap_or(false),
                c["t"].as_f64().unwrap() * 1000.0,
            );
            if first.is_none()
                && let Some(m) = said
            {
                first = Some((i, m));
            }
        }
        let id = s["id"].as_str().unwrap();
        let ok = if s["loop"].as_bool().unwrap() {
            loops += 1;
            let by = s["alert_by"].as_u64().unwrap() as usize;
            let hit = first.as_ref().is_some_and(|(i, _)| *i <= by);
            caught += hit as u32;
            hit
        } else {
            healthy += 1;
            false_alarms += first.is_some() as u32;
            first.is_none()
        };
        println!("{} {id}: {:?}", if ok { "ok  " } else { "MISS" }, first);
    }
    println!("{set}: caught {caught}/{loops} loops, {false_alarms} false alarms in {healthy} healthy scenarios");
    assert!(caught >= min_caught, "{set}: fewer loops caught than before");
    assert!(false_alarms <= max_false_alarms, "{set}: more false alarms than before");
}
