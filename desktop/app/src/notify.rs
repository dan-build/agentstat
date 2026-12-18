//! macOS notifications: an agent needs you, finished a long turn, failed,
//! stalled or ran away. Clicking one brings forward the session: its terminal
//! tab or editor window when the service knows it, else the app it runs in.
//!
//! Uses `NSUserNotificationCenter`: deprecated, but it needs no permission
//! prompt or signing identity, which an ad-hoc signed app can't rely on with
//! the newer framework. Kept in this one file so it can be swapped.
// The Objective-C macros check a cfg this crate doesn't declare.
#![allow(unexpected_cfgs)]

use std::ffi::{CStr, CString};
use std::sync::Once;

use objc::declare::ClassDecl;
use objc::runtime::{BOOL, Class, Object, Sel, YES};
use objc::{class, msg_send, sel, sel_impl};

/// The user-info keys: the bundle id to bring forward, the agent, and a
/// permission prompt that can be answered from the notification.
const APP_KEY: &CStr = c"app";
const ID_KEY: &CStr = c"id";
const REQUEST_KEY: &CStr = c"request";
/// The Deny action's identifier (Allow is the action button itself).
const DENY: &str = "deny";

/// How the person acted on a notification (`NSUserNotificationActivationType`).
const CONTENTS_CLICKED: i64 = 1;
const ACTION_BUTTON_CLICKED: i64 = 2;
const ADDITIONAL_ACTION_CLICKED: i64 = 4;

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

/// Clicked: bring the session forward.
extern "C" fn did_activate(_this: &Object, _sel: Sel, _center: *mut Object, note: *mut Object) {
    unsafe {
        let info: *mut Object = msg_send![note, userInfo];
        // Not about a session (a budget alert): bring AgentStat back, even hidden.
        if info.is_null() {
            crate::menubar::show_app();
            return;
        }
        let get = |k: &CStr| {
            let v: *mut Object = msg_send![info, objectForKey: ns_string(k.to_str().unwrap_or(""))];
            rust_string(v).filter(|s| !s.is_empty())
        };
        let kind: i64 = msg_send![note, activationType];
        let deny = || {
            let a: *mut Object = msg_send![note, additionalActivationAction];
            if a.is_null() {
                return false;
            }
            let id: *mut Object = msg_send![a, identifier];
            rust_string(id).as_deref() == Some(DENY)
        };
        match (get(REQUEST_KEY), kind) {
            (Some(r), ACTION_BUTTON_CLICKED) => answer(r, true),
            (Some(r), ADDITIONAL_ACTION_CLICKED) if deny() => answer(r, false),
            (_, CONTENTS_CLICKED) | (None, _) => crate::focus::bring_forward(get(ID_KEY), get(APP_KEY)),
            _ => {}
        }
    }
}

/// Send the person's answer to the service (off the main thread). A prompt
/// already answered in the terminal just says so; nothing else happens.
fn answer(request: String, allow: bool) {
    let Some(port) = crate::focus::port() else { return };
    std::thread::spawn(move || {
        let body = serde_json::json!({"request": request, "behavior": if allow { "allow" } else { "deny" }});
        let status = crate::feed::post_json(port, "/v1/permission", &body.to_string());
        if std::env::var_os("AGENTSTAT_DEBUG").is_some() {
            eprintln!("notify: answered {} → {status:?}", if allow { "allow" } else { "deny" });
        }
    });
}

/// Shown even while AgentStat is the frontmost app.
extern "C" fn should_present(_this: &Object, _sel: Sel, _center: *mut Object, _note: *mut Object) -> BOOL {
    YES
}

fn delegate_class() -> &'static Class {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let mut decl =
            ClassDecl::new("AgentStatNotificationDelegate", class!(NSObject)).expect("class registered once");
        unsafe {
            decl.add_method(
                sel!(userNotificationCenter:didActivateNotification:),
                did_activate as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
            );
            decl.add_method(
                sel!(userNotificationCenter:shouldPresentNotification:),
                should_present as extern "C" fn(&Object, Sel, *mut Object, *mut Object) -> BOOL,
            );
        }
        decl.register();
    });
    Class::get("AgentStatNotificationDelegate").expect("registered above")
}

/// The notification center, or None outside an app bundle (e.g. `cargo run`).
fn center() -> Option<*mut Object> {
    unsafe {
        let c: *mut Object = msg_send![class!(NSUserNotificationCenter), defaultUserNotificationCenter];
        if c.is_null() {
            return None;
        }
        static DELEGATE: Once = Once::new();
        DELEGATE.call_once(|| {
            let d: *mut Object = msg_send![delegate_class(), new];
            // Kept for the app's lifetime (the center holds it weakly).
            let _: () = msg_send![c, setDelegate: d];
        });
        Some(c)
    }
}

