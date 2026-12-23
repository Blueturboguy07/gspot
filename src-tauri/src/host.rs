//! The host loop: watches the focused text field of whatever app is in front,
//! keeps the document model, runs the engine, and computes underline geometry.

use crate::platform::{self, Element, Rect};
use crate::engine::{Alert, Engine};
use crate::score;
use crate::settings::Settings;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const OUR_BUNDLE: &str = platform::OUR_APP_ID;

/// Apps whose text view is not a writing surface. A terminal shows its whole
/// transcript as one text area, so every line of it would be linted and
/// underlined (and the G button would sit on the shell). macOS bundle ids,
/// then Windows exe names (lower case, as `platform::frontmost_app` reports them).
pub const BUILT_IN_SKIP: &[&str] = &[
    "com.apple.Terminal",
    "com.googlecode.iterm2",
    "dev.warp.Warp-Stable",
    "dev.warp.Warp",
    "com.github.wez.wezterm",
    "org.alacritty",
    "io.alacritty",
    "net.kovidgoyal.kitty",
    "com.mitchellh.ghostty",
    "co.zeit.hyper",
    "com.apple.Console",
    "windowsterminal.exe",
    "openconsole.exe",
    "conhost.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "powershell_ise.exe",
    "wezterm-gui.exe",
    "alacritty.exe",
    "mintty.exe",
    "hyper.exe",
    "conemu.exe",
    "conemu64.exe",
    "tabby.exe",
    "warp.exe",
    "putty.exe",
    "kitty.exe",
    "ghostty.exe",
];

pub fn built_in_skip(bundle_id: &str) -> bool {
    BUILT_IN_SKIP.contains(&bundle_id)
}

/// Stay out of this app: a terminal, or one the user added to the skip list.
pub fn skipped_app(bundle_id: &str, settings: &crate::settings::Settings) -> bool {
    !bundle_id.is_empty() && (built_in_skip(bundle_id) || settings.skip_apps.iter().any(|a| a.bundle_id == bundle_id))
}
const POLL: Duration = Duration::from_millis(220);
const LINT_DEBOUNCE: Duration = Duration::from_millis(350);
/// Typing pause before the model judges the changed sentences.
const SPOT_DEBOUNCE: Duration = Duration::from_millis(3500);
/// Longer documents are spot-checked on demand only (the Spot check button).
const SPOT_MAX_WORDS: usize = 6000;
const MAX_CHARS: usize = 80_000;
const GBUTTON: f64 = 48.0;
const GBUTTON_INSET: f64 = 14.0;

