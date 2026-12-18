//! The menu bar item: how many agents are working and how many need you, with
//! a menu listing them. Choosing an agent that needs you brings forward its
//! session (its terminal tab, or the app it runs in); anything else opens
//! AgentStat.
// The Objective-C macros check a cfg this crate doesn't declare.
#![allow(unexpected_cfgs)]

use std::ffi::{CStr, CString};
use std::sync::Once;

use objc::declare::ClassDecl;
use objc::runtime::{Class, NO, Object, Sel, YES};
use objc::{class, msg_send, sel, sel_impl};

/// One line of the menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// The agent to bring forward (one waiting on you), else AgentStat.
    pub id: Option<String>,
    /// The bundle id it runs in, if known.
    pub app: Option<String>,
    /// Shown first and marked: it needs you.
    pub needs_you: bool,
}

/// What the item shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub working: usize,
    pub needs_you: usize,
    pub lines: Vec<Line>,
}

impl State {
    /// The text next to the icon, kept short (a crowded menu bar hides items):
    /// "1 needs you", else how many are working ("2"), else nothing.
    pub fn title(&self) -> String {
        match (self.needs_you, self.working) {
            (0, 0) => String::new(),
            (0, w) => w.to_string(),
            (n, _) => format!("{n} needs you"),
        }
    }
}

unsafe fn ns_string(s: &str) -> *mut Object {
    let c = CString::new(s.replace('\0', "")).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

unsafe fn rust_string(ns: *mut Object) -> Option<String> {
    if ns.is_null() {
        return None;
    }
    let p: *const std::os::raw::c_char = unsafe { msg_send![ns, UTF8String] };
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// Bring AgentStat's window forward (it may be hidden after a close).
pub fn show_app() {
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, unhide: std::ptr::null::<Object>()];
        let _: () = msg_send![app, activateIgnoringOtherApps: YES];
        let windows: *mut Object = msg_send![app, windows];
        let first: *mut Object = msg_send![windows, firstObject];
        if !first.is_null() {
            let _: () = msg_send![first, makeKeyAndOrderFront: std::ptr::null::<Object>()];
        }
    }
}

/// Hide AgentStat (its window's close button): it keeps running in the menu bar.
pub fn hide_app() {
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, hide: std::ptr::null::<Object>()];
    }
}

/// Draw the week's card with the bundled `agentstat` and show it in Finder.
extern "C" fn share_week(_this: &Object, _sel: Sel, _sender: *mut Object) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        make_week_card();
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// Draw it, then show it in Finder; anything wrong (no service, nothing
/// recorded yet): AgentStat's window instead, where the week shows.
fn make_week_card() {
    {
        let Some(cli) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("agentstat"))) else { return };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let out = home.join("Desktop").join("agentstat-week.png");
        let port = crate::focus::port().unwrap_or(4318).to_string();
        let made = std::process::Command::new(&cli)
            .args(["week", "--port", &port, "--card"])
            .arg(&out)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if made {
            let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&out).status();
        } else {
            show_app_later();
        }
    }
}

extern "C" fn open_app(_this: &Object, _sel: Sel, _sender: *mut Object) {
    show_app();
}

/// Separates the agent id from the bundle id in a menu item's represented object.
const SEP: char = '\u{1f}';

extern "C" fn open_line(_this: &Object, _sel: Sel, sender: *mut Object) {
    let what = unsafe {
        let o: *mut Object = msg_send![sender, representedObject];
        rust_string(o)
    };
    match what.as_deref().and_then(|w| w.split_once(SEP)) {
        Some((id, app)) => {
            let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
            crate::focus::bring_forward(some(id), some(app));
        }
        None => show_app(),
    }
}

/// [`show_app`] from any thread (AppKit only works on the main one).
pub fn show_app_later() {
    unsafe extern "C" {
        static _dispatch_main_q: std::ffi::c_void;
        fn dispatch_async_f(
            queue: *const std::ffi::c_void,
            context: *mut std::ffi::c_void,
            work: extern "C" fn(*mut std::ffi::c_void),
        );
    }
    extern "C" fn work(_: *mut std::ffi::c_void) {
        show_app();
    }
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), work) };
}

