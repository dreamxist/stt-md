//! What dictation asks of macOS: the key, the pasteboard, ⌘V, the app in
//! front and the three permissions.
//!
//! Straight to the C functions and to `objc_msgSend`, with no crate in
//! between: the handful of calls here are stable system API, and each crate
//! that wraps them would be one more thing to pin and to keep building.

use std::cell::Cell;
use std::ffi::c_void;
use std::process::Command as Process;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use parking_lot::Mutex;

use super::clipboard::{Item, Keystrokes, Pasteboard};
use super::hotkey::{Classifier, Command, Machine, RawEvent, TriggerKey};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CGEventRef = *mut c_void;
type AXUIElementRef = *const c_void;
type TapCallback = extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFStringRef;
    static kCFBooleanTrue: CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(run_loop: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRun();
    fn CFMachPortCreateRunLoopSource(allocator: *const c_void, port: CFMachPortRef, order: isize) -> CFRunLoopSourceRef;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> i32;

    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

const SESSION_EVENT_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const LISTEN_ONLY: u32 = 1;
const EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
const EVENT_KEY_DOWN: u32 = 10;
const EVENT_FLAGS_CHANGED: u32 = 12;
const EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const EVENT_TAP_DISABLED_BY_USER: u32 = 0xFFFF_FFFF;
const FIELD_KEYCODE: u32 = 9;
const FLAG_COMMAND: u64 = 0x10_0000;
const KEYCODE_V: u16 = 9;
/// How often the tap is tried again while Input Monitoring is not granted.
const TAP_RETRY: Duration = Duration::from_secs(5);
/// How long another app may take to answer an Accessibility question.
const AX_TIMEOUT_SECS: f32 = 0.3;

// --- the shortcut -----------------------------------------------------------

struct Tap {
    classifier: Classifier,
    machine: Arc<Mutex<Machine>>,
    on_command: Box<dyn Fn(Command)>,
    port: Cell<CFMachPortRef>,
    epoch: Instant,
}

/// The running shortcut. Only there to tell it that the app ended a
/// dictation by itself.
#[derive(Clone)]
pub struct Hotkey {
    machine: Arc<Mutex<Machine>>,
}

impl Hotkey {
    pub fn reset(&self) {
        self.machine.lock().reset();
    }
}

extern "C" fn tap_callback(_proxy: *mut c_void, kind: u32, event: CGEventRef, user_info: *mut c_void) -> CGEventRef {
    // SAFETY: `user_info` is the `Tap` leaked by `listen`, only ever touched
    // from the thread that runs this callback.
    let tap = unsafe { &mut *(user_info as *mut Tap) };
    let raw = match kind {
        // macOS turns a tap off when a callback is slow or the user is
        // typing a password; without this the shortcut would die for good.
        EVENT_TAP_DISABLED_BY_TIMEOUT | EVENT_TAP_DISABLED_BY_USER => {
            unsafe { CGEventTapEnable(tap.port.get(), true) };
            return event;
        }
        EVENT_FLAGS_CHANGED => RawEvent::FlagsChanged {
            keycode: unsafe { CGEventGetIntegerValueField(event, FIELD_KEYCODE) } as u16,
            flags: unsafe { CGEventGetFlags(event) },
        },
        EVENT_KEY_DOWN => {
            RawEvent::KeyDown { keycode: unsafe { CGEventGetIntegerValueField(event, FIELD_KEYCODE) } as u16 }
        }
        EVENT_LEFT_MOUSE_DOWN | EVENT_RIGHT_MOUSE_DOWN | EVENT_OTHER_MOUSE_DOWN => RawEvent::MouseDown,
        _ => return event,
    };
    if let Some(key) = tap.classifier.classify(raw) {
        let command = tap.machine.lock().on(key, tap.epoch.elapsed());
        if let Some(command) = command {
            (tap.on_command)(command);
        }
    }
    event
}

/// Listens for the dictation key on a thread of its own, for the life of
/// the app. `on_command` runs on that thread.
///
/// A listen-only tap: it sees the keys and cannot change or swallow them,
/// which is all a shortcut needs and only asks for Input Monitoring. Without
/// that permission the tap cannot be made; it is tried again every few
/// seconds, so granting it later needs no relaunch where macOS allows that.
pub fn listen(
    trigger: TriggerKey,
    tap: Duration,
    chord: Duration,
    on_command: impl Fn(Command) + Send + 'static,
) -> Hotkey {
    let machine = Arc::new(Mutex::new(Machine::new(tap, chord)));
    let hotkey = Hotkey { machine: machine.clone() };
    thread::spawn(move || {
        // Never freed: the tap lives as long as the app does.
        let state_ptr = Box::into_raw(Box::new(Tap {
            classifier: Classifier::new(trigger),
            machine,
            on_command: Box::new(on_command),
            port: Cell::new(std::ptr::null_mut()),
            epoch: Instant::now(),
        })) as *mut c_void;
        let events = [
            EVENT_FLAGS_CHANGED,
            EVENT_KEY_DOWN,
            EVENT_LEFT_MOUSE_DOWN,
            EVENT_RIGHT_MOUSE_DOWN,
            EVENT_OTHER_MOUSE_DOWN,
        ]
        .iter()
        .fold(0u64, |mask, kind| mask | 1 << kind);
        let mut asked = false;
        let port = loop {
            let port =
                unsafe { CGEventTapCreate(SESSION_EVENT_TAP, HEAD_INSERT, LISTEN_ONLY, events, tap_callback, state_ptr) };
            if !port.is_null() {
                break port;
            }
            if !asked {
                asked = true;
                eprintln!(
                    "[stt-md] dictation shortcut unavailable: Input Monitoring is not granted (trying again every {}s)",
                    TAP_RETRY.as_secs()
                );
                // Puts the app in the Input Monitoring list and shows the
                // system's own prompt, once.
                unsafe { CGRequestListenEventAccess() };
            }
            thread::sleep(TAP_RETRY);
        };
        unsafe {
            (*(state_ptr as *mut Tap)).port.set(port);
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
            CGEventTapEnable(port, true);
            println!("[stt-md] dictation shortcut {} listening", trigger.label());
            CFRunLoopRun();
        }
    });
    hotkey
}

// --- the pasteboard and ⌘V ---------------------------------------------------

const TYPE_TEXT: &str = "public.utf8-plain-text";
/// Clipboard managers leave alone what carries this type
/// (nspasteboard.org): a dictation is not something the user copied.
const TYPE_TRANSIENT: &str = "org.nspasteboard.TransientType";

pub struct SystemPasteboard;

fn general_pasteboard() -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

fn data_of(bytes: &[u8]) -> *mut AnyObject {
    unsafe { msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() as *const c_void, length: bytes.len()] }
}

