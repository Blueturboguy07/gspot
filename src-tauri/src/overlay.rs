//! Window creation and placement: the panel (docked left by default), the
//! floating G button, the click-through underline layer and the suggestion card.

use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

pub const PANEL_W: f64 = 440.0;
pub const PANEL_H: f64 = 740.0;
const MARGIN: f64 = 12.0;
/// Edge tab window: the tab shape is 40 pt wide and nudges out on hover, so the
/// window leaves 8 pt of transparent room for that.
pub const TAB_W: f64 = 48.0;
pub const TAB_H: f64 = 96.0;
const SLIDE_STEPS: u32 = 16;
const SLIDE_STEP_MS: u64 = 16;

/// True while the panel is slid away behind the edge tab.
static TUCKED: AtomicBool = AtomicBool::new(true);
/// Generation counter so a newer tuck/untuck cancels a slide still in flight.
static ANIM_GEN: AtomicU64 = AtomicU64::new(0);
/// Where the panel was when it tucked, so untuck brings it back there.
static LAST_POS: Mutex<Option<(f64, f64)>> = Mutex::new(None);

/// Show an overlay window (edge tab, G button, underlines) without taking
/// focus from the app the user is typing in. On Windows a shown window can
/// still activate, so the foreground goes back to that app if it moved to us.
pub fn show_passive(w: &tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        let before = crate::uia::foreground();
        let _ = w.show();
        let ours = w.hwnd().map(|h| h.0 as isize).unwrap_or(0);
        if before == 0 || before == ours {
            return;
        }
        // show() lands on the UI thread a moment later.
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(20));
            if crate::uia::foreground() == ours {
                crate::uia::set_foreground(before);
                return;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = w.show();
    }
}

/// Windows: clip the underline layer to `rects` (window-local logical points);
/// see `uia::set_window_shape`.
#[cfg(windows)]
pub fn set_shape(w: &tauri::WebviewWindow, rects: &[crate::geom::Rect]) {
    let Ok(h) = w.hwnd() else { return };
    let s = w.scale_factor().unwrap_or(1.0);
    let px: Vec<(i32, i32, i32, i32)> = rects.iter().map(|r| ((r.x * s).floor() as i32, (r.y * s).floor() as i32, (r.w * s).ceil() as i32, (r.h * s).ceil() as i32)).collect();
    crate::uia::set_window_shape(h.0 as isize, &px);
}

pub fn is_tucked() -> bool {
    TUCKED.load(Ordering::SeqCst)
}

pub fn primary_logical(app: &AppHandle) -> (f64, f64, f64, f64) {
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let size = m.size();
        let pos = m.position();
        return (pos.x as f64 / s, pos.y as f64 / s, size.width as f64 / s, size.height as f64 / s);
    }
    (0.0, 0.0, 1440.0, 900.0)
}

/// The screen that holds this point, in logical points (the primary one when none does).
pub fn screen_at(app: &AppHandle, x: f64, y: f64) -> crate::geom::Rect {
    let all = app.available_monitors().unwrap_or_default();
    all.iter()
        .map(|m| {
            let s = m.scale_factor();
            let (p, z) = (m.position(), m.size());
            crate::geom::Rect { x: p.x as f64 / s, y: p.y as f64 / s, w: z.width as f64 / s, h: z.height as f64 / s }
        })
        .find(|r| r.contains(x, y))
        .unwrap_or_else(|| {
            let (x, y, w, h) = primary_logical(app);
            crate::geom::Rect { x, y, w, h }
        })
}

/// When the panel last came out from the edge, so the click that opened it does not fold it.
static OPENED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// The panel needs this long to slide out; a press seen before then is the one that opened it.
const OPEN_GRACE: Duration = Duration::from_millis(900);
/// Room around the panel for its resize edge.
const EDGE_ROOM: f64 = 10.0;

