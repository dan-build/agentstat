//! The weekly card: a square image of what your agents did this week, to
//! share. Drawn as SVG and turned into a PNG by Quick Look (`qlmanage`), which
//! every Mac has: nothing to install, and the system font.
//!
//! What's on it is chosen to be safe to post: totals, agents and alerts.
//! Project names and cost only with `--projects` / `--cost`.

use std::fmt::Write as _;
use std::path::Path;

use agentstat_core::history::Week;

pub const SIZE: u32 = 1080;

/// What else to put on the card.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub projects: bool,
    pub cost: bool,
}

const BG: &str = "#fafaf9";
const INK: &str = "#18181b";
const SECONDARY: &str = "#52525b";
const TERTIARY: &str = "#66666e";
const RULE: &str = "#e7e7e4";
const FONT: &str = "-apple-system, 'SF Pro Display', 'Helvetica Neue', Helvetica, Arial, sans-serif";

/// Each agent's color (the app's palette).
fn color(agent: &str) -> &'static str {
    match agent {
        "Claude Code" => "#d9480f",
        "Codex" => "#0f8a5f",
        "Cursor" => "#3f3f46",
        "Gemini CLI" => "#2563eb",
        "Grok Build" => "#7048e8",
        _ => "#a16207",
    }
}

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            // Nothing that breaks the XML or reorders the text around it.
            c if c.is_control()
                || matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
            {
                String::new()
            }
            c => c.to_string(),
        })
        .collect()
}

/// "38h 12m", "45m", "<1m".
pub fn hours(ms: f64) -> String {
    let m = (ms / 60_000.0).round() as u64;
    match m {
        0 => "<1m".into(),
        1..60 => format!("{m}m"),
        _ => format!("{}h {:02}m", m / 60, m % 60),
    }
}

/// "1.2M", "84k", "950".
pub fn count(n: f64) -> String {
    // Thresholds where the rounded number would need the next unit.
    match n {
        n if n >= 999_950.0 => format!("{:.1}M", n / 1e6),
        n if n >= 9_999.5 => format!("{:.0}k", n / 1e3),
        n if n >= 999.5 => format!("{:.1}k", n / 1e3),
        n => format!("{n:.0}"),
    }
}

/// "Dec 14 – 20", "Nov 29 – Dec 5", "Dec 14".
pub fn range(first: &str, last: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let parse = |d: &str| {
        let mut p = d.split('-').skip(1).map(|x| x.parse::<usize>().ok());
        Some((p.next()??, p.next()??))
    };
    match (parse(first), parse(last)) {
        (Some((m1, d1)), Some((m2, d2))) if (1..=12).contains(&m1) && (1..=12).contains(&m2) => {
            let (a, b) = (MONTHS[m1 - 1], MONTHS[m2 - 1]);
            if first == last {
                format!("{a} {d1}")
            } else if m1 == m2 {
                format!("{a} {d1} – {d2}")
            } else {
                format!("{a} {d1} – {b} {d2}")
            }
        }
        _ => String::new(),
    }
}

