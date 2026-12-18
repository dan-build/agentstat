//! Bring an agent's session forward: its exact terminal tab (iTerm, Terminal)
//! or its project's editor window (VS Code, Cursor, …), else the app it runs
//! in. Where it runs comes from the service (`GET /v1/place`), which learns it
//! from the Claude Code plugin's hooks.
//!
//! Tabs are found with AppleScript; macOS asks once whether AgentStat may
//! control that terminal. Saying no (or anything else going wrong) falls back
//! to bringing the app forward, as before.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;

static PORT: OnceLock<u16> = OnceLock::new();

/// The service's port, set once at launch.
pub fn set_port(port: u16) {
    let _ = PORT.set(port);
}

pub fn port() -> Option<u16> {
    PORT.get().copied()
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub app: Option<String>,
    pub tty: Option<String>,
    pub term: Option<String>,
    pub term_session: Option<String>,
    pub cwd: Option<String>,
}

/// How to bring a session forward.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// An iTerm session by its unique id, else by its tty.
    ITerm { session: Option<String>, tty: Option<String> },
    /// A Terminal tab by its tty.
    Terminal { tty: String },
    /// An editor's window for this folder (it focuses the one already open).
    Folder { app: String, dir: PathBuf },
    /// Just the app.
    App(String),
    /// Nothing known: AgentStat itself.
    Nothing,
}

const ITERM: &str = "com.googlecode.iterm2";
const TERMINAL: &str = "com.apple.Terminal";
/// Editors that focus the window already showing a folder they're asked to open.
const EDITORS: [&str; 5] = [
    "com.microsoft.VSCode",
    "com.microsoft.VSCodeInsiders",
    "com.todesktop.230313mzl4w4u92",
    "com.exafunction.windsurf",
    "com.vscodium",
];