impl Pasteboard for SystemPasteboard {
    fn snapshot(&self) -> Vec<Item> {
        autoreleasepool(|_| unsafe {
            let items: *mut AnyObject = msg_send![general_pasteboard(), pasteboardItems];
            if items.is_null() {
                return Vec::new();
            }
            let count: usize = msg_send![items, count];
            (0..count)
                .map(|i| {
                    let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
                    let types: *mut AnyObject = msg_send![item, types];
                    let n: usize = if types.is_null() { 0 } else { msg_send![types, count] };
                    (0..n)
                        .filter_map(|j| {
                            let kind: *mut NSString = msg_send![types, objectAtIndex: j];
                            let data: *mut AnyObject = msg_send![item, dataForType: kind];
                            if data.is_null() {
                                return None;
                            }
                            let len: usize = msg_send![data, length];
                            let bytes: *const c_void = msg_send![data, bytes];
                            let bytes = match len {
                                0 => Vec::new(),
                                _ => std::slice::from_raw_parts(bytes as *const u8, len).to_vec(),
                            };
                            Some(((*kind).to_string(), bytes))
                        })
                        .collect()
                })
                .collect()
        })
    }

    fn write_text(&self, text: &str) -> i64 {
        autoreleasepool(|_| unsafe {
            let board = general_pasteboard();
            let _: isize = msg_send![board, clearContents];
            let _: bool = msg_send![board, setString: &*NSString::from_str(text), forType: &*NSString::from_str(TYPE_TEXT)];
            let _: bool = msg_send![board, setData: data_of(&[]), forType: &*NSString::from_str(TYPE_TRANSIENT)];
            let count: isize = msg_send![board, changeCount];
            count as i64
        })
    }