#[derive(Clone, Debug, Serialize)]
pub struct HostDoc {
    pub id: String,
    pub app_name: String,
    pub bundle_id: String,
    pub pid: i32,
    pub role: String,
    pub text: String,
    pub sel_start: usize,
    pub sel_end: usize,
    pub selected_text: String,
    pub frame: Rect,
    pub visible: Rect,
    pub version: u64,
    pub active: bool,
    pub truncated: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Status {
    pub trusted: bool,
    pub frontmost: String,
    pub frontmost_bid: String,
    /// The app in front is one GSpot stays out of.
    pub skipped: bool,
    /// ... because it is a terminal (built in), not a user choice.
    pub skip_built_in: bool,
    pub has_doc: bool,
    pub linting: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnderlineRect {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub color: String,
    pub category: String,
    /// A whole-sentence (spot check) underline, drawn beneath word-level ones.
    #[serde(default)]
    pub sentence: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Geometry {
    pub origin_x: f64,
    pub origin_y: f64,
    pub width: f64,
    pub height: f64,
    pub rects: Vec<UnderlineRect>,
}

#[derive(Default)]
pub struct HostState {
    pub doc: Option<HostDoc>,
    pub element: Option<Element>,
    pub alerts: Vec<Alert>,
    pub all_alerts: Vec<Alert>,
    /// Sentence-level suggestions from the spot check (LLM), kept across Harper re-lints.
    pub spot_alerts: Vec<Alert>,
    pub spot_cache: crate::features::spotcheck::Cache,
    pub spot_running: bool,
    pub spot_doc_id: String,
    /// The person pressed Spot check in this field: show everything, not only the automatic check's few.
    pub spot_full: bool,
    pub spot_dirty: bool,
    pub spot_pending_since: Option<Instant>,
    /// Text hash the last automatic spot check was started for.
    pub spot_last_hash: u64,
    pub status: Status,
    pub geometry: Geometry,
    pub settings: Settings,
    pub history: Vec<crate::history::Session>,
    /// The suggestion card (hover.rs).
    pub card: crate::hover::Card,
    pub last_text_hash: u64,
    pub lint_pending_since: Option<Instant>,
    pub lint_dirty: bool,
    pub lost_focus_at: Option<Instant>,
    pub paused: bool,
    /// The highlighted text last read by copy (Google Docs on Windows, `uia::highlighted`).
    pub copied: String,
    /// Window labels whose webview reported it mounted (test introspection).
    pub ui_ready: Vec<String>,
    pub ui_log: Vec<String>,
}

pub type Shared = Arc<Mutex<HostState>>;

impl HostState {
    /// The list the panel shows: Harper + rule alerts, then spot-check
    /// sentences, minus everything dismissed. Word-level alerts come first so
    /// a hover over a word inside a flagged sentence opens the word's card.
    /// The host loop read `new_text` from the field, and it differs from the text GSpot last saw:
    /// engine alerts outside the changed stretch follow the text, alerts that touch it go. Before,
    /// every alert after the change went until the next check, so an Accept sent right after
    /// another one found no alert ("That suggestion is no longer available.", windows-2025 e2e).
    pub fn follow_read(&mut self, new_text: &str) {
        let Some(seen) = self.doc.as_ref().map(|d| d.text.clone()) else { return };
        if let Some((s, e, r)) = changed_stretch(&seen, new_text) {
            shift_alerts(&mut self.all_alerts, s, e, &r, &seen, None);
        }
    }

    pub fn visible_alerts(&self) -> Vec<Alert> {
        crate::features::spotcheck::merge_visible(&self.all_alerts, &self.spot_alerts, |h| self.settings.dismissed.contains(&h))
    }

    /// Check the document again at the next tick of the host loop. The loop reads no field
    /// while GSpot's own panel is in front, so an edit made from the panel asks for it here.
    pub fn request_lint(&mut self) {
        self.lint_dirty = true;
        self.lint_pending_since = Some(Instant::now().checked_sub(LINT_DEBOUNCE).unwrap_or_else(Instant::now));
        self.spot_dirty = true;
        self.spot_pending_since = Some(Instant::now());
    }

    /// GSpot replaced UTF-16 units `start..end` of `old_text` with `replacement` (Accept,
    /// Replace): the field now holds `new_text`. Every other alert follows the text at once
    /// (an alert inside the edited range goes), the accepted one goes from every list, and the
    /// engine checks the new text at the next tick. Without this, the next Accept used the old
    /// positions and put its fix one letter off (blind test r2, rows 2, 8 and 20).
    ///
    /// The host loop can read the field between the edit and this call, and then it has moved the
    /// alerts already (`follow_read`): the alerts follow the change from the text GSpot last saw.
    pub fn after_edit(&mut self, start: usize, end: usize, replacement: &str, old_text: &str, new_text: &str, accepted: Option<&str>) {
        let seen = self.doc.as_ref().filter(|d| !d.truncated).map(|d| d.text.clone()).unwrap_or_else(|| old_text.to_string());
        let (s, e, r) = if seen == old_text {
            (start, end, replacement.to_string())
        } else {
            changed_stretch(&seen, new_text).unwrap_or((0, 0, String::new()))
        };
        shift_alerts(&mut self.all_alerts, s, e, &r, &seen, accepted);
        shift_alerts(&mut self.spot_alerts, s, e, &r, &seen, accepted);
        if let Some(d) = self.doc.as_mut() {
            d.text = new_text.to_string();
            d.version += 1;
        }
        self.last_text_hash = hash_text(new_text);
        self.request_lint();
        self.alerts = self.visible_alerts();
    }
}

/// The UTF-16 units `start..end` of `old` that `new` has other text in place of, and that text.
/// None when the two are equal.
pub fn changed_stretch(old: &str, new: &str) -> Option<(usize, usize, String)> {
    if old == new {
        return None;
    }
    let a: Vec<u16> = old.encode_utf16().collect();
    let b: Vec<u16> = new.encode_utf16().collect();
    let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - p;
    let q = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    Some((p, a.len() - q, String::from_utf16_lossy(&b[p..b.len() - q])))
}

/// Move the alerts of `list` after a replacement of UTF-16 units `start..end` of `old_text`:
/// alerts before it stay, alerts after it move by the change in length, alerts that touch the
/// replaced text (and the accepted one) go.
pub fn shift_alerts(list: &mut Vec<Alert>, start: usize, end: usize, replacement: &str, old_text: &str, accepted: Option<&str>) {
    let d16 = replacement.encode_utf16().count() as isize - (end - start) as isize;
    let dch = replacement.chars().count() as isize - crate::textmap::slice_utf16(old_text, start, end).chars().count() as isize;
    let mv = |v: usize, d: isize| (v as isize + d).max(0) as usize;
    list.retain_mut(|a| {
        if accepted == Some(a.id.as_str()) {
            return false;
        }
        // Wholly before the edit (a zero-width alert right at its start is not).
        if a.u16_end < start || (a.u16_end == start && a.u16_end > a.u16_start) {
            return true;
        }
        if a.u16_start >= end {
            a.u16_start = mv(a.u16_start, d16);
            a.u16_end = mv(a.u16_end, d16);
            a.start = mv(a.start, dch);
            a.end = mv(a.end, dch);
            return true;
        }
        false
    });
}

/// The alert that a card names. A card shown before a re-check can carry an id that the re-check
/// replaced (the text was read again before the shift: Notepad in front, windows-2025 e2e); an
/// engine id is "<stable hash>-<char start>", so the same mistake nearest to that place is taken.
/// `locate` then checks its words in the text as it is now.
pub fn find_alert<'a>(alerts: &'a [Alert], id: &str) -> Option<&'a Alert> {
    if let Some(a) = alerts.iter().find(|a| a.id == id) {
        return Some(a);
    }
    let (hash, start) = id.split_once('-')?;
    let hash = u64::from_str_radix(hash, 16).ok()?;
    let start: usize = start.parse().ok()?;
    alerts
        .iter()
        .filter(|a| a.stable_hash == hash && a.start.abs_diff(start) <= 200)
        .min_by_key(|a| a.start.abs_diff(start))
}

/// A re-check keeps the id of an alert whose words are where an earlier alert of the same kind
/// was (after an Accept moved them): a card shown before the re-check still works.
pub fn keep_ids(new: &mut [Alert], old: &[Alert]) {
    for a in new.iter_mut() {
        if let Some(o) = old.iter().find(|o| o.stable_hash == a.stable_hash && o.u16_start == a.u16_start && o.u16_end == a.u16_end) {
            a.id = o.id.clone();
        }
    }
}

/// Where the alert's words are in `text` now: its own range when the words are still there,
/// else the nearest copy of the same words within a few characters (word edges kept).
/// None when the words are gone.
pub fn locate(text: &str, a: &Alert) -> Option<(usize, usize)> {
    if a.original.is_empty() {
        let ok = crate::textmap::slice_utf16(text, a.u16_start, a.u16_end) == a.original && a.u16_end <= text.encode_utf16().count();
        return ok.then_some((a.u16_start, a.u16_end));
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let want: Vec<u16> = a.original.encode_utf16().collect();
    let word = |u: Option<&u16>| u.and_then(|c| char::from_u32(*c as u32)).map(|c| c.is_alphanumeric()).unwrap_or(false);
    let first_word = a.original.chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
    let last_word = a.original.chars().last().map(|c| c.is_alphanumeric()).unwrap_or(false);
    // The same words at `i`, not part of a longer word.
    let fits = |i: usize| {
        i + want.len() <= units.len()
            && units[i..i + want.len()] == want[..]
            && !(first_word && i > 0 && word(units.get(i - 1)))
            && !(last_word && word(units.get(i + want.len())))
    };
    if fits(a.u16_start) {
        return Some((a.u16_start, a.u16_start + want.len()));
    }
    const NEAR: usize = 80;
    let lo = a.u16_start.saturating_sub(NEAR);
    let hi = (a.u16_start + NEAR).min(units.len().saturating_sub(want.len()));
    let mut best: Option<usize> = None;
    for i in lo..=hi {
        if fits(i) && best.map(|b| i.abs_diff(a.u16_start) < b.abs_diff(a.u16_start)).unwrap_or(true) {
            best = Some(i);
        }
    }
    best.map(|i| (i, i + want.len()))
}

pub fn hash_text(s: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub fn spawn(app: AppHandle, shared: Shared) {
    std::thread::Builder::new()
        .name("host-loop".into())
        .spawn(move || {
            let mut engine = Engine::new();
            let watcher = platform::Watcher::new();
            let mut last_geom_sig = String::new();
            let mut last_status_sig = String::new();
            loop {
                let t0 = Instant::now();
                tick(&app, &shared, &watcher, &mut engine, &mut last_geom_sig, &mut last_status_sig);
                let spent = t0.elapsed();
                if spent < POLL {
                    std::thread::sleep(POLL - spent);
                }
            }
        })
        .expect("host loop thread");
}

fn tick(app: &AppHandle, shared: &Shared, watcher: &platform::Watcher, engine: &mut Engine, last_geom_sig: &mut String, last_status_sig: &mut String) {
    let trusted = platform::is_trusted();
    let front = platform::frontmost_app();
    let (front_pid, front_bid, front_name) = front.clone().unwrap_or((0, String::new(), String::new()));
    let ours = front_bid == OUR_BUNDLE || front_pid == std::process::id() as i32;

    let (paused, skipped, built_in) = shared
        .lock()
        .map(|s| (s.paused, skipped_app(&front_bid, &s.settings), built_in_skip(&front_bid)))
        .unwrap_or((false, false, false));

    // 1. Resolve the focused editable element (unless we are in front: keep the last one).
    let mut focused: Option<(Element, String)> = None;
    if trusted && !ours && !paused && !skipped {
        focused = watcher.focused_editable();
    }

    let mut doc_event: Option<HostDoc> = None;
    let mut alerts_event: Option<Vec<Alert>> = None;
    let mut sel_event: Option<(usize, usize, String)> = None;
    let mut clear_overlays = false;
    let mut doc_cleared = false;
    let mut spot_job: Option<crate::settings::LlmConfig> = None;

    {
        let mut st = shared.lock().unwrap();
        st.status.trusted = trusted;
        st.status.frontmost = front_name.clone();
        st.status.frontmost_bid = front_bid.clone();
        st.status.skipped = skipped;
        st.status.skip_built_in = built_in;
        // The app the document lives in was just added to the skip list: let it go.
        if st.doc.as_ref().map(|d| skipped_app(&d.bundle_id, &st.settings)).unwrap_or(false) {
            st.doc = None;
            st.element = None;
            st.alerts.clear();
            st.all_alerts.clear();
            st.spot_alerts.clear();
            st.spot_doc_id.clear();
            st.status.has_doc = false;
            clear_overlays = true;
            doc_cleared = true;
            alerts_event = Some(vec![]);
        }

        if let Some((el, role)) = focused {
            // Switched element?
            let same = st.element.as_ref().map(|e| e.same_as(&el)).unwrap_or(false);
            if !same {
                st.element = Some(el.clone());
                st.doc = None;
                st.alerts.clear();
                st.all_alerts.clear();
                st.spot_alerts.clear();
                st.spot_doc_id.clear();
                st.spot_full = false;
                st.spot_dirty = false;
                st.spot_last_hash = 0;
                st.last_text_hash = 0;
                st.lint_dirty = false;
                alerts_event = Some(vec![]);
            }
            st.lost_focus_at = None;
            let text = platform::text(&el).unwrap_or_default();
            let truncated = text.chars().count() > MAX_CHARS;
            let text: String = if truncated { text.chars().take(MAX_CHARS).collect() } else { text };
            let (sel_start, sel_len) = platform::selection(&el).unwrap_or((0, 0));
            let frame = el.frame().unwrap_or_default();
            let visible = platform::visible_frame(&el, frame);
            let h = hash_text(&text);
            let changed = h != st.last_text_hash;
            let selected_text = crate::textmap::slice_utf16(&text, sel_start, sel_start + sel_len);
            let doc_id = format!("{}-{}", el.pid(), el.identity_hash());
            let version = st.doc.as_ref().map(|d| d.version).unwrap_or(0) + if changed { 1 } else { 0 };
            let prev_sel = st.doc.as_ref().map(|d| (d.sel_start, d.sel_end));
            let doc = HostDoc {
                id: doc_id,
                app_name: front_name.clone(),
                bundle_id: front_bid.clone(),
                pid: front_pid,
                role,
                text: text.clone(),
                sel_start,
                sel_end: sel_start + sel_len,
                selected_text: selected_text.clone(),
                frame,
                visible,
                version,
                active: true,
                truncated,
            };
            if changed {
                st.follow_read(&text);
                st.last_text_hash = h;
                st.lint_pending_since = Some(Instant::now());
                st.lint_dirty = true;
                st.spot_dirty = true;
                st.spot_pending_since = Some(Instant::now());
                // Keep existing alerts only if they still match their original text (cheap
                // re-validation); spot-check sentences follow the text if they moved.
                let text_ref = &text;
                st.all_alerts.retain(|a| crate::textmap::slice_utf16(text_ref, a.u16_start, a.u16_end) == a.original);
                crate::features::spotcheck::re_anchor(&mut st.spot_alerts, text_ref);
                st.alerts = st.visible_alerts();
                doc_event = Some(doc.clone());
            } else if st.doc.is_none() {
                doc_event = Some(doc.clone());
            }
            if prev_sel != Some((sel_start, sel_start + sel_len)) {
                sel_event = Some((sel_start, sel_start + sel_len, selected_text));
            }
            st.doc = Some(doc);
            st.status.has_doc = true;
        } else if st.doc.is_some() {
            // No editable element in front. Keep the last document for the panel.
            if !ours {
                if st.lost_focus_at.is_none() {
                    st.lost_focus_at = Some(Instant::now());
                }
                let expired = st.lost_focus_at.map(|t| t.elapsed() > Duration::from_millis(900)).unwrap_or(false);
                if let Some(d) = st.doc.as_mut() {
                    if expired && d.active {
                        d.active = false;
                        clear_overlays = true;
                        doc_event = Some(d.clone());
                    }
                }
            }
        }

        // 2. Debounced lint.
        if st.lint_dirty && st.lint_pending_since.map(|t| t.elapsed() >= LINT_DEBOUNCE).unwrap_or(false) {
            if let Some(d) = st.doc.clone() {
                st.status.linting = true;
                let all = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.check(&d.text))) {
                    Ok(mut v) => {
                        keep_ids(&mut v, &st.all_alerts);
                        v
                    }
                    Err(_) => {
                        log::error!("engine panicked on a {}-char document; keeping previous alerts", d.text.len());
                        st.all_alerts.clone()
                    }
                };
                st.all_alerts = all;
                st.alerts = st.visible_alerts();
                st.lint_dirty = false;
                st.status.linting = false;
                alerts_event = Some(st.alerts.clone());
                // history
                let sc = score::compute(&d.text, &st.alerts);
                let session = crate::history::Session {
                    doc_id: d.id.clone(),
                    app_name: d.app_name.clone(),
                    bundle_id: d.bundle_id.clone(),
                    title: crate::history::title_from_text(&d.text),
                    words: sc.words,
                    score: sc.overall,
                    last_seen: chrono::Utc::now().timestamp(),
                };
                if sc.words >= 3 {
                    crate::history::upsert(&mut st.history, session);
                    crate::history::save(&st.history);
                }
            }
        }
    }

    // 2b. Debounced spot check: once typing pauses, the model judges the
    // sentences that changed (the cache keeps the rest). Runs for any panel
    // view and for a tucked panel; the result arrives as host://alerts.
    {
        let mut st = shared.lock().unwrap();
        if st.settings.auto_spot_check && st.spot_dirty && !st.lint_dirty && !st.spot_running && st.spot_pending_since.map(|t| t.elapsed() >= SPOT_DEBOUNCE).unwrap_or(false) {
            if let Some(d) = st.doc.as_ref().filter(|d| d.active) {
                let words = score::word_count(&d.text);
                let hash = st.last_text_hash;
                st.spot_dirty = false;
                if (8..=SPOT_MAX_WORDS).contains(&words) && hash != st.spot_last_hash {
                    if let Ok(cfg) = crate::commands::effective_llm(&st.settings) {
                        st.spot_last_hash = hash;
                        spot_job = Some(cfg);
                    }
                }
            }
        }
    }
    if let Some(cfg) = spot_job {
        let (a, s) = (app.clone(), shared.clone());
        tauri::async_runtime::spawn(async move { crate::commands::spot_check_auto(a, s, cfg).await });
    }

    // 3. Emit document/alert/selection events.
    if let Some(d) = &doc_event {
        let _ = app.emit("host://document", d);
    }
    if doc_cleared {
        let _ = app.emit("host://document", Option::<HostDoc>::None);
    }
    if let Some(a) = &alerts_event {
        let _ = app.emit("host://alerts", a);
    }
    if let Some((s, e, t)) = &sel_event {
        let _ = app.emit("host://selection", serde_json::json!({"start": s, "end": e, "text": t}));
    }

    // 4. Geometry + overlays.
    let (doc, element, alerts, show_gbutton, show_underlines) = {
        let st = shared.lock().unwrap();
        (st.doc.clone(), st.element.clone(), st.alerts.clone(), st.settings.show_gbutton, st.settings.show_underlines)
    };
    let active_doc = doc.as_ref().filter(|d| d.active && !clear_overlays);
    match (active_doc, element) {
        (Some(d), Some(el)) => {
            let vis = d.visible;
            let big_enough = vis.w >= 60.0 && vis.h >= 28.0;
            let mut geometry = Geometry { origin_x: vis.x, origin_y: vis.y, width: vis.w, height: vis.h, rects: vec![] };
            if big_enough && show_underlines {
                // Advice with no fix stays in the panel: an underline promises something to accept.
                for a in alerts.iter().filter(|a| !a.suggestions.is_empty()).take(80) {
                    for r in platform::rects_for_range(&el, a.u16_start, a.u16_end.saturating_sub(a.u16_start).max(1)) {
                        if let Some(c) = r.intersect(&vis) {
                            geometry.rects.push(UnderlineRect {
                                id: a.id.clone(),
                                x: c.x - vis.x,
                                y: c.y - vis.y,
                                w: c.w,
                                h: c.h,
                                color: a.category.color().into(),
                                category: format!("{:?}", a.category).to_lowercase(),
                                sentence: crate::features::spotcheck::whole_sentence(&a.kind),
                            });
                        }
                    }
                }
            }
            let sig = serde_json::to_string(&geometry).unwrap_or_default();
            if sig != *last_geom_sig {
                *last_geom_sig = sig;
                shared.lock().unwrap().geometry = geometry.clone();
                let _ = app.emit_to("underlines", "host://geometry", &geometry);
            }
            if let Some(w) = app.get_webview_window("underlines") {
                if big_enough && show_underlines {
                    let _ = w.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(vis.x, vis.y)));
                    let _ = w.set_size(tauri::Size::Logical(tauri::LogicalSize::new(vis.w.max(1.0), vis.h.max(1.0))));
                    // macOS: the layer ignores the mouse for good (overlay::create_windows).
                    #[cfg(windows)]
                    {
                        // Only the drawn lines (the UI paints 2 pt at the bottom of each rect);
                        // everything else, the letters above them included, belongs to the app below.
                        let shape: Vec<Rect> = geometry.rects.iter().map(|r| Rect { x: r.x, y: r.y + r.h - 2.0, w: r.w, h: 3.0 }).collect();
                        crate::overlay::set_shape(&w, &shape);
                    }
                    if !w.is_visible().unwrap_or(false) {
                        crate::overlay::show_passive(&w);
                    }
                } else if w.is_visible().unwrap_or(false) {
                    let _ = w.hide();
                }
            }
            if let Some(w) = app.get_webview_window("gbutton") {
                if big_enough && show_gbutton && vis.h >= GBUTTON + 2.0 * GBUTTON_INSET {
                    let x = vis.x + vis.w - GBUTTON - GBUTTON_INSET;
                    let y = vis.y + vis.h - GBUTTON - GBUTTON_INSET;
                    let _ = w.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(x, y)));
                    if !w.is_visible().unwrap_or(false) {
                        crate::overlay::show_passive(&w);
                    }
                } else if w.is_visible().unwrap_or(false) {
                    let _ = w.hide();
                }
            }
        }
        _ => {
            for label in ["underlines", "gbutton"] {
                if let Some(w) = app.get_webview_window(label) {
                    if w.is_visible().unwrap_or(false) {
                        let _ = w.hide();
                    }
                }
            }
            if !last_geom_sig.is_empty() {
                last_geom_sig.clear();
                shared.lock().unwrap().geometry = Geometry::default();
                let _ = app.emit_to("underlines", "host://geometry", Geometry::default());
            }
        }
    }

    // 5. Status (only when changed).
    let status = shared.lock().unwrap().status.clone();
    let ssig = format!("{}|{}|{}|{}|{}", status.trusted, status.frontmost, status.has_doc, status.skipped, status.frontmost_bid);
    if ssig != *last_status_sig {
        *last_status_sig = ssig;
        let _ = app.emit("host://status", &status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_skipped_and_the_user_list_adds_apps() {
        let mut s = crate::settings::Settings::default();
        assert!(skipped_app("com.apple.Terminal", &s));
        assert!(skipped_app("com.googlecode.iterm2", &s));
        assert!(built_in_skip("com.mitchellh.ghostty"));
        assert!(skipped_app("windowsterminal.exe", &s));
        assert!(skipped_app("powershell.exe", &s));
        assert!(!skipped_app("notepad.exe", &s));
        assert!(!skipped_app("com.apple.Notes", &s));
        assert!(!skipped_app("", &s), "no app in front is not a skip");
        s.skip_apps.push(crate::settings::SkipApp { bundle_id: "com.apple.Notes".into(), name: "Notes".into() });
        assert!(skipped_app("com.apple.Notes", &s));
        assert!(!built_in_skip("com.apple.Notes"), "a user choice is not built in");
    }

    fn alert(id: &str, text: &str, original: &str, fix: &str) -> Alert {
        let u = text.find(original).unwrap();
        let s16 = text[..u].encode_utf16().count();
        let c = text[..u].chars().count();
        Alert {
            id: id.into(),
            category: crate::engine::Category::Correctness,
            kind: "test".into(),
            title: "t".into(),
            message: "m".into(),
            start: c,
            end: c + original.chars().count(),
            u16_start: s16,
            u16_end: s16 + original.encode_utf16().count(),
            original: original.into(),
            suggestions: vec![fix.into()],
            priority: 0,
            stable_hash: 0,
        }
    }

    /// Blind test r2, row 2: in Notepad the second and third Accept wrote into the wrong
    /// place ("farther.Therer", "needtoo"), because the other alerts kept old offsets.
    #[test]
    fn accepting_one_alert_moves_the_others_so_each_accept_lands_right() {
        let mut text = "I dicuss it. Their car is too fast.".to_string();
        let mut list = vec![alert("a1", &text, "dicuss", "discuss"), alert("a2", &text, "Their", "There"), alert("a3", &text, "too", "to")];
        for id in ["a1", "a2", "a3"] {
            let a = list.iter().find(|a| a.id == id).unwrap().clone();
            let (s, e) = locate(&text, &a).expect("the words are where the alert says");
            assert_eq!((s, e), (a.u16_start, a.u16_end), "{id} was shifted to its words");
            let new = crate::textmap::splice_utf16(&text, s, e - s, &a.suggestions[0]);
            shift_alerts(&mut list, s, e, &a.suggestions[0], &text, Some(id));
            text = new;
        }
        assert_eq!(text, "I discuss it. There car is to fast.");
        assert!(list.is_empty());
    }

    #[test]
    fn the_stretch_that_changed_is_found() {
        assert_eq!(changed_stretch("I dicuss it.", "I discuss it."), Some((4, 4, "s".into())));
        assert_eq!(changed_stretch("Their is", "There are"), Some((3, 8, "re are".into())));
        assert_eq!(changed_stretch("aaa", "aaaa"), Some((3, 3, "a".into())));
        assert_eq!(changed_stretch("same", "same"), None);
    }

    fn doc_with(text: &str) -> HostDoc {
        HostDoc {
            id: "d".into(),
            app_name: "Notepad".into(),
            bundle_id: "notepad.exe".into(),
            pid: 1,
            role: "AXTextArea".into(),
            text: text.into(),
            sel_start: 0,
            sel_end: 0,
            selected_text: String::new(),
            frame: Rect::default(),
            visible: Rect::default(),
            version: 1,
            active: true,
            truncated: false,
        }
    }

    /// windows-2025 e2e (CI run 48971477189): three Accepts sent at once. The host loop read the
    /// field after the first Accept and before its after_edit; it dropped the alerts after the
    /// change, so the second and third Accept said "That suggestion is no longer available."
    #[test]
    fn an_accept_right_after_another_finds_its_alert_when_the_loop_read_the_field_first() {
        let text = "I dicuss it. Their car is too fast.";
        let mut st = HostState::default();
        st.doc = Some(doc_with(text));
        st.all_alerts = vec![alert("a1", text, "dicuss", "discuss"), alert("a2", text, "Their", "There"), alert("a3", text, "too", "to")];
        let a1 = st.all_alerts[0].clone();
        let new = crate::textmap::splice_utf16(text, a1.u16_start, a1.u16_end - a1.u16_start, "discuss");
        // The loop reads the field first (tick), then the Accept updates the model (after_edit).
        st.follow_read(&new);
        st.all_alerts.retain(|a| crate::textmap::slice_utf16(&new, a.u16_start, a.u16_end) == a.original);
        st.doc.as_mut().unwrap().text = new.clone();
        st.after_edit(a1.u16_start, a1.u16_end, "discuss", text, &new, Some("a1"));
        st.alerts = st.visible_alerts();
        let a2 = find_alert(&st.alerts, "a2").expect("the second Accept finds its alert");
        assert_eq!(crate::textmap::slice_utf16(&new, a2.u16_start, a2.u16_end), "Their", "not moved twice");
        let a3 = find_alert(&st.alerts, "a3").expect("the third Accept finds its alert");
        assert_eq!(crate::textmap::slice_utf16(&new, a3.u16_start, a3.u16_end), "too");
        assert!(find_alert(&st.alerts, "a1").is_none(), "the accepted alert is gone");
    }

    #[test]
    fn a_card_from_before_a_recheck_finds_its_mistake() {
        let text = "I discuss it. Their car.";
        let mut fresh = vec![alert("abc-14", text, "Their", "There")];
        fresh[0].stable_hash = 0xabc;
        fresh[0].id = "abc-14".into();
        assert_eq!(find_alert(&fresh, "abc-13").map(|a| a.id.as_str()), Some("abc-14"), "the old id, one character earlier");
        assert!(find_alert(&fresh, "abd-13").is_none(), "another mistake");
        assert!(find_alert(&fresh, "abc-900").is_none(), "too far away");
        assert!(find_alert(&fresh, "spot-1").is_none());
    }

    #[test]
    fn a_recheck_keeps_the_id_of_moved_words() {
        let text = "I dicuss it. Their car.";
        let a1 = alert("a1", text, "dicuss", "discuss");
        let mut list = vec![a1.clone(), alert("their-old-id", text, "Their", "There")];
        list[1].stable_hash = 0xabc;
        shift_alerts(&mut list, a1.u16_start, a1.u16_end, "discuss", text, Some("a1"));
        let new_text = "I discuss it. Their car.";
        let mut fresh = vec![alert("abc-14", new_text, "Their", "There")];
        fresh[0].stable_hash = 0xabc;
        keep_ids(&mut fresh, &list);
        assert_eq!(fresh[0].id, "their-old-id", "the card on screen still names this alert");
    }

    #[test]
    fn an_alert_inside_the_edit_is_dropped_and_one_before_it_stays() {
        let text = "Their is a teh dog.";
        let mut list = vec![alert("a1", text, "Their", "There"), alert("a2", text, "teh", "the"), alert("a3", text, "a teh", "the")];
        let (s, e) = (list[1].u16_start, list[1].u16_end);
        shift_alerts(&mut list, s, e, "the", text, Some("a2"));
        let ids: Vec<&str> = list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["a1"], "a3 overlaps the edit; a1 is before it");
    }

    #[test]
    fn locate_finds_moved_words_and_refuses_gone_ones() {
        let a = alert("a", "Their car.", "Their", "There");
        assert_eq!(locate("Oh. Their car.", &a), Some((4, 9)), "the text moved by 4");
        assert_eq!(locate("Theirs car.", &a), None, "part of a longer word is not a match");
        assert_eq!(locate("There car.", &a), None, "already fixed");
    }
}