/// A bundle id safe to pass to `open -b`.
fn bundle_ok(b: &str) -> bool {
    !b.is_empty() && b.len() <= 100 && b.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// The id after iTerm's "w0t1p0:" prefix.
fn iterm_session(s: &str) -> Option<String> {
    let (_, id) = s.split_once(':')?;
    (id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then(|| id.to_string())
}

fn tty_ok(t: &str) -> bool {
    t.strip_prefix("ttys").is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The folder an editor most likely has open for `cwd`: its git root (an
/// editor window is opened on the repository), else nothing. Never the home
/// folder or above (a dotfiles repository there isn't a project).
fn project_root(cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    cwd.ancestors()
        .take_while(|d| home.is_none_or(|h| *d != h && d.starts_with(h)))
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

fn home_root(cwd: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    project_root(cwd, home.as_deref())
}

/// Decide, given where the session runs and the app the notification named.
pub fn plan(place: &Place, fallback_app: Option<&str>, root: impl Fn(&Path) -> Option<PathBuf>) -> Plan {
    let app = place.app.as_deref().or(fallback_app).filter(|a| bundle_ok(a));
    let tty = place.tty.as_deref().filter(|t| tty_ok(t)).map(str::to_string);
    let term = place.term.as_deref().unwrap_or("");
    if term == "iTerm.app" || app == Some(ITERM) {
        let session = place.term_session.as_deref().and_then(iterm_session);
        if session.is_some() || tty.is_some() {
            return Plan::ITerm { session, tty };
        }
    }
    if (term == "Apple_Terminal" || app == Some(TERMINAL))
        && let Some(tty) = tty
    {
        return Plan::Terminal { tty };
    }
    if let Some(a) = app
        && EDITORS.contains(&a)
        && let Some(dir) = place.cwd.as_deref().filter(|c| c.starts_with('/')).and_then(|c| root(Path::new(c)))
    {
        return Plan::Folder { app: a.to_string(), dir };
    }
    match app {
        Some(a) => Plan::App(a.to_string()),
        None => Plan::Nothing,
    }
}

/// Selects the iTerm session with this unique id or tty (arguments, never
/// spliced into the script). Prints "ok" when it found it.
const ITERM_SCRIPT: &str = r#"on run argv
  set sid to item 1 of argv
  set ttyPath to item 2 of argv
  if not (application id "com.googlecode.iterm2" is running) then return "gone"
  tell application id "com.googlecode.iterm2"
    repeat with w in windows
      repeat with t in tabs of w
        repeat with s in sessions of t
          if (sid is not "" and unique id of s is sid) or (ttyPath is not "" and tty of s is ttyPath) then
            set miniaturized of w to false
            select w
            tell t to select
            tell s to select
            activate
            return "ok"
          end if
        end repeat
      end repeat
    end repeat
  end tell
  return "missing"
end run"#;

const TERMINAL_SCRIPT: &str = r#"on run argv
  set ttyPath to item 1 of argv
  if not (application id "com.apple.Terminal" is running) then return "gone"
  tell application id "com.apple.Terminal"
    repeat with w in windows
      repeat with t in tabs of w
        if tty of t is ttyPath then
          set miniaturized of w to false
          set selected of t to true
          set index of w to 1
          activate
          return "ok"
        end if
      end repeat
    end repeat
  end tell
  return "missing"
end run"#;

/// What a tab script said.
#[derive(Debug, PartialEq)]
enum Found {
    Yes,
    /// The terminal isn't running: the session is long gone.
    Gone,
    /// Not found, not allowed, or no answer in time.
    No,
}

/// How long a script may take: the first time, macOS waits on the person to
/// allow AgentStat to control the terminal.
const SCRIPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

fn osascript(script: &str, args: &[&str]) -> Found {
    use std::io::Read;
    let Ok(mut child) = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return Found::No;
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut o) = child.stdout.take() {
                    let _ = o.read_to_string(&mut out);
                }
                return match (status.success(), out.trim()) {
                    (true, "ok") => Found::Yes,
                    (true, "gone") => Found::Gone,
                    _ => Found::No,
                };
            }
            Ok(None) if started.elapsed() < SCRIPT_TIMEOUT => std::thread::sleep(std::time::Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Found::No;
            }
        }
    }
}

fn open(args: &[&str]) {
    // `open` returns at once; waiting leaves no zombie behind.
    let _ = std::process::Command::new("/usr/bin/open").args(args).status();
}

/// Carry out a plan; true if something was brought forward.
fn run(plan: &Plan, app: Option<&str>) -> bool {
    let found = match plan {
        Plan::ITerm { session, tty } => {
            let tty = tty.as_ref().map(|t| format!("/dev/{t}")).unwrap_or_default();
            osascript(ITERM_SCRIPT, &[session.as_deref().unwrap_or(""), &tty])
        }
        Plan::Terminal { tty } => osascript(TERMINAL_SCRIPT, &[&format!("/dev/{tty}")]),
        Plan::Folder { app, dir } => {
            open(&["-b", app, &dir.to_string_lossy()]);
            Found::Yes
        }
        Plan::App(a) => {
            open(&["-b", a]);
            Found::Yes
        }
        Plan::Nothing => Found::No,
    };
    match found {
        Found::Yes => true,
        // Its terminal has quit: don't start it again for an old notification.
        Found::Gone => false,
        // No tab found (closed, or AgentStat may not control the terminal): the app.
        Found::No => match app.filter(|a| bundle_ok(a)) {
            Some(a) => {
                open(&["-b", a]);
                true
            }
            None => false,
        },
    }
}

/// One click at a time: a second while a script waits (on the permission
/// prompt, say) is dropped rather than piling up.
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `%`-encode an agent id for a query string.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }
        })
        .collect()
}

