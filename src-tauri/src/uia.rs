//! Windows text-field access through UI Automation: the counterpart of `ax.rs`.
//! Also the Win32 pieces the host needs (the app in front, the pointer, the
//! display scale) and the Windows replacement ladder.
//!
//! Units: UI Automation and Win32 report physical pixels; everything leaving
//! this file is in logical points (pixels divided by the scale of the monitor
//! the point is on), which is what the overlay windows are placed in.
//!
//! Threads: every UI Automation call runs on a multithreaded-apartment thread
//! (the host loop, or a short-lived worker for a replacement), never on the UI
//! thread, so a slow or hung app cannot freeze GSpot's windows.

#![cfg(windows)]

use crate::apply::{ApplyResult, Method};
use crate::geom::Rect;
use crate::textmap::{provider_units, slice_utf16, splice_utf16};
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use clipboard_win::{formats::{CF_BITMAP, CF_DIB, CF_ENHMETAFILE, CF_GDIOBJLAST, CF_HDROP, CF_LOCALE, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_UNICODETEXT}, raw};
use windows::core::{Interface, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::DataExchange::SetClipboardData;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Graphics::Gdi::{ClientToScreen, CombineRgn, CopyEnhMetaFileW, CreateRectRgn, DeleteEnhMetaFile, DeleteObject, MonitorFromPoint, SetWindowRgn, HENHMETAFILE, MONITOR_DEFAULTTONEAREST, RGN_OR};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BOOL};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_IsReadOnlyAttributeId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_LBUTTON, VK_RBUTTON, VK_V};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetWindowRect, GetWindowThreadProcessId, SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, SetWindowsHookExW, TranslateMessage, GA_ROOT, GUITHREADINFO, MSG, SMTO_ABORTIFHUNG, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_RBUTTONDOWN,
};

/// Text-unit conventions a provider may use for `TextUnit_Character`; found
/// per element by probing (see `detect_mode`).
const MODE_UNKNOWN: u8 = 0;
const MODE_UTF16: u8 = 1;
const MODE_CRLF_ONE: u8 = 2;
const MODE_CODEPOINT: u8 = 3;
const MODE_CRLF_ONE_CODEPOINT: u8 = 4;

fn mode_flags(mode: u8) -> (bool, bool) {
    match mode {
        MODE_CRLF_ONE => (true, false),
        MODE_CODEPOINT => (false, true),
        MODE_CRLF_ONE_CODEPOINT => (true, true),
        _ => (false, false),
    }
}

/// Start COM on this thread in the multithreaded apartment (no-op if it already is).
fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn hwnd_of(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

/// Scale (1.0 = 96 DPI) of the monitor nearest a physical point.
fn scale_at(x: i32, y: i32) -> f64 {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
            dx as f64 / 96.0
        } else {
            1.0
        }
    }
}

/// A physical-pixel rectangle in logical points (scale of the monitor under its top-left corner).
fn logical(x: f64, y: f64, w: f64, h: f64) -> Rect {
    let s = scale_at(x.round() as i32, y.round() as i32);
    Rect { x: x / s, y: y / s, w: w / s, h: h / s }
}

fn logical_rect(r: RECT) -> Rect {
    logical(r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64)
}

/// The values of a one-dimensional SAFEARRAY (destroyed afterwards).
unsafe fn take_safearray<T: Copy>(psa: *mut SAFEARRAY) -> Vec<T> {
    if psa.is_null() {
        return vec![];
    }
    let mut out = Vec::new();
    unsafe {
        let lb = SafeArrayGetLBound(psa, 1).unwrap_or(0);
        let ub = SafeArrayGetUBound(psa, 1).unwrap_or(-1);
        let n = (ub - lb + 1).max(0) as usize;
        let mut data: *mut c_void = std::ptr::null_mut();
        if n > 0 && SafeArrayAccessData(psa, &mut data).is_ok() && !data.is_null() {
            out = std::slice::from_raw_parts(data as *const T, n).to_vec();
            let _ = SafeArrayUnaccessData(psa);
        }
        let _ = SafeArrayDestroy(psa);
    }
    out
}

/// Whether this process may read other apps' text. UI Automation needs no grant on Windows.
pub fn is_trusted() -> bool {
    true
}

pub fn prompt_trust() -> bool {
    true
}

/// Window class name of a native window.
fn class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `(exe file name in lower case, display name)` for a process, cached by pid.
fn process_names(pid: u32) -> (String, String) {
    static CACHE: Mutex<Option<HashMap<u32, (String, String)>>> = Mutex::new(None);
    if let Some(v) = CACHE.lock().unwrap().as_ref().and_then(|m| m.get(&pid).cloned()) {
        return v;
    }
    let path = unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut buf = vec![0u16; 1024];
                let mut size = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size).is_ok();
                let _ = CloseHandle(h);
                if ok {
                    String::from_utf16_lossy(&buf[..size as usize])
                } else {
                    String::new()
                }
            }
            Err(_) => String::new(),
        }
    };
    let file = path.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    let exe = file.to_lowercase();
    let name = file_description(&path).unwrap_or_else(|| {
        let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(&file);
        let mut c = stem.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    });
    let v = (exe, name);
    let mut g = CACHE.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 128 {
        m.clear();
    }
    m.insert(pid, v.clone());
    v
}

/// The FileDescription in an exe's version resource ("Notepad", "Microsoft Edge").
fn file_description(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr() as *mut c_void).ok()?;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let tr: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
        let mut keys = Vec::new();
        if VerQueryValueW(data.as_ptr() as *const c_void, PCWSTR(tr.as_ptr()), &mut ptr, &mut len).as_bool() && len >= 4 && !ptr.is_null() {
            let lang = *(ptr as *const u16);
            let cp = *(ptr as *const u16).add(1);
            keys.push(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
        }
        keys.push("\\StringFileInfo\\040904b0\\FileDescription".into());
        keys.push("\\StringFileInfo\\040904e4\\FileDescription".into());
        for key in keys {
            let k: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
            let mut p: *mut c_void = std::ptr::null_mut();
            let mut n = 0u32;
            if VerQueryValueW(data.as_ptr() as *const c_void, PCWSTR(k.as_ptr()), &mut p, &mut n).as_bool() && n > 1 && !p.is_null() {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, n as usize));
                let s = s.trim_end_matches('\0').trim().to_string();
                if !s.is_empty() && s.len() <= 80 {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Frontmost application as `(pid, exe file name, display name)`.
pub fn frontmost_app() -> Option<(i32, String, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let (mut exe, name) = process_names(pid);
        // A classic console window is a terminal whatever program runs in it
        // (its window reports that program's process, not conhost.exe).
        if class_name(hwnd) == "ConsoleWindowClass" {
            exe = "conhost.exe".to_string();
        }
        Some((pid as i32, exe, name))
    }
}

/// The foreground window handle (0 when none).
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// Bring a window to the front. Windows allows it while this process owns the foreground.
pub fn set_foreground(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    unsafe { SetForegroundWindow(hwnd_of(h)).as_bool() }
}

/// Give an overlay window the shape of `rects` (window-local physical pixels).
/// Outside the shape nothing is drawn and the pointer reaches the window below,
/// which is how the underline layer stays click-through on Windows: the usual
/// WS_EX_LAYERED route hides a WebView2 window. Skips the call when unchanged.
pub fn set_window_shape(h: isize, rects: &[(i32, i32, i32, i32)]) {
    static LAST: Mutex<Option<HashMap<isize, Vec<(i32, i32, i32, i32)>>>> = Mutex::new(None);
    if h == 0 {
        return;
    }
    {
        let mut g = LAST.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        if m.get(&h).map(|v| v.as_slice() == rects).unwrap_or(false) {
            return;
        }
        m.insert(h, rects.to_vec());
    }
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        for &(x, y, w, hh) in rects {
            if w <= 0 || hh <= 0 {
                continue;
            }
            let r = CreateRectRgn(x, y, x + w, y + hh);
            CombineRgn(Some(rgn), Some(rgn), Some(r), RGN_OR);
            let _ = DeleteObject(r.into());
        }
        // The window owns the region from here on.
        SetWindowRgn(hwnd_of(h), Some(rgn), true);
    }
}

