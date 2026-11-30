//! The macOS side of dictation: the keyboard tap, the pasteboard, ⌘V, the
//! frontmost app and the permission checks. Plain C calls into
//! CoreGraphics / ApplicationServices and `msg_send!` for AppKit, so no new
//! crate is needed for any of it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, Ordering};
use std::time::Instant;

use crossbeam_channel::Sender;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

use super::clipboard::{PasteKeys, Pasteboard, Snapshot};
use super::keys::{KeyEvent, TriggerKey, classify, event_type, keycode};
use super::prompt::AppContext;

type CFTypeRef = *const c_void;
type CGEventRef = *mut c_void;
type CFMachPortRef = *mut c_void;
type AXUIElementRef = *const c_void;
type TapCallback = extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFMachPortCreateRunLoopSource(allocator: CFTypeRef, port: CFMachPortRef, order: isize) -> *mut c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: CFTypeRef);
    fn CFRunLoopRun();
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventSourceCreate(state: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, keycode: u16, key_down: bool) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFTypeRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> i32;
}

const SESSION_EVENT_TAP: u32 = 1;
const HID_EVENT_TAP: u32 = 0;
const HEAD_INSERT: u32 = 0;
const LISTEN_ONLY: u32 = 1;
const KEYBOARD_KEYCODE_FIELD: u32 = 9;
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
const HID_SYSTEM_STATE: i32 = 1;
const FLAG_COMMAND: u64 = 0x0010_0000;
const PLAIN_TEXT: &str = "public.utf8-plain-text";

// --- keyboard tap ---------------------------------------------------------

/// Set by the tap as soon as the trigger goes down, cleared by the app when
/// the shortcut is idle again. Until then every key is forwarded, so a chord
/// is seen even if it comes before the main thread has caught up; when idle
/// ordinary typing never wakes the app.
pub static ARMED: AtomicBool = AtomicBool::new(false);
static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Index into [`TriggerKey::ALL`], so a new key in the config applies
/// without restarting the tap.
static TRIGGER: AtomicU8 = AtomicU8::new(0);

pub fn set_trigger(key: TriggerKey) {
    let index = TriggerKey::ALL.iter().position(|k| *k == key).unwrap_or(0);
    TRIGGER.store(index as u8, Ordering::Release);
}

fn trigger() -> TriggerKey {
    TriggerKey::ALL[usize::from(TRIGGER.load(Ordering::Acquire)) % TriggerKey::ALL.len()]
}

struct TapSink {
    tx: Sender<(KeyEvent, Instant)>,
    wake: Box<dyn Fn() + Send>,
}

const LEFT_MOUSE_DOWN: u32 = 1;
const RIGHT_MOUSE_DOWN: u32 = 3;
const OTHER_MOUSE_DOWN: u32 = 25;

extern "C" fn tap_callback(_proxy: *mut c_void, etype: u32, event: CGEventRef, user: *mut c_void) -> CGEventRef {
    if etype == TAP_DISABLED_BY_TIMEOUT || etype == TAP_DISABLED_BY_USER_INPUT {
        // macOS turns a tap off if it is ever slow; turning it back on is
        // the documented answer.
        let port = TAP_PORT.load(Ordering::Acquire);
        if !port.is_null() {
            unsafe { CGEventTapEnable(port, true) };
        }
        return event;
    }
    let sink = unsafe { &*(user as *const TapSink) };
    let classified = match etype {
        LEFT_MOUSE_DOWN | RIGHT_MOUSE_DOWN | OTHER_MOUSE_DOWN => Some(KeyEvent::Other),
        _ => {
            let flags = unsafe { CGEventGetFlags(event) };
            let code = unsafe { CGEventGetIntegerValueField(event, KEYBOARD_KEYCODE_FIELD) } as u16;
            classify(etype, code, flags, trigger())
        }
    };
    let Some(key) = classified else {
        return event;
    };
    let forward = match key {
        KeyEvent::TriggerDown => {
            ARMED.store(true, Ordering::Release);
            true
        }
        KeyEvent::TriggerUp => true,
        KeyEvent::Escape | KeyEvent::Other => ARMED.load(Ordering::Acquire),
    };
    if forward {
        let _ = sink.tx.send((key, Instant::now()));
        (sink.wake)();
    }
    event
}