/// Blind test row 12: the open panel covered the left part of other windows. A press in
/// another app folds it to the edge tab, unless the person keeps it open in Settings.
pub fn folds(pressed: bool, tucked: bool, keep_open: bool, since_open: Duration, on_ours: bool) -> bool {
    pressed && !tucked && !keep_open && since_open >= OPEN_GRACE && !on_ours
}

/// Is one of GSpot's own windows (panel, edge tab, G button, card, sign-in) at this point?
/// The underline layer takes no clicks, so it does not count.
pub fn ours_at(app: &AppHandle, x: f64, y: f64) -> bool {
    app.webview_windows().iter().any(|(label, w)| {
        if label == "underlines" || !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false) {
            return false;
        }
        let s = w.scale_factor().unwrap_or(1.0);
        let room = if label == "panel" { EDGE_ROOM } else { 0.0 };
        match (logical_pos(w), w.outer_size()) {
            (Some((px, py)), Ok(z)) => crate::geom::Rect { x: px - room, y: py - room, w: z.width as f64 / s + 2.0 * room, h: z.height as f64 / s + 2.0 * room }.contains(x, y),
            _ => false,
        }
    })
}

/// Called by the hover loop when a mouse button went down: fold the panel if the press was
/// in another app.
pub fn fold_on_press(app: &AppHandle, keep_open: bool) {
    if is_tucked() || keep_open {
        return;
    }
    let since = OPENED.lock().unwrap().map(|t| t.elapsed()).unwrap_or(Duration::MAX);
    let Some((x, y)) = crate::platform::mouse_location() else { return };
    if folds(true, false, false, since, ours_at(app, x, y)) {
        let side = app.state::<crate::host::Shared>().lock().map(|s| s.settings.dock_side.clone()).unwrap_or_else(|_| "left".into());
        set_tucked(app, &side, true, true, false);
    }
}

/// Is our own panel on screen at this point?
pub fn panel_at(app: &AppHandle, x: f64, y: f64) -> bool {
    let Some(w) = app.get_webview_window("panel").filter(|w| w.is_visible().unwrap_or(false)) else { return false };
    let s = w.scale_factor().unwrap_or(1.0);
    match (logical_pos(&w), w.outer_size()) {
        (Some((px, py)), Ok(z)) => crate::geom::Rect { x: px, y: py, w: z.width as f64 / s, h: z.height as f64 / s }.contains(x, y),
        _ => false,
    }
}

/// Put the card window at `r`, exactly as large as the card: no invisible edge takes a click.
pub fn show_card(w: &tauri::WebviewWindow, r: &crate::geom::Rect) {
    let _ = w.set_size(tauri::Size::Logical(LogicalSize::new(r.w, r.h)));
    let _ = w.set_position(tauri::Position::Logical(LogicalPosition::new(r.x, r.y)));
    if !w.is_visible().unwrap_or(false) {
        show_passive(w);
    }
}

pub fn panel_rect(app: &AppHandle, side: &str) -> (f64, f64, f64, f64) {
    let (mx, my, mw, mh) = primary_logical(app);
    let h = PANEL_H.min(mh - 80.0).max(520.0);
    let y = my + 40.0;
    let x = if side == "right" { mx + mw - PANEL_W - MARGIN } else { mx + MARGIN };
    (x, y, PANEL_W, h)
}

/// The edge tab sits flush against the screen edge on the dock side, a bit above centre.
pub fn tab_rect(app: &AppHandle, side: &str) -> (f64, f64, f64, f64) {
    let (mx, my, mw, mh) = primary_logical(app);
    let x = if side == "right" { mx + mw - TAB_W } else { mx };
    let y = my + ((mh - TAB_H) * 0.42).max(60.0);
    (x, y, TAB_W, TAB_H)
}

fn offscreen_x(app: &AppHandle, side: &str) -> f64 {
    let (mx, _, mw, _) = primary_logical(app);
    if side == "right" { mx + mw + 24.0 } else { mx - PANEL_W - 24.0 }
}