/// Pointer position in logical points.
pub fn mouse_location() -> Option<(f64, f64)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? };
    let s = scale_at(p.x, p.y);
    Some((p.x as f64 / s, p.y as f64 / s))
}

/// Is the left or right mouse button down?
pub fn mouse_down() -> bool {
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0 }
}

/// Button presses that the low-level mouse hook counted.
static HOOK_PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "system" fn count_presses(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
        HOOK_PRESSES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// A low-level mouse hook on a thread of its own (the hook needs a message loop) counts each
/// button press. It only counts: it reads no position and blocks nothing.
fn start_press_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("mouse-presses".into()).spawn(|| unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).ok().map(|m| HINSTANCE(m.0));
            match SetWindowsHookExW(WH_MOUSE_LL, Some(count_presses), module, 0) {
                Ok(_) => {
                    let mut msg = MSG::default();
                    loop {
                        let r = GetMessageW(&mut msg, None, 0, 0).0;
                        if r == 0 || r == -1 {
                            break;
                        }
                        let _ = TranslateMessage(&msg);
                        let _ = DispatchMessageW(&msg);
                    }
                }
                Err(e) => log::warn!("mouse hook not set ({e}); presses come from GetAsyncKeyState only"),
            }
        });
    });
}

/// Button presses seen so far. A low-level mouse hook counts them (blind test row 12: the panel
/// folds on a click in another app). GetAsyncKeyState's "pressed since the last call" bit stays as
/// a second source; it missed quick clicks, because other programs read and clear it. Only the
/// change of the total matters to the callers (hover.rs).
pub fn mouse_presses() -> u64 {
    start_press_hook();
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let new = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) & 1) as u64 + (GetAsyncKeyState(VK_RBUTTON.0 as i32) & 1) as u64 };
    SEEN.fetch_add(new, std::sync::atomic::Ordering::SeqCst) + new + HOOK_PRESSES.load(std::sync::atomic::Ordering::SeqCst)
}

/// The Windows harness clicks by itself (tests/e2e/windows/e2e.ps1).
pub fn post_click(_: f64, _: f64) -> bool {
    false
}

/// Move the pointer (logical points). Debug-probe only: lets the e2e harness hover an underline.
pub fn post_mouse_move(x: f64, y: f64) -> bool {
    let s = scale_at(x.round() as i32, y.round() as i32);
    unsafe { SetCursorPos((x * s).round() as i32, (y * s).round() as i32).is_ok() }
}

/// Finds the focused text field of the app in front. Lives on the host thread.
pub struct Watcher {
    auto: Option<IUIAutomation>,
    /// The element found last tick: reused while focus stays on it, so its
    /// patterns, unit probe and last text carry over between ticks.
    last: std::cell::RefCell<Option<(Element, String)>>,
}

impl Watcher {
    pub fn new() -> Watcher {
        com_init();
        let auto: Option<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
        if let Some(a2) = auto.as_ref().and_then(|a| a.cast::<IUIAutomation2>().ok()) {
            // A hung app must not stall the loop for UI Automation's 20 s default.
            unsafe {
                let _ = a2.SetConnectionTimeout(1500);
                let _ = a2.SetTransactionTimeout(1000);
            }
        }
        if auto.is_none() {
            log::error!("UI Automation is not available");
        }
        Watcher { auto, last: std::cell::RefCell::new(None) }
    }

    /// The focused editable text element of another process, with its role.
    pub fn focused_editable(&self) -> Option<(Element, String)> {
        let auto = self.auto.as_ref()?;
        unsafe {
            let el = auto.GetFocusedElement().ok()?;
            let pid = el.CurrentProcessId().ok()?;
            if pid <= 0 || pid as u32 == std::process::id() {
                return None;
            }
            if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
                return None;
            }
            let ct = el.CurrentControlType().ok()?;
            let tp: Option<IUIAutomationTextPattern> = el.GetCurrentPatternAs(UIA_TextPatternId).ok();
            let vp: Option<IUIAutomationValuePattern> = el.GetCurrentPatternAs(UIA_ValuePatternId).ok();
            if vp.as_ref().and_then(|v| v.CurrentIsReadOnly().ok()).map(|b| b.as_bool()).unwrap_or(false) {
                return None;
            }
            let role = if ct == UIA_EditControlTypeId {
                "Edit"
            } else if ct == UIA_DocumentControlTypeId {
                "Document"
            } else {
                "Text"
            };
            match (&tp, &vp) {
                (None, None) => return None,
                // A text-only element that is not an edit box: editable only when it says so.
                (Some(t), None) if role != "Edit" && text_read_only(t).unwrap_or(role != "Document") => return None,
                (None, Some(_)) if role != "Edit" => return None,
                _ => {}
            }
            let runtime_id: Vec<i32> = el.GetRuntimeId().map(|p| take_safearray::<i32>(p)).unwrap_or_default();
            if let Some((cached, role)) = self.last.borrow().as_ref() {
                if cached.0.pid == pid && !runtime_id.is_empty() && cached.0.runtime_id == runtime_id {
                    return Some((cached.clone(), role.clone()));
                }
            }
            let native = el.CurrentNativeWindowHandle().map(|h| h.0 as isize).unwrap_or(0);
            let top = {
                let fg = GetForegroundWindow();
                if !fg.0.is_null() {
                    fg.0 as isize
                } else if native != 0 {
                    GetAncestor(hwnd_of(native), GA_ROOT).0 as isize
                } else {
                    0
                }
            };
            let class = class_name(hwnd_of(native));
            log::info!("focused field: pid {pid}, class {class:?}, role {role}, text pattern {}, value pattern {}", tp.is_some(), vp.is_some());
            let inner = Inner { el, tp, vp, pid, runtime_id, native, top, class, mode: AtomicU8::new(MODE_UNKNOWN), last_text: Mutex::new(String::new()), google_docs: AtomicBool::new(false) };
            let found = (Element(Arc::new(inner)), role.to_string());
            found.0 .0.google_docs.store(self.in_google_docs(&found.0), Ordering::Relaxed);
            *self.last.borrow_mut() = Some(found.clone());
            Some(found)
        }
    }

    /// Is this the typing box of a Google Docs document? Chrome, Edge and the other Chromium browsers, and
    /// Firefox, answer the page address as the value of the page element, whatever the language. The
    /// typing box of Docs sits in a frame without a web address, so the nearest web address above it
    /// counts. An ordinary box is in the page itself: no page element of a frame between it and that
    /// address (measured with the Find box of Docs, in Edge, December 2026).
    fn in_google_docs(&self, el: &Element) -> bool {
        let Some(walker) = self.auto.as_ref().and_then(|a| unsafe { a.RawViewWalker() }.ok()) else { return false };
        let mut at = el.0.el.clone();
        let mut in_frame = false;
        for _ in 0..100 {
            let Ok(parent) = (unsafe { walker.GetParentElement(&at) }) else { return false };
            at = parent;
            let value = unsafe { at.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentValue()) };
            let address = value.map(|v| v.to_string()).unwrap_or_default();
            if address.starts_with("https://") || address.starts_with("http://") {
                let page = address.split(['?', '#']).next().unwrap_or_default();
                return in_frame && page.strip_prefix("https://docs.google.com/").is_some_and(|path| path.split('/').any(|part| part == "document"));
            }
            in_frame |= unsafe { at.CurrentControlType() }.is_ok_and(|ct| ct == UIA_DocumentControlTypeId);
        }
        false
    }
}

/// The document's IsReadOnly text attribute, when the provider answers it.
unsafe fn text_read_only(tp: &IUIAutomationTextPattern) -> Option<bool> {
    unsafe {
        let doc = tp.DocumentRange().ok()?;
        let mut v: VARIANT = doc.GetAttributeValue(UIA_IsReadOnlyAttributeId).ok()?;
        let out = if v.Anonymous.Anonymous.vt == VT_BOOL { Some(v.Anonymous.Anonymous.Anonymous.boolVal.0 != 0) } else { None };
        let _ = VariantClear(&mut v);
        out
    }
}