    fn change_count(&self) -> i64 {
        let count: isize = unsafe { msg_send![general_pasteboard(), changeCount] };
        count as i64
    }

    fn restore(&self, items: &[Item]) {
        autoreleasepool(|_| unsafe {
            let board = general_pasteboard();
            let _: isize = msg_send![board, clearContents];
            if items.is_empty() {
                return;
            }
            let objects: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            for item in items {
                let object: *mut AnyObject = msg_send![class!(NSPasteboardItem), alloc];
                let object: *mut AnyObject = msg_send![object, init];
                for (kind, bytes) in item {
                    let _: bool = msg_send![object, setData: data_of(bytes), forType: &*NSString::from_str(kind)];
                }
                let _: () = msg_send![objects, addObject: object];
                // The array holds it now.
                let _: () = msg_send![object, release];
            }
            let _: bool = msg_send![board, writeObjects: objects];
        })
    }
}

pub struct SystemKeys;

impl Keystrokes for SystemKeys {
    fn allowed(&self) -> bool {
        unsafe { AXIsProcessTrusted() }
    }

    /// ⌘V by key position, which is V on every QWERTY layout, Spanish
    /// included.
    fn paste(&self) -> bool {
        unsafe {
            let down = CGEventCreateKeyboardEvent(std::ptr::null(), KEYCODE_V, true);
            let up = CGEventCreateKeyboardEvent(std::ptr::null(), KEYCODE_V, false);
            let made = !down.is_null() && !up.is_null();
            if made {
                // Set, not added to what is held: a Shift still down from
                // the user's hand must not turn this into ⇧⌘V.
                CGEventSetFlags(down, FLAG_COMMAND);
                CGEventSetFlags(up, FLAG_COMMAND);
                CGEventPost(SESSION_EVENT_TAP, down);
                CGEventPost(SESSION_EVENT_TAP, up);
            }
            for event in [down, up] {
                if !event.is_null() {
                    CFRelease(event);
                }
            }
            made
        }
    }
}

// --- the app in front --------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontApp {
    pub name: String,
    pub bundle_id: String,
    pub pid: i32,
}

unsafe fn string_of(ns: *mut NSString) -> String {
    if ns.is_null() { String::new() } else { unsafe { (*ns).to_string() } }
}

/// The app that has the keyboard. Call from the main thread: AppKit keeps
/// this up to date from the main run loop.
pub fn frontmost_app() -> Option<FrontApp> {
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let name: *mut NSString = msg_send![app, localizedName];
        let bundle_id: *mut NSString = msg_send![app, bundleIdentifier];
        let pid: i32 = msg_send![app, processIdentifier];
        Some(FrontApp { name: string_of(name), bundle_id: string_of(bundle_id), pid })
    })
}

/// Brings a running app to the front by bundle identifier. `false` when it
/// is not running.
pub fn activate(bundle_id: &str) -> bool {
    autoreleasepool(|_| unsafe {
        let apps: *mut AnyObject = msg_send![
            class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: &*NSString::from_str(bundle_id)
        ];
        let count: usize = if apps.is_null() { 0 } else { msg_send![apps, count] };
        if count == 0 {
            return false;
        }
        let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
        // NSApplicationActivateIgnoringOtherApps
        let activated: bool = msg_send![app, activateWithOptions: 2usize];
        activated
    })
}