fn logical_pos(w: &tauri::WebviewWindow) -> Option<(f64, f64)> {
    let s = w.scale_factor().unwrap_or(1.0);
    w.outer_position().ok().map(|p| (p.x as f64 / s, p.y as f64 / s))
}

fn slide(w: &tauri::WebviewWindow, from: f64, to: f64, y: f64, gen: u64) -> bool {
    for i in 1..=SLIDE_STEPS {
        if ANIM_GEN.load(Ordering::SeqCst) != gen {
            return false;
        }
        let t = i as f64 / SLIDE_STEPS as f64;
        let eased = 1.0 - (1.0 - t).powi(3);
        let x = from + (to - from) * eased;
        let _ = w.set_position(tauri::Position::Logical(LogicalPosition::new(x, y)));
        std::thread::sleep(Duration::from_millis(SLIDE_STEP_MS));
    }
    true
}

/// Slide the panel away behind the edge tab (`tucked = true`) or out from the
/// edge (`tucked = false`). Runs on its own thread so the caller never blocks;
/// a newer call cancels an older slide.
pub fn set_tucked(app: &AppHandle, side: &str, tucked: bool, animate: bool, focus: bool) {
    let gen = ANIM_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    TUCKED.store(tucked, Ordering::SeqCst);
    if !tucked {
        *OPENED.lock().unwrap() = Some(std::time::Instant::now());
    }
    let app = app.clone();
    let side = side.to_string();
    std::thread::spawn(move || {
        let panel = app.get_webview_window("panel");
        let tab = app.get_webview_window("tab");
        if tucked {
            if let Some(p) = &panel {
                let visible = p.is_visible().unwrap_or(false);
                if visible {
                    if let Some((x, y)) = logical_pos(p) {
                        *LAST_POS.lock().unwrap() = Some((x, y));
                        if animate && !slide(p, x, offscreen_x(&app, &side), y, gen) {
                            return;
                        }
                    }
                }
                let _ = p.hide();
            }
            if let Some(t) = &tab {
                let (x, y, _, _) = tab_rect(&app, &side);
                let _ = t.set_position(tauri::Position::Logical(LogicalPosition::new(x, y)));
                show_passive(t);
            }
        } else {
            if let Some(t) = &tab {
                let _ = t.hide();
            }
            if let Some(p) = &panel {
                // A minimized panel counts as visible: bring it back first, or the G
                // button and the edge tab do nothing (row 15).
                if p.is_minimized().unwrap_or(false) {
                    let _ = p.unminimize();
                }
                let (dx, dy, _, _) = panel_rect(&app, &side);
                let (tx, ty) = LAST_POS.lock().unwrap().unwrap_or((dx, dy));
                if animate && !p.is_visible().unwrap_or(false) {
                    let from = offscreen_x(&app, &side);
                    let _ = p.set_position(tauri::Position::Logical(LogicalPosition::new(from, ty)));
                    let _ = p.show();
                    if !slide(p, from, tx, ty, gen) {
                        return;
                    }
                }
                let _ = p.set_position(tauri::Position::Logical(LogicalPosition::new(tx, ty)));
                if !p.is_visible().unwrap_or(false) {
                    let _ = p.show();
                }
                if focus {
                    let _ = p.set_focus();
                }
            }
        }
        let _ = app.emit_to("panel", "panel://tucked", json!({"tucked": tucked}));
    });
}