struct Inner {
    el: IUIAutomationElement,
    tp: Option<IUIAutomationTextPattern>,
    vp: Option<IUIAutomationValuePattern>,
    pid: i32,
    runtime_id: Vec<i32>,
    /// The element's own native window (0 for web content).
    native: isize,
    /// The top-level window it lives in (brought to the front before a paste).
    top: isize,
    class: String,
    /// How the provider counts characters (MODE_*), probed once per element.
    mode: AtomicU8,
    /// The last text read, for turning UTF-16 offsets into provider units.
    last_text: Mutex<String>,
    /// The typing box of a Google Docs document: what it reads as is never the page.
    google_docs: AtomicBool,
}

/// A focused text element in another app.
#[derive(Clone)]
pub struct Element(Arc<Inner>);

// UI Automation client objects are free-threaded, and GSpot only touches them
// from multithreaded-apartment threads (see the module comment).
unsafe impl Send for Element {}
unsafe impl Sync for Element {}

impl std::fmt::Debug for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Element(pid {}, {:?}, class {:?})", self.0.pid, self.0.runtime_id, self.0.class)
    }
}

impl Element {
    pub fn pid(&self) -> i32 {
        self.0.pid
    }

    pub fn same_as(&self, other: &Element) -> bool {
        self.0.pid == other.0.pid && !self.0.runtime_id.is_empty() && self.0.runtime_id == other.0.runtime_id
    }

    pub fn identity_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.0.runtime_id.hash(&mut h);
        h.finish()
    }

    /// A classic Win32 edit control (not rich edit): its own messages answer
    /// selection and layout when UI Automation has no text pattern for it.
    fn is_classic_edit(&self) -> bool {
        self.0.native != 0 && self.0.class.eq_ignore_ascii_case("edit")
    }

    pub fn frame(&self) -> Option<Rect> {
        let r = unsafe { self.0.el.CurrentBoundingRectangle().ok()? };
        let rect = logical_rect(r);
        (!rect.is_empty()).then_some(rect)
    }

    fn doc_range(&self) -> Option<IUIAutomationTextRange> {
        unsafe { self.0.tp.as_ref()?.DocumentRange().ok() }
    }

    /// A text range `start_u..start_u+len_u` in the provider's own character units.
    fn range_units(&self, start_u: usize, len_u: usize) -> Option<IUIAutomationTextRange> {
        let doc = self.doc_range()?;
        unsafe {
            let r = doc.Clone().ok()?;
            if start_u > 0 {
                let moved = r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, start_u as i32).ok()?;
                if moved != start_u as i32 {
                    return None;
                }
            }
            r.MoveEndpointByRange(TextPatternRangeEndpoint_End, &r, TextPatternRangeEndpoint_Start).ok()?;
            if len_u > 0 {
                r.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, len_u as i32).ok()?;
            }
            Some(r)
        }
    }

    /// The range for a UTF-16 span of `text`, using the probed unit convention.
    fn range_utf16(&self, text: &str, loc: usize, len: usize) -> Option<IUIAutomationTextRange> {
        let (crlf, cp) = mode_flags(self.0.mode.load(Ordering::Relaxed));
        let s = provider_units(text, loc, crlf, cp);
        let e = provider_units(text, loc + len, crlf, cp);
        self.range_units(s, e.saturating_sub(s))
    }

    /// Find how this provider counts characters: probe the character right
    /// after the first CR LF or astral character under each convention.
    fn detect_mode(&self, text: &str) {
        if self.0.mode.load(Ordering::Relaxed) != MODE_UNKNOWN || self.0.tp.is_none() {
            return;
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut probe = None;
        let mut i = 0usize;
        for ch in text.chars() {
            let l = ch.len_utf16();
            let after = i + l;
            let special = l == 2 || (ch == '\n' && i > 0 && units[i - 1] == '\r' as u16);
            if special && after < units.len() {
                probe = Some(after);
                break;
            }
            i = after;
        }
        let Some(at) = probe else { return };
        let want = slice_utf16(text, at, at + 1);
        for mode in [MODE_UTF16, MODE_CRLF_ONE, MODE_CODEPOINT, MODE_CRLF_ONE_CODEPOINT] {
            let (crlf, cp) = mode_flags(mode);
            let s = provider_units(text, at, crlf, cp);
            if let Some(r) = self.range_units(s, 1) {
                if unsafe { r.GetText(-1) }.map(|b| b.to_string()).ok().as_deref() == Some(want.as_str()) {
                    self.0.mode.store(mode, Ordering::Relaxed);
                    log::info!("text units for {}: mode {mode}", self.0.class);
                    return;
                }
            }
        }
        self.0.mode.store(MODE_UTF16, Ordering::Relaxed);
    }
}

/// The whole text of the field.
pub fn text(el: &Element) -> Option<String> {
    // Google Docs draws its text. Its typing box answers its label ("Document content") or what was
    // copied last: a tool would work on text that is not there, and Replace would write into the box
    // and report success. So the document is read only through the highlight.
    if el.0.google_docs.load(Ordering::Relaxed) {
        return Some(String::new());
    }
    let t = match el.doc_range() {
        Some(doc) => unsafe { doc.GetText(-1).ok()?.to_string() },
        None => unsafe { el.0.vp.as_ref()?.CurrentValue().ok()?.to_string() },
    };
    // The empty typing box of a page that draws its text (Google Docs) can answer placeholder characters.
    let t = if t.chars().all(|c| c.is_whitespace() || matches!(c, '\u{200B}' | '\u{FFFC}')) { String::new() } else { t };
    el.detect_mode(&t);
    *el.0.last_text.lock().unwrap() = t.clone();
    Some(t)
}

/// `(location, length)` of the selection in UTF-16 units of `text(el)`.
pub fn selection(el: &Element) -> Option<(usize, usize)> {
    selection_uia(el).or_else(|| if el.is_classic_edit() { edit_selection(el.0.native) } else { None })
}

fn selection_uia(el: &Element) -> Option<(usize, usize)> {
    let tp = el.0.tp.as_ref()?;
    unsafe {
        let sel = tp.GetSelection().ok()?;
        if sel.Length().ok()? < 1 {
            return None;
        }
        let r = sel.GetElement(0).ok()?;
        let before = tp.DocumentRange().ok()?;
        before.MoveEndpointByRange(TextPatternRangeEndpoint_End, &r, TextPatternRangeEndpoint_Start).ok()?;
        let start = before.GetText(-1).ok()?.to_string().encode_utf16().count();
        let len = r.GetText(-1).ok()?.to_string().encode_utf16().count();
        Some((start, len))
    }
}

/// The element's frame clipped to its top-level window.
pub fn visible_frame(el: &Element, frame: Rect) -> Rect {
    let mut vis = frame;
    if el.0.top != 0 {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(hwnd_of(el.0.top), &mut r) }.is_ok() {
            if let Some(i) = vis.intersect(&logical_rect(r)) {
                vis = i;
            }
        }
    }
    vis
}

/// Screen rects (one per visual line) for a UTF-16 range of the last text read.
pub fn rects_for_range(el: &Element, loc: usize, len: usize) -> Vec<Rect> {
    if len == 0 {
        return vec![];
    }
    let text = el.0.last_text.lock().unwrap().clone();
    let from_uia: Vec<Rect> = match el.range_utf16(&text, loc, len) {
        Some(r) => {
            let nums: Vec<f64> = unsafe { r.GetBoundingRectangles().map(|p| take_safearray::<f64>(p)).unwrap_or_default() };
            nums.chunks_exact(4).map(|c| logical(c[0], c[1], c[2], c[3])).filter(|r| !r.is_empty()).collect()
        }
        None => vec![],
    };
    if from_uia.is_empty() && el.is_classic_edit() {
        return edit_rects(el.0.native, text.encode_utf16().count(), loc, len);
    }
    from_uia
}

// Classic Win32 edit control messages (winuser.h). The system marshals these
// across processes; each answer is a plain value, no pointers.
const EM_GETSEL: u32 = 0x00B0;
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_LINELENGTH: u32 = 0x00C1;
const EM_LINEFROMCHAR: u32 = 0x00C9;
const EM_POSFROMCHAR: u32 = 0x00D6;