extern "C" fn quit(_this: &Object, _sel: Sel, _sender: *mut Object) {
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, terminate: std::ptr::null::<Object>()];
    }
}

fn target_class() -> &'static Class {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let mut decl = ClassDecl::new("AgentStatMenuTarget", class!(NSObject)).expect("class registered once");
        unsafe {
            decl.add_method(sel!(openApp:), open_app as extern "C" fn(&Object, Sel, *mut Object));
            decl.add_method(sel!(shareWeek:), share_week as extern "C" fn(&Object, Sel, *mut Object));
            decl.add_method(sel!(openLine:), open_line as extern "C" fn(&Object, Sel, *mut Object));
            decl.add_method(sel!(quit:), quit as extern "C" fn(&Object, Sel, *mut Object));
        }
        decl.register();
    });
    Class::get("AgentStatMenuTarget").expect("registered above")
}

static ORIGINAL_DID_BECOME_KEY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// GPUI's `windowDidBecomeKey:`, but safe when the message is spurious.
extern "C" fn did_become_key(this: &Object, sel: Sel, note: *mut Object) {
    unsafe {
        let key: objc::runtime::BOOL = msg_send![this, isKeyWindow];
        if key == NO {
            // Clicking the menu bar item makes its window key, and AppKit tells
            // ours it became key though it didn't. GPUI balances that with
            // `resignKeyWindow` while holding its window lock, and its resign
            // handler then waits on that lock: the app hangs. Balance it here,
            // without the lock.
            let _: () = msg_send![this, resignKeyWindow];
            return;
        }
        if let Some(&imp) = ORIGINAL_DID_BECOME_KEY.get() {
            let f: extern "C" fn(&Object, Sel, *mut Object) = std::mem::transmute(imp);
            f(this, sel, note);
        }
    }
}

/// Route GPUI windows' `windowDidBecomeKey:` through [`did_become_key`]. Call
/// once, after the first window is open (GPUI registers its class then).
pub fn guard_key_window() {
    unsafe {
        let Some(cls) = Class::get("GPUIWindow") else { return };
        let m = objc::runtime::class_getInstanceMethod(cls, sel!(windowDidBecomeKey:)) as *mut objc::runtime::Method;
        if m.is_null() || ORIGINAL_DID_BECOME_KEY.get().is_some() {
            return;
        }
        let new: extern "C" fn(&Object, Sel, *mut Object) = did_become_key;
        let old = objc::runtime::method_setImplementation(
            m,
            std::mem::transmute::<extern "C" fn(&Object, Sel, *mut Object), objc::runtime::Imp>(new),
        );
        let _ = ORIGINAL_DID_BECOME_KEY.set(old as usize);
    }
}

/// The menu bar item. Lives as long as the app.
pub struct MenuBar {
    item: *mut Object,
    target: *mut Object,
    shown: Option<State>,
}

impl MenuBar {
    pub fn new() -> Self {
        unsafe {
            let bar: *mut Object = msg_send![class!(NSStatusBar), systemStatusBar];
            // NSVariableStatusItemLength
            let item: *mut Object = msg_send![bar, statusItemWithLength: -1.0f64];
            let _: () = msg_send![item, retain];
            // Where the person drags it (Cmd-drag) is remembered across launches.
            let _: () = msg_send![item, setAutosaveName: ns_string("AgentStat")];
            let button: *mut Object = msg_send![item, button];
            if !button.is_null() {
                let image: *mut Object = msg_send![class!(NSImage),
                    imageWithSystemSymbolName: ns_string("waveform.path.ecg")
                    accessibilityDescription: ns_string("AgentStat")];
                if !image.is_null() {
                    let _: () = msg_send![image, setTemplate: YES];
                    let _: () = msg_send![button, setImage: image];
                    // NSImageLeading
                    let _: () = msg_send![button, setImagePosition: 7i64];
                } else {
                    let _: () = msg_send![button, setTitle: ns_string("AgentStat")];
                }
            }
            let target: *mut Object = msg_send![target_class(), new];
            if std::env::var_os("AGENTSTAT_DEBUG").is_some() {
                let visible: objc::runtime::BOOL = if item.is_null() { NO } else { msg_send![item, isVisible] };
                eprintln!("menubar: item {item:?}, button {button:?}, visible {}", visible != NO);
            }
            MenuBar { item, target, shown: None }
        }
    }