/// Snapshot for the debug probe and tests.
pub fn panel_state(app: &AppHandle) -> serde_json::Value {
    let (visible, x, y) = app
        .get_webview_window("panel")
        .map(|w| {
            let (x, y) = logical_pos(&w).unwrap_or((0.0, 0.0));
            (w.is_visible().unwrap_or(false), x, y)
        })
        .unwrap_or((false, 0.0, 0.0));
    let tab_visible = app.get_webview_window("tab").map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
    let overlay = |label: &str| {
        app.get_webview_window(label)
            .map(|w| {
                let (x, y) = logical_pos(&w).unwrap_or((0.0, 0.0));
                let s = w.scale_factor().unwrap_or(1.0);
                let (ww, hh) = w.outer_size().map(|z| (z.width as f64 / s, z.height as f64 / s)).unwrap_or((0.0, 0.0));
                json!({"visible": w.is_visible().unwrap_or(false), "x": x, "y": y, "w": ww, "h": hh})
            })
            .unwrap_or(json!(null))
    };
    json!({"tucked": is_tucked(), "visible": visible, "x": x, "y": y, "tab_visible": tab_visible, "underlines": overlay("underlines"), "card": overlay("card"), "gbutton": overlay("gbutton")})
}

pub fn dock_panel(app: &AppHandle, side: &str) {
    *LAST_POS.lock().unwrap() = None;
    if let Some(w) = app.get_webview_window("panel") {
        let (x, y, pw, ph) = panel_rect(app, side);
        let _ = w.set_size(tauri::Size::Logical(LogicalSize::new(pw, ph)));
        let _ = w.set_position(tauri::Position::Logical(LogicalPosition::new(x, y)));
    }
    if let Some(t) = app.get_webview_window("tab") {
        let (x, y, _, _) = tab_rect(app, side);
        let _ = t.set_position(tauri::Position::Logical(LogicalPosition::new(x, y)));
    }
}

pub fn create_windows(app: &AppHandle, side: &str) -> tauri::Result<()> {
    let (x, y, pw, ph) = panel_rect(app, side);
    WebviewWindowBuilder::new(app, "panel", WebviewUrl::App("index.html".into()))
        .title("GSpot")
        .inner_size(pw, ph)
        .min_inner_size(380.0, 520.0)
        .position(x, y)
        .always_on_top(true)
        .resizable(true)
        // macOS: the first click on a button acts while another app is in front (row 24).
        .accept_first_mouse(true)
        .theme(Some(tauri::Theme::Dark))
        .visible(false)
        .build()?;

    let (tx, ty, tw, th) = tab_rect(app, side);
    let t = WebviewWindowBuilder::new(app, "tab", WebviewUrl::App("index.html".into()))
        .title("")
        .inner_size(tw, th)
        .position(tx, ty)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    let _ = t;

    let g = WebviewWindowBuilder::new(app, "gbutton", WebviewUrl::App("index.html".into()))
        .title("")
        .inner_size(60.0, 60.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    let _ = g;

    let u = WebviewWindowBuilder::new(app, "underlines", WebviewUrl::App("index.html".into()))
        .title("")
        .inner_size(10.0, 10.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    // macOS: the layer never takes the mouse; hover.rs watches the pointer itself.
    // Windows: the host gives the window the shape of the drawn lines instead.
    #[cfg(not(windows))]
    let _ = u.set_ignore_cursor_events(true);
    #[cfg(windows)]
    set_shape(&u, &[]);

    WebviewWindowBuilder::new(app, "card", WebviewUrl::App("index.html".into()))
        .title("")
        .inner_size(320.0, 120.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: Duration = Duration::from_secs(5);

    #[test]
    fn a_press_in_another_app_folds_the_open_panel() {
        assert!(folds(true, false, false, LATER, false));
    }

    #[test]
    fn the_panel_stays_open_for_presses_on_gspot_or_when_the_person_keeps_it_open() {
        assert!(!folds(true, false, false, LATER, true), "a press on the panel, card, tab or G button");
        assert!(!folds(true, false, true, LATER, false), "Settings: keep the panel open");
        assert!(!folds(false, false, false, LATER, false), "no press: Accept may bring the other app to the front");
        assert!(!folds(true, true, false, LATER, false), "already folded");
    }

    #[test]
    fn the_click_that_opened_the_panel_does_not_fold_it() {
        assert!(!folds(true, false, false, Duration::from_millis(200), false));
        assert!(folds(true, false, false, OPEN_GRACE, false));
    }
}