/// The selection of a classic edit control (its own character indexes, which
/// are the UTF-16 units of its text, CR LF counted as two).
fn edit_selection(h: isize) -> Option<(usize, usize)> {
    let r = send_message(h, EM_GETSEL, 0, 0)? as isize;
    if r == -1 {
        return None; // 64K or more: the packed answer cannot say
    }
    let (start, end) = ((r & 0xFFFF) as usize, ((r >> 16) & 0xFFFF) as usize);
    (end >= start).then_some((start, end - start))
}

/// Client position of character `i` of a classic edit control (None past the end).
fn edit_pos(h: isize, i: usize) -> Option<(i32, i32)> {
    let r = send_message(h, EM_POSFROMCHAR, i, 0)? as isize;
    if r == -1 {
        return None;
    }
    Some(((r & 0xFFFF) as u16 as i16 as i32, ((r >> 16) & 0xFFFF) as u16 as i16 as i32))
}

/// Screen rects (one per line) for characters `loc..loc+len` of a classic edit
/// control, from the control's own layout: for fields whose UI Automation
/// provider has no text pattern (classic Notepad on Windows Server 2022/2025).
fn edit_rects(h: isize, text_len: usize, loc: usize, len: usize) -> Vec<Rect> {
    if h == 0 || len == 0 || loc + len > text_len {
        return vec![];
    }
    let line_of = |i: usize| send_message(h, EM_LINEFROMCHAR, i, 0);
    let lines = send_message(h, EM_GETLINECOUNT, 0, 0).unwrap_or(1).max(1);
    let line_top = |l: usize| -> Option<i32> { edit_pos(h, send_message(h, EM_LINEINDEX, l, 0)?).map(|p| p.1) };
    // Line height: the distance between two neighbouring lines, else the caret's height,
    // else the client height of a small one-line field. Classic Notepad with one line has a
    // tall client area: its height put the underline 20-29 px below the words (row 21).
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd_of(h), &mut client) };
    let lh = if lines > 1 {
        match (line_top(0), line_top(1)) {
            (Some(a), Some(b)) if b > a => b - a,
            _ => 16,
        }
    } else {
        caret_height(h).unwrap_or_else(|| (client.bottom - client.top).clamp(8, 22))
    };
    let (Some(first), Some(last)) = (line_of(loc), line_of(loc + len - 1)) else { return vec![] };
    let mut out = Vec::new();
    for l in first..=last.min(first + 50) {
        let Some(ls) = send_message(h, EM_LINEINDEX, l, 0) else { continue };
        let ll = send_message(h, EM_LINELENGTH, ls, 0).unwrap_or(0);
        let (s, e) = (loc.max(ls), (loc + len).min(ls + ll));
        if e <= s {
            continue;
        }
        let Some((x0, y0)) = edit_pos(h, s) else { continue };
        // Right edge: where the next character starts on this line; else the last
        // character's start plus the average width of the span.
        let x1 = match edit_pos(h, e) {
            Some((x, y)) if y == y0 && x > x0 => x,
            _ => {
                let lx = edit_pos(h, e - 1).map(|p| p.0).unwrap_or(x0);
                let avg = if e - s > 1 { ((lx - x0) as f64 / (e - s - 1) as f64).round() as i32 } else { 8 };
                lx + avg.max(4)
            }
        };
        let mut p = POINT { x: x0, y: y0 };
        if !unsafe { ClientToScreen(hwnd_of(h), &mut p) }.as_bool() {
            continue;
        }
        let r = logical(p.x as f64, p.y as f64, (x1 - x0) as f64, lh as f64);
        if !r.is_empty() {
            out.push(r);
        }
    }
    out
}

/// The last caret height seen in each classic edit control (the caret leaves the control
/// while the GSpot panel is in front, and the underline must not jump then).
static CARET_H: Mutex<Option<(isize, i32)>> = Mutex::new(None);

/// Height in pixels of the caret in edit control `h`: one line of its text.
fn caret_height(h: isize) -> Option<i32> {
    let tid = unsafe { GetWindowThreadProcessId(hwnd_of(h), None) };
    if tid != 0 {
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if unsafe { GetGUIThreadInfo(tid, &mut gi) }.is_ok() && gi.hwndCaret == hwnd_of(h) {
            let ht = gi.rcCaret.bottom - gi.rcCaret.top;
            if (4..=200).contains(&ht) {
                *CARET_H.lock().unwrap() = Some((h, ht));
                return Some(ht);
            }
        }
    }
    CARET_H.lock().unwrap().filter(|(w, _)| *w == h).map(|(_, ht)| ht)
}

fn verified(el: &Element, loc: usize, replacement: &str) -> Option<String> {
    let now = text(el)?;
    let got = slice_utf16(&now, loc, loc + replacement.encode_utf16().count());
    (got == replacement).then_some(now)
}

fn send_message(hwnd: isize, msg: u32, w: usize, l: isize) -> Option<usize> {
    let mut result = 0usize;
    let r = unsafe { SendMessageTimeoutW(hwnd_of(hwnd), msg, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 1500, Some(&mut result)) };
    (r.0 != 0).then_some(result)
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } },
    }
}

