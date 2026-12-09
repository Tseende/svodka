//! Capture a Windows UI Automation target before dictation and revalidate it before paste.
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound, CF_UNICODETEXT,
};
use windows::Win32::System::Variant::{VariantClear, VT_BOOL};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, UIA_IsReadOnlyAttributeId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Field {
    window: HWND,
    runtime_id: Vec<i32>,
}

unsafe fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    let array = element.GetRuntimeId().ok()?;
    if array.is_null() {
        return None;
    }
    let result = (|| {
        let lo = SafeArrayGetLBound(array, 1).ok()?;
        let hi = SafeArrayGetUBound(array, 1).ok()?;
        if hi < lo || i64::from(hi) - i64::from(lo) > 1024 {
            return None;
        }
        let mut result = Vec::new();
        for index in lo..=hi {
            let mut value = 0i32;
            SafeArrayGetElement(array, &index, &mut value as *mut _ as *mut _).ok()?;
            result.push(value);
        }
        Some(result)
    })();
    let _ = SafeArrayDestroy(array);
    result
}
unsafe fn focused(automation: &IUIAutomation) -> Option<Field> {
    let window = GetForegroundWindow();
    if window.0.is_null() {
        return None;
    }
    let mut pid = 0;
    if GetWindowThreadProcessId(window, Some(&mut pid)) == 0 || pid == std::process::id() {
        return None;
    }
    let element = automation.GetFocusedElement().ok()?;
    if !element.CurrentIsEnabled().ok()?.as_bool()
        || !element.CurrentHasKeyboardFocus().ok()?.as_bool()
        || element.CurrentIsPassword().ok()?.as_bool()
    {
        return None;
    }
    if let Ok(value) = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
    {
        if value.CurrentIsReadOnly().ok()?.as_bool() {
            return None;
        }
    } else {
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let mut value = pattern
            .DocumentRange()
            .ok()?
            .GetAttributeValue(UIA_IsReadOnlyAttributeId)
            .ok()?;
        let is_writable = value.Anonymous.Anonymous.vt == VT_BOOL
            && value.Anonymous.Anonymous.Anonymous.boolVal.0 == 0;
        let _ = VariantClear(&mut value);
        if !is_writable {
            return None;
        }
    }
    let runtime_id = runtime_id(&element)?;
    if GetForegroundWindow() != window {
        return None;
    }
    Some(Field { window, runtime_id })
}
/// Kept on the capture thread for the lifetime of the COM apartment.
pub struct PasteTarget {
    automation: IUIAutomation,
    field: Field,
    _apartment: Apartment,
}
pub fn capture() -> Result<PasteTarget, &'static str> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| "skipped")?;
        let apartment = Apartment;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|_| "skipped")?;
        let field = focused(&automation).ok_or("skipped")?;
        Ok(PasteTarget {
            automation,
            field,
            _apartment: apartment,
        })
    }
}
unsafe fn clipboard() -> Option<String> {
    OpenClipboard(None).ok()?;
    let result = (|| {
        let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let memory = HGLOBAL(handle.0);
        let size = GlobalSize(memory) / 2;
        if size == 0 {
            return None;
        }
        let pointer = GlobalLock(memory) as *const u16;
        if pointer.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(pointer, size);
        let result = units
            .iter()
            .position(|&x| x == 0)
            .and_then(|end| String::from_utf16(&units[..end]).ok());
        let _ = GlobalUnlock(memory);
        result
    })();
    let _ = CloseClipboard();
    result
}
fn key(code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
impl PasteTarget {
    pub fn complete(self, text: &str) -> &'static str {
        unsafe {
            if clipboard().map(|s| s.replace("\r\n", "\n")) != Some(text.replace("\r\n", "\n")) {
                return "skipped";
            }
            // Short dictation can finish while the stop shortcut is still held.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while [0x10, 0x11, 0x12, 0x5b, 0x5c].iter().any(|key| GetAsyncKeyState(*key) < 0) {
                if std::time::Instant::now() >= deadline {
                    return "skipped";
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let Some(current) = focused(&self.automation) else {
                return "skipped";
            };
            if current.window != self.field.window || current.runtime_id != self.field.runtime_id {
                return "skipped";
            }
            let inputs = [
                key(0x11, KEYBD_EVENT_FLAGS(0)),
                key(0x56, KEYBD_EVENT_FLAGS(0)),
                key(0x56, KEYEVENTF_KEYUP),
                key(0x11, KEYEVENTF_KEYUP),
            ];
            if GetForegroundWindow() != current.window
                || SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) != inputs.len() as u32
            {
                return "skipped";
            }
            "pasted"
        }
    }
}