/// An attribute of an Accessibility element; the caller releases it.
unsafe fn ax_value(element: AXUIElementRef, attribute: &str) -> Option<CFTypeRef> {
    let attribute = NSString::from_str(attribute);
    let mut value: CFTypeRef = std::ptr::null();
    // NSString and CFString are the same object.
    let name = &*attribute as *const NSString as CFStringRef;
    let error = unsafe { AXUIElementCopyAttributeValue(element, name, &mut value) };
    (error == 0 && !value.is_null()).then_some(value)
}

unsafe fn ax_string(element: AXUIElementRef, attribute: &str) -> Option<String> {
    unsafe {
        let value = ax_value(element, attribute)?;
        let text = (CFGetTypeID(value) == CFStringGetTypeID()).then(|| (*(value as *const NSString)).to_string());
        CFRelease(value);
        text.filter(|t| !t.trim().is_empty())
    }
}

/// Title of the focused window of the app with this pid. `None` without
/// the Accessibility permission, or when the app does not answer in time.
pub fn window_title(pid: i32) -> Option<String> {
    autoreleasepool(|_| unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return None;
        }
        AXUIElementSetMessagingTimeout(app, AX_TIMEOUT_SECS);
        let title = ax_value(app, "AXFocusedWindow").and_then(|window| {
            let title = ax_string(window, "AXTitle");
            CFRelease(window);
            title
        });
        CFRelease(app);
        title
    })
}

/// The text selected in whatever has the keyboard focus.
pub fn selected_text() -> Option<String> {
    autoreleasepool(|_| unsafe {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        AXUIElementSetMessagingTimeout(system, AX_TIMEOUT_SECS);
        let text = ax_value(system, "AXFocusedUIElement").and_then(|focused| {
            let text = ax_string(focused, "AXSelectedText");
            CFRelease(focused);
            text
        });
        CFRelease(system);
        text
    })
}

// --- permissions -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Granted,
    Denied,
    /// macOS has not asked yet; the app is not in the list in Settings.
    NotAsked,
}

impl Grant {
    pub fn word(self) -> &'static str {
        match self {
            Self::Granted => "ok",
            Self::Denied => "falta",
            Self::NotAsked => "sin_pedir",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Microphone,
    Accessibility,
    InputMonitoring,
}

impl Permission {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "mic" => Some(Self::Microphone),
            "accessibility" => Some(Self::Accessibility),
            "input" => Some(Self::InputMonitoring),
            _ => None,
        }
    }

    pub fn state(self) -> Grant {
        match self {
            Self::Microphone => autoreleasepool(|_| {
                // AVMediaTypeAudio
                let status: isize = unsafe {
                    msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*NSString::from_str("soun")]
                };
                match status {
                    3 => Grant::Granted,
                    0 => Grant::NotAsked,
                    _ => Grant::Denied,
                }
            }),
            // Neither API tells "never asked" from "refused".
            Self::Accessibility => match unsafe { AXIsProcessTrusted() } {
                true => Grant::Granted,
                false => Grant::Denied,
            },
            Self::InputMonitoring => match unsafe { CGPreflightListenEventAccess() } {
                true => Grant::Granted,
                false => Grant::Denied,
            },
        }
    }

    /// Opens the pane of System Settings where this permission is granted,
    /// after asking macOS to list the app there if it never did.
    pub fn open_settings(self) {
        let pane = match self {
            Self::Microphone => "Privacy_Microphone",
            Self::Accessibility => {
                autoreleasepool(|_| unsafe {
                    let options: *mut AnyObject = msg_send![
                        class!(NSDictionary),
                        dictionaryWithObject: kCFBooleanTrue as *mut AnyObject,
                        forKey: kAXTrustedCheckOptionPrompt as *mut AnyObject
                    ];
                    AXIsProcessTrustedWithOptions(options as CFTypeRef);
                });
                "Privacy_Accessibility"
            }
            Self::InputMonitoring => {
                unsafe { CGRequestListenEventAccess() };
                "Privacy_ListenEvent"
            }
        };
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
        if let Err(e) = Process::new("open").arg(&url).status() {
            eprintln!("[stt-md] could not open System Settings: {e}");
        }
    }
}