/// Bring agent `id`'s session forward (on a background thread: AppleScript
/// can take a moment, and asks for permission the first time). `app` is the
/// bundle id the notification carried, used when the service knows nothing
/// better. Nothing at all known: AgentStat's own window.
pub fn bring_forward(id: Option<String>, app: Option<String>) {
    use std::sync::atomic::Ordering;
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let place = id
            .zip(PORT.get())
            .and_then(|(id, port)| crate::feed::get(*port, &format!("/v1/place?id={}", encode(&id))))
            .and_then(|body| serde_json::from_str::<Place>(&body).ok())
            .unwrap_or_default();
        let p = plan(&place, app.as_deref(), home_root);
        let fallback = place.app.as_deref().or(app.as_deref());
        if !run(&p, fallback) {
            crate::menubar::show_app_later();
        }
        BUSY.store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "w0t2p0:6A1B2C3D-0000-4E5F-8A9B-0123456789AB";

    fn place(app: &str, term: &str, tty: &str, session: &str, cwd: &str) -> Place {
        let s = |x: &str| (!x.is_empty()).then(|| x.to_string());
        Place { app: s(app), term: s(term), tty: s(tty), term_session: s(session), cwd: s(cwd) }
    }

    fn no_root(_: &Path) -> Option<PathBuf> {
        None
    }

    #[test]
    fn iterm_by_session_id_then_tty() {
        let p = plan(&place(ITERM, "iTerm.app", "ttys004", SID, ""), None, no_root);
        assert_eq!(
            p,
            Plan::ITerm { session: Some("6A1B2C3D-0000-4E5F-8A9B-0123456789AB".into()), tty: Some("ttys004".into()) }
        );
        let p = plan(&place(ITERM, "", "ttys004", "", ""), None, no_root);
        assert_eq!(p, Plan::ITerm { session: None, tty: Some("ttys004".into()) });
    }

    #[test]
    fn terminal_by_tty() {
        let p = plan(&place(TERMINAL, "Apple_Terminal", "ttys011", "", ""), None, no_root);
        assert_eq!(p, Plan::Terminal { tty: "ttys011".into() });
        // No tty (the plugin couldn't tell): just the app.
        assert_eq!(plan(&place(TERMINAL, "Apple_Terminal", "", "", ""), None, no_root), Plan::App(TERMINAL.into()));
    }

    #[test]
    fn an_editor_opens_its_project_s_window_only_at_a_known_root() {
        let vs = "com.microsoft.VSCode";
        let root = |c: &Path| c.ancestors().nth(1).map(Path::to_path_buf);
        assert_eq!(
            plan(&place(vs, "vscode", "ttys002", "", "/Users/me/code/shop/web"), None, root),
            Plan::Folder { app: vs.into(), dir: "/Users/me/code/shop".into() }
        );
        // No repository found: the app, never a new window for a stray folder.
        assert_eq!(plan(&place(vs, "", "", "", "/tmp/x"), None, no_root), Plan::App(vs.into()));
    }

    #[test]
    fn bad_values_never_reach_a_script_or_open() {
        let p = plan(&place("com.evil;rm", "iTerm.app", "ttys004; rm", "w0:not-a-uuid", ""), None, no_root);
        assert_eq!(p, Plan::Nothing);
        assert_eq!(plan(&Place::default(), Some("com.googlecode.iterm2"), no_root), Plan::App(ITERM.into()));
        assert_eq!(plan(&Place::default(), None, no_root), Plan::Nothing);
    }

    #[test]
    fn other_terminals_bring_the_app_forward() {
        let ghostty = "com.mitchellh.ghostty";
        assert_eq!(plan(&place(ghostty, "ghostty", "ttys001", "", "/a"), None, no_root), Plan::App(ghostty.into()));
    }

    #[test]
    fn ids_are_encoded_for_the_query() {
        assert_eq!(encode("claude:s1/agent-7"), "claude%3As1%2Fagent-7");
    }

    #[test]
    fn the_git_root_is_found_from_a_subfolder() {
        let dir = std::env::temp_dir().join(format!("agentstat-focus-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("repo/.git")).unwrap();
        std::fs::create_dir_all(dir.join("repo/web/src")).unwrap();
        assert_eq!(project_root(&dir.join("repo/web/src"), None), Some(dir.join("repo")));
        // A repository at or above the home folder (dotfiles) isn't a project.
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        assert_eq!(project_root(&dir.join("notes"), Some(&dir)), None);
        assert_eq!(project_root(&dir.join("repo/web"), Some(&dir)), Some(dir.join("repo")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
