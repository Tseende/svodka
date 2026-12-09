//! Capture a safe external text target at dictation start and paste only if it
//! and the clipboard are still unchanged when dictation completes.
use std::ffi::{c_char, c_void, CString};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const UTF8: u32 = 0x0800_0100;
const COMMAND_FLAG: u64 = 1 << 20;
const V_KEY: u16 = 9;
type CFRef = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: CFRef);
    fn CFEqual(a: CFRef, b: CFRef) -> bool;
    fn CFGetTypeID(value: CFRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithCString(allocator: CFRef, string: *const c_char, encoding: u32) -> CFRef;
    fn CFStringGetCString(string: CFRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
}
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateSystemWide() -> CFRef;
    fn AXUIElementSetMessagingTimeout(element: CFRef, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: CFRef, attribute: CFRef, value: *mut CFRef) -> i32;
    fn AXUIElementIsAttributeSettable(element: CFRef, attribute: CFRef, settable: *mut u8) -> i32;
    fn AXUIElementSetAttributeValue(element: CFRef, attribute: CFRef, value: CFRef) -> i32;
    fn AXUIElementGetPid(element: CFRef, pid: *mut i32) -> i32;
}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGRequestPostEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGEventCreateKeyboardEvent(source: CFRef, key: u16, down: bool) -> CFRef;
    fn CGEventSetFlags(event: CFRef, flags: u64);
    fn CGEventPostToPid(pid: i32, event: CFRef);
}

struct Owned(CFRef);
impl Owned {
    fn new(value: CFRef) -> Option<Self> {
        (!value.is_null()).then(|| Self(value))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

fn cf_string(name: &str) -> Option<Owned> {
    let name = CString::new(name).ok()?;
    Owned::new(unsafe { CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8) })
}
fn attribute(element: CFRef, name: &str) -> Option<Owned> {
    let key = cf_string(name)?;
    let mut value = std::ptr::null();
    if unsafe { AXUIElementCopyAttributeValue(element, key.0, &mut value) } == 0 {
        Owned::new(value)
    } else {
        None
    }
}
fn text_attribute(element: CFRef, name: &str) -> Option<String> {
    let value = attribute(element, name)?;
    if unsafe { CFGetTypeID(value.0) != CFStringGetTypeID() } {
        return None;
    }
    let mut buffer = [0i8; 96];
    if !unsafe { CFStringGetCString(value.0, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) } {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}
fn settable(element: CFRef, name: &str) -> bool {
    let Some(key) = cf_string(name) else { return false };
    let mut result = 0u8;
    unsafe { AXUIElementIsAttributeSettable(element, key.0, &mut result) == 0 && result != 0 }
}
fn focused_field(system: CFRef) -> Option<Owned> {
    let app = attribute(system, "AXFocusedApplication")?;
    let field = attribute(app.0, "AXFocusedUIElement")?;
    let mut pid = 0;
    if unsafe { AXUIElementGetPid(field.0, &mut pid) } != 0
        || pid <= 0
        || pid as u32 == std::process::id()
        || !matches!(
            text_attribute(field.0, "AXRole").as_deref(),
            Some("AXTextField" | "AXTextArea" | "AXComboBox")
        )
        || text_attribute(field.0, "AXSubrole").as_deref() == Some("AXSecureTextField")
        || !(settable(field.0, "AXValue") || settable(field.0, "AXSelectedText"))
    {
        return None;
    }
    Some(field)
}
pub fn request_permission() {
    if !permitted() {
        unsafe { CGRequestPostEventAccess(); }
    }
}

fn permitted() -> bool {
    unsafe { AXIsProcessTrusted() && CGPreflightPostEventAccess() }
}

/// Must remain on the thread that captured it; accessibility references are not Send.
pub struct PasteTarget {
    system: Owned,
    field: Owned,
}

/// Capture the focused, writable external field before recording starts.
pub fn capture() -> Result<PasteTarget, &'static str> {
    if !permitted() {
        return Err("permission");
    }
    let system = Owned::new(unsafe { AXUIElementCreateSystemWide() }).ok_or("skipped")?;
    unsafe {
        AXUIElementSetMessagingTimeout(system.0, 0.5);
    }
    let field = focused_field(system.0).ok_or("skipped")?;
    Ok(PasteTarget { system, field })
}

// Drain stdout concurrently so large clipboard contents cannot block the child.
fn clipboard() -> Option<Vec<u8>> {
    let mut child = Command::new("/usr/bin/pbpaste")
        .args(["-Prefer", "txt"])
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).ok().map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_millis(800);
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let bytes = reader.join().ok().flatten();
    if success {
        bytes
    } else {
        None
    }
}
fn normalized(bytes: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
        }
        result.push(bytes[i]);
        i += 1;
    }
    result
}
impl PasteTarget {
    /// Verify the copied transcript and target immediately before posting Cmd+V.
    pub fn complete(self, text: &str) -> &'static str {
        if !permitted() {
            return "permission";
        }
        if clipboard().map(|v| normalized(&v)) != Some(normalized(text.as_bytes())) {
            return "skipped";
        }
        let Some(current) = focused_field(self.system.0) else {
            return "skipped";
        };
        if !unsafe { CFEqual(self.field.0, current.0) } {
            return "skipped";
        }
        let mut pid = 0;
        if unsafe { AXUIElementGetPid(current.0, &mut pid) } != 0
            || pid <= 0
            || pid as u32 == std::process::id()
        {
            return "skipped";
        }
        // Native editors can replace the selected range directly, including an
        // empty selection at the caret. Other editors receive Cmd+V below.
        if settable(current.0, "AXSelectedText") {
            if let (Some(attribute), Some(value)) = (cf_string("AXSelectedText"), cf_string(text)) {
                if unsafe { AXUIElementSetAttributeValue(current.0, attribute.0, value.0) } == 0 {
                    return "pasted";
                }
            }
        }
        let Some(down) =
            Owned::new(unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), V_KEY, true) })
        else {
            return "skipped";
        };
        let Some(up) =
            Owned::new(unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), V_KEY, false) })
        else {
            return "skipped";
        };
        unsafe {
            for event in [&down, &up] {
                CGEventSetFlags(event.0, COMMAND_FLAG);
                CGEventPostToPid(pid, event.0);
            }
        }
        "pasted"
    }
}