/// Start listening on a thread of its own. Fails without Input Monitoring;
/// the caller retries later, since granting it does not need a relaunch on
/// every macOS version.
pub fn start_tap(
    tx: Sender<(KeyEvent, Instant)>,
    wake: impl Fn() + Send + 'static,
) -> anyhow::Result<()> {
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<bool>(1);
    let sink = Box::new(TapSink { tx, wake: Box::new(wake) });
    std::thread::Builder::new()
        .name("dictation-tap".into())
        .spawn(move || {
            let user = Box::into_raw(sink) as *mut c_void;
            let mask = (1u64 << event_type::KEY_DOWN)
                | (1u64 << event_type::FLAGS_CHANGED)
                | (1u64 << LEFT_MOUSE_DOWN)
                | (1u64 << RIGHT_MOUSE_DOWN)
                | (1u64 << OTHER_MOUSE_DOWN);
            let port = unsafe {
                CGEventTapCreate(SESSION_EVENT_TAP, HEAD_INSERT, LISTEN_ONLY, mask, tap_callback, user)
            };
            if port.is_null() {
                // Never handed to the tap: safe to free.
                drop(unsafe { Box::from_raw(user as *mut TapSink) });
                let _ = ready_tx.send(false);
                return;
            }
            TAP_PORT.store(port, Ordering::Release);
            unsafe {
                let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
                CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
                CGEventTapEnable(port, true);
            }
            let _ = ready_tx.send(true);
            unsafe { CFRunLoopRun() };
        })?;
    match ready_rx.recv() {
        Ok(true) => Ok(()),
        _ => anyhow::bail!("no se pudo escuchar el teclado (falta el permiso de Monitoreo de entrada)"),
    }
}

// --- permissions ----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicPermission {
    Granted,
    Denied,
    NotAsked,
}

pub fn microphone() -> MicPermission {
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
        return MicPermission::NotAsked;
    };
    // AVMediaTypeAudio's value; the constant itself is behind a feature of
    // objc2-av-foundation this crate does not enable.
    let audio = NSString::from_str("soun");
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*audio] };
    match status {
        3 => MicPermission::Granted,
        0 => MicPermission::NotAsked,
        _ => MicPermission::Denied,
    }
}

pub fn accessibility() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn input_monitoring() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

/// Adds the app to the Input Monitoring list (and asks, the first time) so
/// the owner only has to tick it.
pub fn request_input_monitoring() {
    unsafe {
        CGRequestListenEventAccess();
    }
}

pub fn open_privacy_pane(which: &str) {
    let anchor = match which {
        "mic" => "Privacy_Microphone",
        "ax" => "Privacy_Accessibility",
        "input" => "Privacy_ListenEvent",
        _ => return,
    };
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    let _ = std::process::Command::new("open").arg(url).status();
}

// --- frontmost app --------------------------------------------------------

/// The app the text will go into, read when the dictation starts.
pub fn frontmost(with_selection: bool) -> (AppContext, Option<i32>) {
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return (AppContext::default(), None);
        }
        let name: *mut AnyObject = msg_send![app, localizedName];
        let bundle: *mut AnyObject = msg_send![app, bundleIdentifier];
        let pid: i32 = msg_send![app, processIdentifier];
        let mut ctx = AppContext {
            app_name: ns_string(name),
            bundle_id: ns_string(bundle),
            ..Default::default()
        };
        if AXIsProcessTrusted() {
            ctx.window_title = window_title(pid).unwrap_or_default();
            if with_selection {
                ctx.selected_text = selected_text();
            }
        }
        (ctx, Some(pid))
    })
}

unsafe fn ns_string(obj: *mut AnyObject) -> String {
    if obj.is_null() {
        return String::new();
    }
    unsafe { (*(obj as *const NSString)).to_string() }
}

/// Copy an AX attribute; the caller owns (and releases) what comes back.
unsafe fn ax_copy(element: AXUIElementRef, attribute: &str) -> Option<CFTypeRef> {
    let name = NSString::from_str(attribute);
    let mut value: CFTypeRef = std::ptr::null();
    let err = unsafe {
        AXUIElementCopyAttributeValue(element, Retained::as_ptr(&name) as CFTypeRef, &mut value)
    };
    (err == 0 && !value.is_null()).then_some(value)
}

unsafe fn ax_string(element: AXUIElementRef, attribute: &str) -> Option<String> {
    let value = unsafe { ax_copy(element, attribute)? };
    let text = unsafe {
        (CFGetTypeID(value) == CFStringGetTypeID())
            .then(|| (*(value as *const NSString)).to_string())
    };
    unsafe { CFRelease(value) };
    text.filter(|t| !t.trim().is_empty())
}

unsafe fn window_title(pid: i32) -> Option<String> {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return None;
        }
        // A hung app must not hold the dictation up.
        AXUIElementSetMessagingTimeout(app, 0.2);
        let title = ax_copy(app, "AXFocusedWindow").and_then(|window| {
            let t = ax_string(window, "AXTitle");
            CFRelease(window);
            t
        });
        CFRelease(app);
        title
    }
}