    /// Show `state`; does nothing when it hasn't changed.
    pub fn update(&mut self, state: &State) {
        if self.shown.as_ref() == Some(state) {
            return;
        }
        unsafe {
            let button: *mut Object = msg_send![self.item, button];
            if !button.is_null() {
                let title = state.title();
                let _: () =
                    msg_send![button, setTitle: ns_string(&if title.is_empty() { title } else { format!(" {title}") })];
            }
            let menu: *mut Object = msg_send![class!(NSMenu), new];
            let _: () = msg_send![menu, setAutoenablesItems: NO];
            let add = |title: &str, action: Sel, enabled: bool| -> *mut Object {
                let it: *mut Object = msg_send![class!(NSMenuItem), alloc];
                let it: *mut Object =
                    msg_send![it, initWithTitle: ns_string(title) action: action keyEquivalent: ns_string("")];
                let _: () = msg_send![it, setTarget: self.target];
                let _: () = msg_send![it, setEnabled: if enabled { YES } else { NO }];
                let _: () = msg_send![menu, addItem: it];
                let _: () = msg_send![it, release];
                it
            };
            if state.lines.is_empty() {
                add("No agents right now", sel!(openApp:), false);
            }
            for l in &state.lines {
                let it = add(&l.text, sel!(openLine:), true);
                if l.id.is_some() || l.app.is_some() {
                    let what = format!("{}{SEP}{}", l.id.as_deref().unwrap_or(""), l.app.as_deref().unwrap_or(""));
                    let _: () = msg_send![it, setRepresentedObject: ns_string(&what)];
                }
                // NSControlStateValueOn: a check mark flags who needs you.
                if l.needs_you {
                    let _: () = msg_send![it, setState: 1i64];
                }
            }
            let sep: *mut Object = msg_send![class!(NSMenuItem), separatorItem];
            let _: () = msg_send![menu, addItem: sep];
            add("Share this week…", sel!(shareWeek:), true);
            add("Open AgentStat", sel!(openApp:), true);
            add("Quit AgentStat", sel!(quit:), true);
            let _: () = msg_send![self.item, setMenu: menu];
            let _: () = msg_send![menu, release];
            if std::env::var_os("AGENTSTAT_DEBUG").is_some() && !button.is_null() {
                // Frames as KVC-boxed NSValues: no struct returns through msg_send.
                let describe = |o: *mut Object| -> String {
                    if o.is_null() {
                        return "nil".into();
                    }
                    let v: *mut Object = msg_send![o, valueForKey: ns_string("frame")];
                    let d: *mut Object = if v.is_null() { v } else { msg_send![v, description] };
                    rust_string(d).unwrap_or_else(|| "?".into())
                };
                let window: *mut Object = msg_send![button, window];
                let image: *mut Object = msg_send![button, image];
                eprintln!(
                    "menubar: title {:?}, image nil {}, button {}, window {}",
                    state.title(),
                    image.is_null(),
                    describe(button),
                    describe(window)
                );
            }
        }
        self.shown = Some(state.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_says_who_needs_you_first() {
        let s = |needs_you, working| State { needs_you, working, lines: vec![] }.title();
        assert_eq!(s(0, 0), "");
        assert_eq!(s(0, 2), "2");
        assert_eq!(s(1, 0), "1 needs you");
        assert_eq!(s(1, 3), "1 needs you");
    }
}