fn press_ctrl(vk: VIRTUAL_KEY) {
    let inputs = [key(VK_CONTROL, false), key(vk, false), key(vk, true), key(VK_CONTROL, true)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// Paste over the selection. What the person had copied, also a picture or a file, is put back when
/// `landed` says that the text is in the box: a busy app reads the clipboard late, and would paste the
/// picture. An error means that no key was pressed.
fn paste_text(text: &str, landed: &dyn Fn() -> bool) -> Result<()> {
    let mut saved = SavedClipboard::take().ok_or_else(|| anyhow!(WOULD_LOSE))?;
    {
        let _open = open_clipboard().ok_or_else(|| anyhow!("Another program is using the clipboard. Try again."))?;
        raw::set_string(text).map_err(|e| anyhow!("GSpot could not use the clipboard: {e}"))?;
        keep_out_of_history();
    }
    sleep(Duration::from_millis(60));
    press_ctrl(VK_V);
    let asked = Instant::now();
    sleep(Duration::from_millis(200));
    while !landed() && asked.elapsed() < Duration::from_secs(2) {
        sleep(Duration::from_millis(80));
    }
    if !saved.put_back() {
        log::warn!("what the person had copied was not put back after a paste");
    }
    Ok(())
}

fn open_clipboard() -> Option<clipboard_win::Clipboard> {
    (0..20).find_map(|_| {
        clipboard_win::Clipboard::new().ok().or_else(|| {
            sleep(Duration::from_millis(10));
            None
        })
    })
}

/// Open the clipboard also when another program keeps it for long (at least 20 seconds).
fn open_busy_clipboard() -> Option<clipboard_win::Clipboard> {
    (0..100).find_map(|_| open_clipboard())
}

/// Keep what is on the clipboard out of the Windows clipboard history and off the person's other
/// devices: Microsoft documents this one format for both. The clipboard must be open.
fn keep_out_of_history() {
    if let Some(f) = raw::register_format("ExcludeClipboardContentFromMonitorProcessing") {
        let _ = raw::set_without_clear(f.get(), &[0; 4]);
    }
}

/// One format on the clipboard, as GSpot can put it back.
enum Saved {
    Bytes(Vec<u8>),
    Picture(HENHMETAFILE),
    /// No data: the format says something by being there (a column copy in a code editor).
    Mark,
}

/// Object and link formats (Office, OLE). They work only while the copy belongs to the program that
/// made it, and reading some of them makes Word add a bookmark or show an error (AutoHotkey found
/// this and leaves them out too). The text, tables and pictures of the same copy have other formats.
const OBJECT_FORMATS: [&str; 9] = ["DataObject", "Ole Private Data", "Object Descriptor", "ObjectLink", "OwnerLink", "Link Source", "Link Source Descriptor", "Native", "Embed Source"];

/// OLE's own notes about a copy. With nothing beside them the clipboard holds nothing: .NET's
/// Clipboard.Clear() leaves them behind.
const OLE_NOTES: [&str; 2] = ["DataObject", "Ole Private Data"];

const WOULD_LOSE: &str = "GSpot stopped, because it could not put back what you copied last. Copy a few words of plain text, then try again.";

/// What was on the clipboard. `put_back`, or dropping it, puts it back.
struct SavedClipboard {
    items: Option<Vec<(u32, Saved)>>,
    /// The clipboard's change count then.
    seq: Option<std::num::NonZeroU32>,
}

impl SavedClipboard {
    /// `None` when the person would lose what they copied.
    fn take() -> Option<Self> {
        let _open = open_clipboard()?;
        let formats: Vec<(u32, String)> = raw::EnumFormats::new().map(|f| (f, raw::format_name_big(f).unwrap_or_default())).collect();
        // Files that exist only inside the program that copied them (a mail attachment).
        if formats.iter().any(|(_, name)| name.starts_with("FileGroupDescriptor")) && !raw::is_format_avail(CF_HDROP) {
            return None;
        }
        let mut saved = Vec::new();
        for (f, name) in &formats {
            let item = match *f {
                // Windows makes these again from the DIB and the enhanced metafile that it lists with them.
                CF_BITMAP | CF_PALETTE | CF_METAFILEPICT => continue,
                CF_ENHMETAFILE => {
                    let Ok(h) = raw::get_clipboard_data(*f) else { continue };
                    let copy = unsafe { CopyEnhMetaFileW(HENHMETAFILE(h.as_ptr()), PCWSTR::null()) };
                    if copy.is_invalid() {
                        continue;
                    }
                    Saved::Picture(copy)
                }
                // Handles that only the program that copied can use or draw.
                CF_OWNERDISPLAY..=CF_GDIOBJLAST => continue,
                _ if OBJECT_FORMATS.iter().any(|o| o.eq_ignore_ascii_case(name)) => continue,
                _ => {
                    let mut bytes = Vec::new();
                    match raw::get_vec(*f, &mut bytes) {
                        Ok(n) if n > 0 => Saved::Bytes(bytes),
                        // Listed, but the program that has it did not hand it over.
                        Err(_) if matches!(*f, CF_UNICODETEXT | CF_DIB | CF_HDROP) => return None,
                        _ => Saved::Mark,
                    }
                }
            };
            saved.push((*f, item));
        }
        let empty = formats.iter().all(|(_, name)| OLE_NOTES.iter().any(|n| n.eq_ignore_ascii_case(name)));
        let kept = empty || saved.iter().any(|(f, item)| *f != CF_LOCALE && !matches!(item, Saved::Mark));
        kept.then(|| Self { items: Some(saved), seq: raw::seq_num() })
    }

    /// `false` when the person lost what they copied.
    fn put_back(&mut self) -> bool {
        let Some(items) = self.items.take() else { return true };
        let open = open_busy_clipboard();
        if open.is_none() || raw::seq_num() == self.seq {
            for (_, item) in &items {
                if let Saved::Picture(h) = item {
                    let _ = unsafe { DeleteEnhMetaFile(Some(*h)) };
                }
            }
            return open.is_some();
        }
        let _ = raw::empty();
        let mut back = true;
        for (f, item) in &items {
            let put = match item {
                Saved::Bytes(bytes) => raw::set_without_clear(*f, bytes).map_err(|e| e.to_string()),
                Saved::Picture(h) => unsafe { SetClipboardData(*f, Some(HANDLE(h.0))) }.map(|_| ()).map_err(|e| {
                    let _ = unsafe { DeleteEnhMetaFile(Some(*h)) };
                    e.to_string()
                }),
                // Answers "no handle" also when it worked.
                Saved::Mark => {
                    let _ = unsafe { SetClipboardData(*f, None) };
                    continue;
                }
            };
            if let Err(e) = put {
                log::warn!("clipboard format {f} was not put back: {e}");
                back = false;
            }
        }
        // The history has it from the first time, and a password must stay out of it.
        if !items.is_empty() {
            keep_out_of_history();
        }
        back
    }
}

impl Drop for SavedClipboard {
    fn drop(&mut self) {
        self.put_back();
    }
}

/// The part of the copied HTML that is the highlight, ready to be searched: Windows puts a header
/// before the page, and marks where the highlight starts and ends.
fn fragment(html: &str) -> String {
    let html = html.split_once("<!--StartFragment-->").map_or(html, |(_, rest)| rest.split("<!--EndFragment-->").next().unwrap_or(rest));
    html.to_ascii_lowercase().replace(": ", ":")
}

/// `Err` says why Replace would damage the document, `Ok` what formatting of the highlight it loses.
/// Both are read from the HTML that the page copies with the text.
fn replace_check(text: &str, html: &str) -> Result<Option<&'static str>, &'static str> {
    let html = fragment(html);
    if html.contains("<img") {
        return Err("Replace would delete the picture in this highlight, so highlight only text and start the tool again, or press Copy and paste it yourself.");
    }
    // More than one cell, or a cell and something beside the table: plain text takes the table with it.
    let cells = html.matches("<td").count();
    if cells > 1 || cells == 1 && beside_table(&html) {
        return Err("Replace would break the table, so highlight text inside one cell and start the tool again, or press Copy and paste it yourself.");
    }
    // Google Docs starts the plain text with a line break only where its HTML has one too, except in a table.
    if cells == 0 && html.contains("docs-internal-guid") && text.starts_with(['\r', '\n']) && line_breaks(&html)[0].is_empty() {
        return Err("Replace would change the line breaks here, so start the highlight at the first word and start the tool again, or press Copy and paste it yourself.");
    }
    // A paste gives all of it one kind of paragraph and one look: what is the same all through stays.
    let looks = looks(&html);
    // The whole takes the kind of the last paragraph: a heading there makes headings of the text above
    // it, a paragraph there makes a paragraph of a heading above it.
    let heading = |block: &str| block.starts_with('h') && block[1..].starts_with(|c: char| c.is_ascii_digit());
    if looks.last().is_some_and(|(_, block, _)| heading(block)) && looks.iter().any(|(_, block, _)| !heading(block)) {
        return Ok(Some("Replace will turn the text above the heading into a heading too. Links and mixed formatting in it will be lost too."));
    }
    if looks.iter().any(|(_, block, _)| heading(block)) && looks.last().is_some_and(|(item, block, _)| item.is_empty() && block.split(' ').next() == Some("p")) {
        return Ok(Some("Replace will turn the heading in this highlight into normal text. Links and mixed formatting in it will be lost too."));
    }
    let lost = ["<a ", "<b>", "<strong", "<i>", "<em>", "<u>"].iter().any(|f| html.contains(f)) || looks.iter().any(|look| *look != looks[0]);
    Ok(lost.then_some("Replace cannot keep links or mixed formatting, so some formatting in this highlight will be lost."))
}

/// How each run of words in the highlight looks: its list item, its block and its span style (bold,
/// color, font, heading, list level).
fn looks(html: &str) -> Vec<(&str, String, &str)> {
    let (mut item, mut block, mut span) = ("", "", "");
    let mut looks = Vec::new();
    for piece in html.split('<').skip(1) {
        let (tag, words) = piece.split_once('>').unwrap_or((piece, ""));
        match tag.split(' ').next().unwrap_or_default() {
            "li" => item = tag,
            "/li" => item = "",
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => block = tag,
            "/p" | "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6" => block = "",
            "span" => span = tag,
            "/span" => span = "",
            _ => {}
        }
        if !words.trim().is_empty() {
            // Docs puts space above the first item of a list and below the last: that is the list's.
            looks.push((item, if item.is_empty() { block.to_string() } else { without_margins(block) }, span));
        }
    }
    looks
}

/// A tag without the space above and below that its style asks for.
fn without_margins(tag: &str) -> String {
    let mut tag = tag.to_string();
    for name in ["margin-top:", "margin-bottom:"] {
        if let Some(at) = tag.find(name) {
            let end = tag[at..].find([';', '"']).map_or(tag.len(), |n| at + n + usize::from(tag[at + n..].starts_with(';')));
            tag.replace_range(at..end, "");
        }
    }
    tag
}

/// The line breaks of a highlight, read from its HTML: the ones before its first line, after each
/// line, and after the last. "\n" starts a paragraph or is an empty one, "\u{b}" is a break inside a
/// paragraph (Shift+Enter). The plain text of a copy writes both as "\r\n", and some twice.
fn line_breaks(html: &str) -> Vec<String> {
    let mut breaks = vec![String::new()];
    let (mut in_span, mut words) = (false, false);
    for piece in html.split('<').skip(1) {
        let (tag, after) = piece.split_once('>').unwrap_or((piece, ""));
        in_span = tag.starts_with("span") || in_span && tag != "/span";
        let br = tag.starts_with("br") && !tag.contains("apple-interchange-newline");
        if br || matches!(tag, "/p" | "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6") {
            if std::mem::take(&mut words) {
                breaks.push(String::new());
            }
            if let Some(last) = breaks.last_mut() {
                last.push(if br && in_span { '\u{b}' } else { '\n' });
            }
        }
        words |= !after.trim().is_empty();
    }
    if words {
        breaks.push(String::new());
    }
    breaks
}

/// `breaks` with the spaces that `plain` has on the lines without words: the HTML says which kind
/// each break is, only the plain text says what stands between two of them.
fn with_blank_lines(plain: &str, breaks: Vec<String>) -> Vec<String> {
    // The blank lines before the first line of words, after each one, and after the last.
    let mut blank = vec![vec![]];
    for line in plain.split('\n') {
        match blank.last_mut() {
            Some(here) if line.trim().is_empty() => here.push(line),
            _ => blank.push(vec![]),
        }
    }
    let with = |(k, (kinds, blank)): (usize, (String, Vec<&str>))| {
        let mut blank = blank.into_iter();
        // Before the first words a blank line starts the highlight; elsewhere a break does.
        let mut out = String::from(if k == 0 { blank.next().unwrap_or_default() } else { "" });
        for kind in kinds.chars() {
            out.push(kind);
            out.push_str(blank.next().unwrap_or_default());
        }
        out
    };
    breaks.into_iter().zip(blank).enumerate().map(with).collect()
}

/// The spaces and breaks around a text that are not part of it. A no-break space is part of it.
fn outer(c: char) -> bool {
    c.is_whitespace() && c != '\u{a0}'
}

/// What to paste over `source` (the highlight's plain text, with its `html`) so that only its words
/// become `answer`: its own line breaks and outer spaces stay. `None` when `answer` is the same text.
fn replacement(source: &str, html: &str, answer: &str) -> Option<String> {
    let plain = source.replace('\r', "");
    // Spaces at the end of a line are not part of its words. A no-break space is.
    let words = |line: &str| line.trim_end_matches([' ', '\t']).to_string();
    let filled = |line: &&str| !line.trim().is_empty();
    let lines: Vec<&str> = plain.split('\n').filter(filled).collect();
    let first = lines.first().copied().unwrap_or_default();
    let last = lines.last().copied().unwrap_or_default();
    let (indent, trail) = (&first[..first.len() - first.trim_start().len()], &last[last.trim_end().len()..]);
    // The answer from its first line with words to its last one. A no-break space of its own at either
    // end stays, unless the highlight has it there already: that one stays by itself.
    let mut answer: Vec<String> = answer.replace('\r', "").split('\n').map(words).collect();
    answer.drain(..answer.iter().position(|line| filled(&line.as_str())).unwrap_or(answer.len()));
    answer.truncate(answer.iter().rposition(|line| filled(&line.as_str())).map_or(0, |i| i + 1));
    let answer = answer.join("\n");
    let answer = answer.trim_matches(outer);
    let answer = answer.strip_prefix(indent.trim_matches(outer)).unwrap_or(answer);
    let mut answer = answer.strip_suffix(trail.trim_matches(outer)).unwrap_or(answer).to_string();
    // A model likes to add empty lines between paragraphs: none where the highlight has none.
    while !plain.trim().contains("\n\n") && answer.contains("\n\n") {
        answer = answer.replace("\n\n", "\n");
    }
    // The same words on the same lines: the empty lines between them stay the highlight's own, so
    // nothing would change.
    if answer.split('\n').filter(filled).map(str::to_string).eq(plain.trim().split('\n').filter(filled).map(words)) {
        return None;
    }
    let html = fragment(html);
    let mut breaks = line_breaks(&html);
    if breaks.len() != lines.len() + 1 {
        // The HTML does not go with the text: take the breaks of the text itself.
        breaks = vec![String::new()];
        for (i, line) in plain.split('\n').enumerate() {
            if let (true, Some(last)) = (i > 0, breaks.last_mut()) {
                last.push('\n');
            }
            if filled(&line) {
                breaks.push(String::new());
            }
        }
    }
    let breaks = with_blank_lines(&plain, breaks);
    // As many lines as the highlight has: each goes where one of its lines was.
    let new: Vec<&str> = answer.split('\n').filter(filled).collect();
    let body = if new.len() == lines.len() {
        new.iter().enumerate().map(|(i, line)| format!("{}{line}", if i > 0 { &breaks[i] } else { "" })).collect()
    } else {
        // Another number of lines. Where all breaks between the highlight's lines are Shift+Enter,
        // those of the answer are too.
        let between = breaks.get(1..lines.len()).unwrap_or_default();
        if !between.is_empty() && between.iter().all(|b| !b.contains('\n')) { answer.replace('\n', "\u{b}") } else { answer.clone() }
    };
    // In a table cell the line breaks around the text belong to the table.
    let (mut lead, mut tail) = (String::new(), String::new());
    if !html.contains("<td") {
        lead = breaks[0].clone();
        tail = breaks.last().cloned().unwrap_or_default();
        // A paste leaves the break that ends the highlight's last paragraph: not pasted again.
        if tail.ends_with('\n') {
            tail.pop();
        }
    }
    Some(format!("{lead}{indent}{body}{trail}{tail}"))
}

/// `answer` as Replace will put it in over `source`, for the panel to show: with the empty lines that
/// the document will have, and no others.
pub fn as_put(source: &str, answer: &str) -> String {
    replacement(source, "", answer).unwrap_or_else(|| source.replace('\r', "")).trim_matches(outer).to_string()
}

/// `text` as the Windows "HTML Format": a span without a style of its own for each line, so that the
/// words take the formatting of the place, and "<br>" between the lines.
fn cf_html(text: &str) -> String {
    let line = |l: &str| {
        if l.is_empty() {
            return String::new();
        }
        let l = l.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace(' ', "&#160;").replace('\u{b}', "&#11;");
        format!("<span style=\"white-space:pre-wrap\">{l}</span>")
    };
    // No line end between the tags: Google Docs takes one after the last span for a space.
    let (open, close) = ("<html><body><!--StartFragment-->", "<!--EndFragment--></body></html>");
    let inside = text.split('\n').map(line).collect::<Vec<_>>().join("<br>");
    // The header says at which bytes the page and the highlight start and end; its length never changes.
    let header = |a: usize, b: usize, c: usize, d: usize| format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n");
    let start = header(0, 0, 0, 0).len();
    let from = start + open.len();
    header(start, from + inside.len() + close.len(), from, from + inside.len()) + open + &inside + close
}

/// Is there a paragraph or a word before or after the table?
fn beside_table(html: &str) -> bool {
    let before = html.split("<table").next().unwrap_or_default();
    let after = html.rsplit_once("</table>").map_or("", |(_, after)| after);
    [before, after].iter().any(|part| {
        // The words are what follows each tag.
        let words = |(i, piece): (usize, &str)| !if i == 0 { piece } else { piece.split_once('>').map_or("", |(_, rest)| rest) }.trim().is_empty();
        part.contains("<p") || part.split('<').enumerate().any(words)
    })
}

/// The highlighted text, and what `replace_check` says of it.
pub type Highlight = (String, Result<Option<&'static str>, &'static str>);

/// Press Ctrl+C and take the text and its HTML off the clipboard the moment that the page lets go of
/// it, before the clipboard history reads it. Empty when nothing is highlighted, `None` when that could not be
/// seen (a busy clipboard, or a copy without text). A copy that comes after `wait` stays on the
/// clipboard in the place of what the person had: do not cut the wait short.
///
/// Before the browser can write, Windows waits about 5 seconds for the program that the person copied
/// from last, if that one is busy. The browser has the clipboard open for all that time, so the wait
/// goes on for as long as somebody has it open.
fn copy_highlight(wait: Duration) -> Option<(String, String)> {
    let before = raw::seq_num();
    let asked = Instant::now();
    let (mut end, mut look) = (asked + wait, asked);
    press_ctrl(VK_C);
    let mut text = Vec::new();
    loop {
        sleep(Duration::from_millis(1));
        let now = Instant::now();
        if raw::seq_num() == before && now < look {
            continue;
        }
        look = now + Duration::from_millis(50);
        let Ok(_open) = clipboard_win::Clipboard::new() else {
            if now > asked + wait + Duration::from_secs(20) {
                return None;
            }
            let soon = now + Duration::from_millis(200);
            if end < soon {
                end = soon;
            }
            continue;
        };
        if raw::seq_num() != before && raw::get_string(&mut text).is_ok() {
            // The same copy with its formatting: tables, bold, links.
            let mut html = Vec::new();
            if let Some(f) = raw::register_format("HTML Format") {
                let _ = raw::get_vec(f.get(), &mut html);
            }
            let _ = raw::empty();
            return String::from_utf8(text).ok().map(|text| (text, String::from_utf8_lossy(&html).into_owned()));
        }
        if now >= end {
            return (raw::seq_num() == before).then(Default::default);
        }
    }
}

/// Copy the highlight and, with `swap`, paste the answer over it (see `highlighted`). Leaves its own text on the clipboard.
fn copy_and_swap(ready: &dyn Fn() -> bool, swap: Option<(String, String)>) -> Result<Option<Highlight>> {
    let asked = Instant::now();
    let wait = Duration::from_millis(2_500);
    let (copied, html) = copy_highlight(wait).unwrap_or_default();
    // Longer than `wait` was the clipboard, not the page.
    let took = asked.elapsed().min(wait);
    let check = replace_check(&copied, &html);
    // A tool that only reads hears what Replace will not be able to do.
    let Some((source, answer)) = swap else { return Ok(Some((copied, check))) };
    if copied != source {
        return Err(anyhow!("The highlighted text is not the text that this answer is for. Highlight that text again, then press Replace."));
    }
    check.map_err(|why| anyhow!(why))?;
    let new = replacement(&source, &html, &answer).ok_or_else(|| anyhow!("The new text is the same as the highlighted text, so there is nothing to replace."))?;
    {
        let _open = open_clipboard().ok_or_else(|| anyhow!("Another program is using the clipboard. Try again."))?;
        let unused = |e| anyhow!("GSpot could not use the clipboard: {e}");
        raw::set_string(&new).map_err(unused)?;
        // Google Docs adds a paragraph to a pasted plain text that has line breaks; this HTML it pastes as it is.
        // A Shift+Enter ("\u{b}") is a line break too.
        if new.contains(['\n', '\u{b}']) {
            let format = raw::register_format("HTML Format").ok_or_else(|| anyhow!("GSpot could not use the clipboard. Try again."))?;
            raw::set_without_clear(format.get(), cf_html(&new).as_bytes()).map_err(unused)?;
        }
        keep_out_of_history();
    }
    sleep(Duration::from_millis(60));
    if !ready() {
        return Err(anyhow!("GSpot replaced nothing, because you moved to another text box. Highlight the text again, then press Replace."));
    }
    press_ctrl(VK_V);
    // Give a slow page time to take the text.
    let settle = Duration::from_millis(800) + took;
    sleep(settle);
    // While another program has the clipboard open, the page cannot paste or copy.
    let free = clipboard_win::Clipboard::new().is_ok() || {
        let freed = open_busy_clipboard().is_some();
        sleep(settle);
        freed
    };
    // The page cannot be read back. But a paste ends the highlight, and Ctrl+C then copies
    // nothing; a document that only shows its text keeps the highlight. In a table cell Google
    // Docs leaves the new text highlighted.
    let words = |s: &str| s.replace('\r', "").replace('\u{b}', "\n").trim_matches('\n').to_string();
    match (free && ready()).then(|| copy_highlight(Duration::from_millis(500) + took * 3)).flatten() {
        Some((now, _)) if now.is_empty() => Ok(Some((copied, Ok(None)))),
        Some((now, _)) if now == source => Err(anyhow!("This document did not take the new text. Check that you can edit it, and that it is not in Viewing mode.")),
        Some((now, _)) if words(&now) == words(&new) => Ok(Some((copied, Ok(None)))),
        _ => Err(anyhow!("GSpot pasted the new text, but could not see if the document took it. Look at your document.")),
    }
}

/// Two pastes or copies at once would save and put back each other's clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The highlighted text of a Google Docs page, which draws its text, read with Ctrl+C; empty when
/// nothing is highlighted, `None` when the box is not in Google Docs (there Ctrl+C can mean "stop").
/// With the text comes what Replace would lose (`Ok`) or why it would refuse (`Err`).
/// With `swap` = (text that the answer is for, answer) it then pastes the answer over the highlight,
/// but only while the highlight is still that text. Only for a tool or Replace that the person pressed.
pub fn highlighted(el: &Element, swap: Option<(String, String)>) -> Result<Option<Highlight>> {
    let el = el.clone();
    std::thread::Builder::new()
        .name("highlighted".into())
        .spawn(move || {
            let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            // A double click on Replace is one press. Its second click brings the panel back in
            // front, so the document is taken after it: Windows' double-click time is 500 ms.
            if swap.is_some() {
                sleep(Duration::from_millis(500));
            }
            let watcher = Watcher::new();
            if !watcher.in_google_docs(&el) {
                return Ok(None);
            }
            // Asked before every key press: this same box has the focus. The watcher never answers a password box.
            let ready = || foreground() == el.0.top && watcher.focused_editable().is_some_and(|(now, _)| now.same_as(&el));
            let not_reading = || anyhow!("GSpot is not reading a text box now. Click in the text box that you want to use, then try again.");
            set_foreground(el.0.top);
            if !(0..20).any(|_| {
                sleep(Duration::from_millis(50));
                ready()
            }) {
                return Err(not_reading());
            }
            let mut saved = SavedClipboard::take().ok_or_else(|| anyhow!(WOULD_LOSE))?;
            if !ready() {
                return Err(not_reading());
            }
            let replaces = swap.is_some();
            let result = copy_and_swap(&ready, swap);
            if saved.put_back() {
                return result;
            }
            let lost = "GSpot could not put back what you copied last. If you still need it, copy it again.";
            Err(match result {
                Ok(_) if replaces => anyhow!("The new text is in your document. But {lost}"),
                Ok(_) => anyhow!("{lost} Then start the tool again."),
                Err(e) => anyhow!("{e} Also, {lost}"),
            })
        })?
        .join()
        .map_err(|_| anyhow!("Reading the highlighted text stopped unexpectedly."))?
}

/// Replace `len` UTF-16 units at `loc` with `replacement` in the host field.
/// Runs on its own multithreaded-apartment thread (the caller may be the UI thread).
pub fn replace_range(el: &Element, _pid: i32, loc: usize, len: usize, replacement: &str, before: &str) -> Result<ApplyResult> {
    let (el, replacement, before) = (el.clone(), replacement.to_string(), before.to_string());
    std::thread::Builder::new()
        .name("replace".into())
        .spawn(move || {
            let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            com_init();
            ladder(&el, loc, len, &replacement, &before)
        })?
        .join()
        .map_err(|_| anyhow!("The replacement stopped unexpectedly."))?
}

fn ladder(el: &Element, loc: usize, len: usize, replacement: &str, before: &str) -> Result<ApplyResult> {
    // Guard: the field must still contain what we think it does.
    let live = text(el).ok_or_else(|| anyhow!("The text field is no longer available."))?;
    if live != before {
        let want = slice_utf16(before, loc, loc + len);
        if slice_utf16(&live, loc, loc + len) != want {
            return Err(anyhow!("The text changed since this suggestion was made. Try again."));
        }
    }
    let expected = splice_utf16(&live, loc, len, replacement);

    // Rung 1: a Win32 edit or rich-edit control. Select and replace with the
    // control's own messages: no focus change, no clipboard, and Ctrl+Z undoes it.
    let class = el.0.class.to_ascii_lowercase();
    if el.0.native != 0 && (class == "edit" || class.starts_with("richedit")) && send_message(el.0.native, EM_SETSEL, loc, (loc + len) as isize).is_some() {
        if selection(el) == Some((loc, len)) {
            let wide: Vec<u16> = replacement.encode_utf16().chain(std::iter::once(0)).collect();
            if send_message(el.0.native, EM_REPLACESEL, 1, wide.as_ptr() as isize).is_some() {
                sleep(Duration::from_millis(60));
                if let Some(new_text) = verified(el, loc, replacement) {
                    return Ok(ApplyResult { method: Method::Ax, new_text });
                }
            }
        } else {
            log::info!("edit control selection did not land on {loc}+{len}; trying UI Automation");
        }
    }

    // Rung 2: select the range through UI Automation, bring the window to the
    // front and paste (what Grammarly calls "hybrid replacements").
    if let Some(r) = el.range_utf16(&live, loc, len) {
        if unsafe { r.Select() }.is_ok() {
            sleep(Duration::from_millis(50));
            if selection(el) == Some((loc, len)) {
                if foreground() != el.0.top {
                    set_foreground(el.0.top);
                    sleep(Duration::from_millis(150));
                }
                // The old text can have the replacement at `loc` too ("tests" to "test"). Words that only go
                // away cannot be seen to land: Edge ignores an empty paste.
                let landed = || replacement.is_empty() || verified(el, loc, replacement).is_some_and(|now| now != live || live == expected);
                // A paste that GSpot refused stops here: rung 3 writes the whole box, and in a mail or a
                // chat in the browser that deletes its bold words, links and pictures.
                paste_text(replacement, &landed)?;
                if let Some(new_text) = verified(el, loc, replacement) {
                    return Ok(ApplyResult { method: Method::Paste, new_text });
                }
                if let Some(now) = text(el) {
                    if now == expected {
                        return Ok(ApplyResult { method: Method::Paste, new_text: now });
                    }
                }
            }
        }
    }

    // Rung 3: a plain field with a writable value: set the whole value.
    if let Some(vp) = el.0.vp.as_ref() {
        let read_only = unsafe { vp.CurrentIsReadOnly() }.map(|b| b.as_bool()).unwrap_or(true);
        if !read_only && expected.len() <= 20_000 && unsafe { vp.SetValue(&BSTR::from(expected.as_str())) }.is_ok() {
            sleep(Duration::from_millis(60));
            if let Some(new_text) = verified(el, loc, replacement) {
                return Ok(ApplyResult { method: Method::Ax, new_text });
            }
        }
    }
    Err(anyhow!("This app did not accept the replacement. Try editing it directly."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// The tests below use the real clipboard, one at a time.
    static ONE_CLIPBOARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The real clipboard of this computer: what the person copied is there again after GSpot used it.
    /// One test for all cases, because there is one clipboard.
    #[test]
    fn the_clipboard_is_put_back_as_it_was() {
        let _one = ONE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        const CF_DIB: u32 = 8;
        const CF_UNICODETEXT: u32 = 13;
        let html = raw::register_format("HTML Format").unwrap().get();
        let own = raw::register_format("GSpot test format").unwrap().get();
        // A 1x1 picture: the 40-byte header and one pixel.
        let mut dib = vec![0u8; 44];
        (dib[0], dib[4], dib[8], dib[12], dib[14], dib[40]) = (40, 1, 1, 1, 32, 200);
        let cases: Vec<(&str, Vec<(u32, Vec<u8>)>)> = vec![
            ("nothing", vec![]),
            ("text", vec![(CF_UNICODETEXT, utf16("a phone number, \u{e9} \u{1f600}"))]),
            ("formatted text", vec![(CF_UNICODETEXT, utf16("Total")), (html, b"<b>Total</b>\0".to_vec()), (own, vec![7; 5000])]),
            ("a picture", vec![(CF_DIB, dib)]),
        ];
        for (what, items) in cases {
            {
                let _open = open_clipboard().expect("the clipboard opens");
                raw::empty().unwrap();
                for (f, data) in &items {
                    raw::set_without_clear(*f, data).unwrap_or_else(|e| panic!("{what}: {e}"));
                }
            }
            let saved = SavedClipboard::take().unwrap_or_else(|| panic!("{what}: GSpot refused"));
            {
                // What Google Docs does on Ctrl+C.
                let _open = open_clipboard().expect("the clipboard opens");
                raw::set_string("the highlighted text").unwrap();
            }
            drop(saved);
            let _open = open_clipboard().expect("the clipboard opens");
            for f in [CF_UNICODETEXT, html, own, CF_DIB] {
                let mut now = Vec::new();
                let is_there = raw::get_vec(f, &mut now).is_ok();
                match items.iter().find(|(g, _)| *g == f) {
                    // Windows may answer a few bytes more than were put in.
                    Some((_, data)) => assert!(is_there && now.starts_with(data), "{what}: format {f} is not what it was"),
                    None => assert!(!is_there, "{what}: format {f} was not there before"),
                }
            }
        }

        // A mail attachment: only the mail program can put it back, so GSpot leaves the clipboard alone.
        let attachment = raw::register_format("FileGroupDescriptorW").unwrap().get();
        {
            let _open = open_clipboard().expect("the clipboard opens");
            raw::empty().unwrap();
            raw::set_without_clear(attachment, b"report.pdf\0").unwrap();
        }
        assert!(SavedClipboard::take().is_none());
        assert!(raw::is_format_avail(attachment));
    }

    /// What the clipboard holds now, by name.
    fn formats_now() -> Vec<(u32, String)> {
        let _open = open_clipboard().expect("the clipboard opens");
        raw::EnumFormats::new().map(|f| (f, raw::format_name_big(f).unwrap_or_default())).collect()
    }

    /// A4: a clipboard that was cleared holds nothing but OLE's own notes, if anything. GSpot goes
    /// on, and afterwards it is empty again.
    #[test]
    fn a4_a_cleared_clipboard_is_saved_and_is_empty_again() {
        let _one = ONE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        let uses_and_puts_back = |what: &str| {
            let saved = SavedClipboard::take().unwrap_or_else(|| panic!("{what}: GSpot refused {:?}", formats_now()));
            {
                // What Google Docs does on Ctrl+C.
                let _open = open_clipboard().expect("the clipboard opens");
                raw::set_string("the highlighted text").unwrap();
            }
            drop(saved);
            assert_eq!(formats_now(), vec![], "{what}: the clipboard is not empty again");
        };
        let put = |formats: &[u32]| {
            let _open = open_clipboard().expect("the clipboard opens");
            raw::empty().unwrap();
            for f in formats {
                raw::set_without_clear(*f, b"\x10\x03").unwrap();
            }
        };
        let named = |name: &str| raw::register_format(name).unwrap().get();
        let (object, private, embedded) = (named("DataObject"), named("Ole Private Data"), named("Embed Source"));
        for notes in [vec![], vec![object], vec![private], vec![object, private]] {
            put(&notes);
            uses_and_puts_back(&format!("notes {notes:?}"));
        }

        // The same state, made by .NET itself.
        let script = "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::SetText('words'); [System.Windows.Forms.Clipboard]::Clear()";
        let done = std::process::Command::new("powershell").args(["-NoProfile", "-STA", "-Command", script]).status().expect("PowerShell runs");
        assert!(done.success(), "PowerShell could not clear the clipboard");
        let left = formats_now();
        assert!(left.iter().all(|(_, name)| name == "DataObject" || name == "Ole Private Data"), "Clipboard.Clear() left {left:?}");
        uses_and_puts_back("Clipboard.Clear()");

        // An embedded object is something that the person copied, and GSpot cannot put it back.
        for formats in [vec![embedded], vec![object, embedded], vec![object, private, embedded]] {
            put(&formats);
            assert!(SavedClipboard::take().is_none(), "{formats:?}");
            assert!(raw::is_format_avail(embedded), "{formats:?}");
        }
    }
}