unsafe fn selected_text() -> Option<String> {
    unsafe {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        AXUIElementSetMessagingTimeout(system, 0.2);
        let text = ax_copy(system, "AXFocusedUIElement").and_then(|focused| {
            let t = ax_string(focused, "AXSelectedText");
            CFRelease(focused);
            t
        });
        CFRelease(system);
        text
    }
}

// --- pasteboard and ⌘V ----------------------------------------------------

pub struct SystemPasteboard;

impl SystemPasteboard {
    fn general() -> *mut AnyObject {
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }
}

impl Pasteboard for SystemPasteboard {
    fn snapshot(&mut self) -> Snapshot {
        autoreleasepool(|_| unsafe {
            let board = Self::general();
            let items: *mut AnyObject = msg_send![board, pasteboardItems];
            if items.is_null() {
                return Vec::new();
            }
            let count: usize = msg_send![items, count];
            let mut out = Vec::with_capacity(count);
            for i in 0..count {
                let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
                let types: *mut AnyObject = msg_send![item, types];
                let n: usize = if types.is_null() { 0 } else { msg_send![types, count] };
                let mut entries = Vec::with_capacity(n);
                for j in 0..n {
                    let ty: *mut AnyObject = msg_send![types, objectAtIndex: j];
                    let data: *mut AnyObject = msg_send![item, dataForType: ty];
                    if data.is_null() {
                        continue;
                    }
                    let len: usize = msg_send![data, length];
                    let bytes: *const c_void = msg_send![data, bytes];
                    let vec = if len == 0 || bytes.is_null() {
                        Vec::new()
                    } else {
                        std::slice::from_raw_parts(bytes as *const u8, len).to_vec()
                    };
                    entries.push((ns_string(ty), vec));
                }
                out.push(entries);
            }
            out
        })
    }

    fn set_text(&mut self, text: &str) {
        autoreleasepool(|_| unsafe {
            let board = Self::general();
            let _: isize = msg_send![board, clearContents];
            let string = NSString::from_str(text);
            let ty = NSString::from_str(PLAIN_TEXT);
            let _: bool = msg_send![board, setString: &*string, forType: &*ty];
        })
    }

    fn restore(&mut self, snapshot: &Snapshot) {
        autoreleasepool(|_| unsafe {
            let board = Self::general();
            let _: isize = msg_send![board, clearContents];
            if snapshot.is_empty() {
                return;
            }
            let array: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            let mut keep: Vec<Retained<AnyObject>> = Vec::new();
            for entries in snapshot {
                let item: Option<Retained<AnyObject>> = msg_send![class!(NSPasteboardItem), new];
                let Some(item) = item else { continue };
                for (ty, bytes) in entries {
                    let ty = NSString::from_str(ty);
                    let data: *mut AnyObject = msg_send![
                        class!(NSData),
                        dataWithBytes: bytes.as_ptr() as *const c_void,
                        length: bytes.len()
                    ];
                    let _: bool = msg_send![&*item, setData: data, forType: &*ty];
                }
                let _: () = msg_send![array, addObject: &*item];
                keep.push(item);
            }
            let _: bool = msg_send![board, writeObjects: array];
        })
    }

    fn change_count(&mut self) -> i64 {
        let count: isize = unsafe { msg_send![Self::general(), changeCount] };
        count as i64
    }
}

pub struct SystemKeys;

impl PasteKeys for SystemKeys {
    fn can_paste(&self) -> bool {
        accessibility()
    }

    fn send_paste(&mut self) -> bool {
        // The V keycode is the ANSI position, which is V on the US and
        // Spanish layouts alike.
        unsafe {
            let source = CGEventSourceCreate(HID_SYSTEM_STATE);
            let down = CGEventCreateKeyboardEvent(source, keycode::V, true);
            let up = CGEventCreateKeyboardEvent(source, keycode::V, false);
            let ok = !down.is_null() && !up.is_null();
            if ok {
                CGEventSetFlags(down, FLAG_COMMAND);
                CGEventSetFlags(up, FLAG_COMMAND);
                CGEventPost(HID_EVENT_TAP, down);
                CGEventPost(HID_EVENT_TAP, up);
            }
            for e in [down, up, source] {
                if !e.is_null() {
                    CFRelease(e as CFTypeRef);
                }
            }
            ok
        }
    }
}

/// Copy a dictation from the window: text on the pasteboard, nothing else.
pub fn copy_text(text: &str) {
    SystemPasteboard.set_text(text);
}

/// Before pasting again from the window: hand the keyboard back to the app
/// that was in front, so ⌘V lands there and not in stt-md.
pub fn yield_focus() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, hide: std::ptr::null::<AnyObject>()];
    }
}