/// Connect to the notification center at launch, and clear what an earlier
/// run left in Notification Center. The first notification on a fresh
/// connection is shown as an update (no banner), so it shouldn't be a real one.
pub fn prepare() {
    if let Some(c) = center() {
        unsafe {
            let _: () = msg_send![c, removeAllDeliveredNotifications];
        }
    }
}

/// A permission prompt the person can answer here: Allow (the button) and
/// Deny (its menu), with what it would run. Clicking the notification itself
/// jumps to the session, as any other does.
pub fn ask(
    key: &str,
    title: &str,
    subtitle: &str,
    detail: &str,
    agent: &str,
    app: Option<&str>,
    request: &str,
) -> bool {
    let Some(c) = center() else { return false };
    unsafe {
        let n: *mut Object = msg_send![class!(NSUserNotification), new];
        let _: () = msg_send![n, setIdentifier: ns_string(key)];
        let _: () = msg_send![n, setTitle: ns_string(title)];
        let _: () = msg_send![n, setSubtitle: ns_string(subtitle)];
        let _: () = msg_send![n, setInformativeText: ns_string(detail)];
        let _: () = msg_send![n, setHasActionButton: YES];
        let _: () = msg_send![n, setActionButtonTitle: ns_string("Allow")];
        let _: () = msg_send![n, setOtherButtonTitle: ns_string("Later")];
        let deny: *mut Object = msg_send![class!(NSUserNotificationAction),
            actionWithIdentifier: ns_string(DENY) title: ns_string("Deny")];
        let actions: *mut Object = msg_send![class!(NSArray), arrayWithObject: deny];
        let _: () = msg_send![n, setAdditionalActions: actions];
        let info: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
        for (k, v) in [(APP_KEY, app), (ID_KEY, Some(agent)), (REQUEST_KEY, Some(request))] {
            if let Some(v) = v {
                let _: () = msg_send![info, setObject: ns_string(v) forKey: ns_string(k.to_str().unwrap_or(""))];
            }
        }
        let _: () = msg_send![n, setUserInfo: info];
        let _: () = msg_send![c, deliverNotification: n];
        let _: () = msg_send![n, release];
    }
    true
}

/// Take back delivered notifications whose identifier starts with `prefix`
/// (a prompt answered elsewhere: its buttons would do nothing).
pub fn withdraw(prefix: &str) {
    let Some(c) = center() else { return };
    unsafe {
        let delivered: *mut Object = msg_send![c, deliveredNotifications];
        let count: usize = msg_send![delivered, count];
        let mut gone = Vec::new();
        for i in 0..count {
            let n: *mut Object = msg_send![delivered, objectAtIndex: i];
            let id: *mut Object = msg_send![n, identifier];
            if rust_string(id).is_some_and(|id| id.starts_with(prefix)) {
                gone.push(n);
            }
        }
        for n in gone {
            let _: () = msg_send![c, removeDeliveredNotification: n];
        }
    }
}

/// Post a notification. `key` identifies it: without a distinct identifier
/// macOS treats a new notification as an update of the last one and shows
/// no banner. `agent` is the session to bring forward on click, `app` the
/// bundle id it runs in.
pub fn post(key: &str, title: &str, body: &str, agent: Option<&str>, app: Option<&str>) -> bool {
    let debug = std::env::var_os("AGENTSTAT_DEBUG").is_some();
    let Some(c) = center() else {
        if debug {
            eprintln!("notify: no notification center (not running from an app bundle?)");
        }
        return false;
    };
    if debug {
        eprintln!("notify: posting {title:?} / {body:?} (app {app:?})");
    }
    unsafe {
        let n: *mut Object = msg_send![class!(NSUserNotification), new];
        let _: () = msg_send![n, setIdentifier: ns_string(key)];
        let _: () = msg_send![n, setTitle: ns_string(title)];
        let _: () = msg_send![n, setInformativeText: ns_string(body)];
        if agent.is_some() || app.is_some() {
            let info: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
            for (k, v) in [(APP_KEY, app), (ID_KEY, agent)] {
                if let Some(v) = v {
                    let _: () = msg_send![info, setObject: ns_string(v) forKey: ns_string(k.to_str().unwrap_or(""))];
                }
            }
            let _: () = msg_send![n, setUserInfo: info];
        }
        let _: () = msg_send![c, deliverNotification: n];
        let _: () = msg_send![n, release];
    }
    true
}