/// The card as SVG.
pub fn svg(w: &Week, o: Options) -> String {
    let mut s = String::new();
    let text = |s: &mut String, x: u32, y: u32, size: u32, weight: u32, fill: &str, anchor: &str, t: &str| {
        let _ = write!(
            s,
            r#"<text x="{x}" y="{y}" font-family="{FONT}" font-size="{size}" font-weight="{weight}" fill="{fill}" text-anchor="{anchor}">{}</text>"#,
            esc(t)
        );
    };
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{SIZE}" height="{SIZE}" viewBox="0 0 {SIZE} {SIZE}"><rect width="{SIZE}" height="{SIZE}" fill="{BG}"/>"#
    );
    // Header: the product and the dates.
    text(&mut s, 80, 112, 30, 600, INK, "start", "AgentStat");
    text(&mut s, 1000, 112, 30, 500, TERTIARY, "end", &range(&w.first, &w.last));
    // The headline: how long the agents worked.
    text(&mut s, 80, 236, 44, 500, SECONDARY, "start", "my coding agents worked");
    text(&mut s, 74, 412, 184, 700, INK, "start", &hours(w.working_ms));
    let mut sub = format!(
        "in {} session{} over {} day{}",
        w.sessions,
        if w.sessions == 1 { "" } else { "s" },
        w.active_days,
        if w.active_days == 1 { "" } else { "s" }
    );
    if o.cost && w.cost_usd > 0.0 {
        let _ = write!(sub, " · ${:.2}", w.cost_usd);
    }
    text(&mut s, 80, 478, 38, 400, SECONDARY, "start", &sub);
    // Which agents: one bar, split by time working, with a legend.
    let total: f64 = w.by_agent.iter().map(|(_, ms)| ms).sum();
    let (bar_x, bar_w, bar_y) = (80.0, 920.0, 530.0);
    let _ = write!(
        s,
        r#"<clipPath id="bar"><rect x="{bar_x}" y="{bar_y}" width="{bar_w}" height="24" rx="12"/></clipPath>"#
    );
    let _ = write!(s, r#"<rect x="{bar_x}" y="{bar_y}" width="{bar_w}" height="24" rx="12" fill="{RULE}"/>"#);
    let mut x = bar_x;
    let mut legend = 80u32;
    for (agent, ms) in w.by_agent.iter().take(5) {
        let part = if total > 0.0 { ms / total } else { 0.0 };
        let width = part * bar_w;
        let _ = write!(
            s,
            r#"<rect x="{x:.1}" y="{bar_y}" width="{width:.1}" height="24" fill="{}" clip-path="url(#bar)"/>"#,
            color(agent)
        );
        x += width;
        let label = format!("{agent} {}%", (part * 100.0).round());
        let wide = 28 + (label.chars().count() as u32) * 17;
        // Only what fits on one line (the bar still shows every agent).
        if legend + wide > 1000 {
            continue;
        }
        let _ = write!(s, r#"<circle cx="{}" cy="602" r="9" fill="{}"/>"#, legend + 9, color(agent));
        text(&mut s, legend + 28, 612, 28, 500, SECONDARY, "start", &label);
        // About 17 px a character at 28 px, then a gap.
        legend += wide + 36;
    }
    // What AgentStat caught.
    let _ = write!(s, r#"<rect x="80" y="664" width="920" height="2" fill="{RULE}"/>"#);
    let stats = [
        (w.loops.to_string(), "loops caught"),
        (w.stalls.to_string(), "stalls caught"),
        (w.asks.to_string(), "times they needed me"),
        (count(w.output_tokens), "tokens written"),
    ];
    for (i, (n, label)) in stats.iter().enumerate() {
        let x = 80 + (i as u32 % 2) * 470;
        let y = 760 + (i as u32 / 2) * 140;
        text(&mut s, x, y, 72, 700, INK, "start", n);
        text(&mut s, x, y + 44, 28, 500, TERTIARY, "start", label);
    }
    // Footer: where it's from, and the projects if asked.
    if o.projects && !w.projects.is_empty() {
        let names: Vec<&str> = w.projects.iter().take(3).map(|(p, _)| p.as_str()).collect();
        let foot = format!("most time on {}", names.join(", "));
        text(&mut s, 80, 1024, 24, 500, TERTIARY, "start", &foot.chars().take(44).collect::<String>());
    }
    text(&mut s, 1000, 1024, 24, 500, TERTIARY, "end", "agentstat.sdaniel.cc");
    s.push_str("</svg>");
    s
}

/// Turn `svg` into a PNG at `out` with Quick Look.
pub fn png(svg: &str, out: &Path) -> Result<(), String> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("couldn't create {}: {e}", parent.display()))?;
    }
    let dir = std::env::temp_dir().join(format!("agentstat-card-{}", std::process::id()));
    let result = draw(svg, &dir, out);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn draw(svg: &str, dir: &Path, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let src = dir.join("card.svg");
    std::fs::write(&src, svg).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", &SIZE.to_string(), "-o"])
        .arg(dir)
        .arg(&src)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("couldn't run Quick Look: {e}"))?;
    let made = dir.join("card.svg.png");
    if status.success() && made.exists() {
        std::fs::rename(&made, out)
            .or_else(|_| std::fs::copy(&made, out).map(|_| ()))
            .map_err(|e| format!("couldn't write {}: {e}", out.display()))
    } else {
        Err("Quick Look couldn't draw the card".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn week() -> Week {
        Week {
            first: "2026-12-14".into(),
            last: "2026-12-20".into(),
            active_days: 6,
            sessions: 41,
            working_ms: 137_520_000.0,
            output_tokens: 1_240_000.0,
            cost_usd: 62.4,
            loops: 3,
            stalls: 2,
            asks: 27,
            by_agent: vec![("Claude Code".into(), 100.0), ("Codex".into(), 30.0)],
            projects: vec![("api <x>".into(), 90.0), ("web".into(), 40.0)],
            ..Week::default()
        }
    }

    #[test]
    fn the_card_says_the_week() {
        let s = svg(&week(), Options::default());
        for t in ["38h 12m", "in 41 sessions over 6 days", "Dec 14 – 20", "Claude Code 77%", "Codex 23%", "1.2M", "27"]
        {
            assert!(s.contains(t), "{t}");
        }
        // Private by default: no projects, no cost.
        assert!(!s.contains("api") && !s.contains('$'));
    }

    #[test]
    fn projects_and_cost_only_when_asked_and_escaped() {
        let s = svg(&week(), Options { projects: true, cost: true });
        assert!(s.contains("most time on api &lt;x&gt;, web"));
        assert!(s.contains("· $62.40"));
        assert!(!s.contains("<x>"));
    }

    #[test]
    fn numbers_read_short() {
        assert_eq!(
            (hours(0.0), hours(45.0 * 60_000.0), hours(137_520_000.0)),
            ("<1m".into(), "45m".into(), "38h 12m".into())
        );
        assert_eq!(
            (count(950.0), count(1_500.0), count(84_000.0), count(1_240_000.0)),
            ("950".into(), "1.5k".into(), "84k".into(), "1.2M".into())
        );
        assert_eq!((count(999.6), count(9_999.6), count(999_999.0)), ("1.0k".into(), "10k".into(), "1.0M".into()));
        assert_eq!(esc("a\u{202e}b\u{fffe}<"), "ab&lt;");
        assert_eq!(range("2026-11-29", "2026-12-05"), "Nov 29 – Dec 5");
        assert_eq!(range("2026-12-14", "2026-12-14"), "Dec 14");
        assert_eq!(range("", ""), "");
    }

    #[test]
    fn quick_look_draws_it() {
        if !Path::new("/usr/bin/qlmanage").exists() {
            return;
        }
        let out = std::env::temp_dir().join(format!("agentstat-card-test-{}.png", std::process::id()));
        png(&svg(&week(), Options::default()), &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        std::fs::remove_file(&out).unwrap();
    }
}
