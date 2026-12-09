//! Google Docs in a browser (macOS).
//!
//! Docs paints its text on a canvas. The element with focus is a hidden typing
//! box (role textbox, label "Document content") inside the
//! `docs-texteventtarget-iframe`. Normally it holds no text, so GSpot read an
//! empty field and showed nothing. With Docs' braille support on (Cmd+Option+H,
//! a per-account Docs setting), Docs mirrors the whole document into that box:
//! one static text per line, laid out where the canvas draws the line.
//!
//! This module makes that box usable:
//! - it asks the browser for its full accessibility tree
//!   (`AXEnhancedUserInterface`, as VoiceOver does) and turns on braille
//!   support once when the box is empty;
//! - it maps between the box's value (`AXValue`, paragraphs split by "\n")
//!   and its selection index space (`AXSelectedTextRange`, `AXStringForRange`),
//!   which leaves out the "\n" between two filled paragraphs;
//! - it measures words through the per-line static texts: the box itself is
//!   1 pt tall and the browser answers its range bounds with an empty rect;
//! - Docs places those lines where the canvas draws them only with "screen
//!   magnifier support" on (otherwise far above the window); when no line
//!   lands in the window, GSpot turns it on through Docs' menu search
//!   (Option+/, "screen magnifier", Return), typing only once the search box
//!   has focus and pressing Return only on "Enable screen magnifier support";
//! - it clips underlines to the editor pane (`kix-appview-editor`);
//! - it applies a fix by selecting the range and pasting, then reads the box
//!   back to check it.

#![cfg(target_os = "macos")]

use crate::apply::{ApplyResult, Method};
use crate::ax::{self, AXElement};
use crate::geom::Rect;
use crate::textmap::slice_utf16;
use anyhow::{anyhow, Result};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

const ZWSP: char = '\u{200B}';
/// Upper bound on the nodes one walk visits (a long document has a few per line).
const MAX_NODES: usize = 12_000;
/// Rebuild the line map once typing has paused this long.
const SETTLE: Duration = Duration::from_millis(250);
/// How long the box must stay empty before GSpot turns on braille support
/// (a document that is still loading fills it by itself).
const BLANK_WAIT: Duration = Duration::from_millis(1200);
/// How long Docs gets to fill the box after braille support is turned on.
const BRAILLE_WAIT: Duration = Duration::from_millis(6000);

const KEY_H: u16 = 4;
const KEY_SLASH: u16 = 44;
const KEY_RETURN: u16 = 36;
const KEY_ESCAPE: u16 = 53;
/// How long Docs may take to move the lines after magnifier support is turned
/// on (about 5 s in tests). The menu entry is a toggle, so GSpot never presses
/// it twice: a second press would turn the setting off again.
const MAGNIFIER_WAIT: Duration = Duration::from_millis(15000);
/// Docs draws lines `spacing x the font's own line height` apart, but its
/// hidden copy uses CSS `line-height: 1.2 x spacing x size`. Docs lines the copy
/// up with the page only on the caret line, so the other lines drift away from
/// the text, about 4% of their distance from the caret. Measured for Arial,
/// the Docs default: page distance = 0.965 x copy distance (within 1 pt over
/// 16 lines, against 8 pt without it).
const LINE_RATIO: f64 = 0.965;
/// While waiting, look at the lines this often.
const PLACED_EVERY: Duration = Duration::from_millis(1000);
const FLAG_CMD: u64 = 0x0010_0000;
const FLAG_OPT: u64 = 0x0008_0000;

/// One line of the mirrored document: a static text and where it starts in the value.
struct Line {
    el: AXElement,
    start: usize,
    len: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Braille {
    /// Not looked at yet for this box.
    Unknown,
    /// Cmd+Option+H sent; `tries` presses so far.
    Pressed { at: Instant, tries: u8 },
    /// The box has text, or we gave up.
    Settled,
}

struct State {
    el: AXElement,
    /// Hash of the value last seen, and when it last changed.
    seen_hash: u64,
    seen_at: Instant,
    /// Value-space <-> index-space maps, built for `map_hash`.
    map_hash: u64,
    val_to_idx: Vec<usize>,
    idx_to_val: Vec<usize>,
    /// Lines, built for `lines_hash`.
    lines_hash: u64,
    lines: Vec<Line>,
    editor: Option<AXElement>,
    editor_tries: u8,
    braille: Braille,
    blank_since: Option<Instant>,
    /// Do the mapped lines sit inside the window? `None` until checked.
    placed: Option<bool>,
    magnifier: Magnifier,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Magnifier {
    Idle,
    /// Menu search run `tries` times (Return pressed or not); lines checked
    /// every `PLACED_EVERY` until `MAGNIFIER_WAIT`.
    Tried { at: Instant, tries: u8, pressed: bool, checked: Instant },
    GaveUp,
}

impl State {
    fn new(el: &AXElement) -> State {
        State {
            el: el.clone(),
            seen_hash: 0,
            seen_at: Instant::now(),
            map_hash: 0,
            val_to_idx: Vec::new(),
            idx_to_val: Vec::new(),
            lines_hash: 0,
            lines: Vec::new(),
            editor: None,
            editor_tries: 0,
            braille: Braille::Unknown,
            blank_since: None,
            placed: None,
            magnifier: Magnifier::Idle,
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Recent answers of `is_docs`, so the parent walk runs once per element.
static KNOWN: Mutex<Vec<(AXElement, bool)>> = Mutex::new(Vec::new());
/// Browsers (pids) already asked for their full accessibility tree.
static ENHANCED: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// Browsers (pids) where the magnifier entry was pressed: never press it again.
static MAGNIFIED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Is this the Docs typing box? Checks the iframe class first (language-free),
/// then the English label.
pub fn is_docs(el: &AXElement) -> bool {
    if let Ok(known) = KNOWN.lock() {
        if let Some((_, v)) = known.iter().find(|(e, _)| e.same_as(el)) {
            return *v;
        }
    }
    // With braille support on the box is a text area labelled "Document
    // content"; with it off, a plain group. Either way it sits in the
    // `docs-texteventtarget-iframe` (box -> iframe web area -> iframe).
    let role = el.role().unwrap_or_default();
    let mut yes = false;
    if role == "AXTextArea" || role == "AXGroup" {
        yes = role == "AXTextArea" && el.string("AXDescription").as_deref() == Some("Document content");
        if !yes {
            let web = el.parent().filter(|p| p.role().as_deref() == Some("AXWebArea"));
            if let Some(frame) = web.and_then(|w| w.parent()) {
                yes = frame.string_list("AXDOMClassList").iter().any(|c| c.starts_with("docs-texteventtarget-iframe"));
            }
        }
    }
    if let Ok(mut known) = KNOWN.lock() {
        if known.len() >= 16 {
            known.remove(0);
        }
        known.push((el.clone(), yes));
    }
    yes
}

/// Ask a browser for its full accessibility tree (once per process). Chrome
/// builds the web page tree only for assistive tech that sets this.
pub fn enhance(pid: i32) {
    let Ok(mut done) = ENHANCED.lock() else { return };
    if done.contains(&pid) {
        return;
    }
    done.push(pid);
    let app = AXElement::application(pid);
    let r = app.set_bool("AXEnhancedUserInterface", true);
    log::info!("google docs: full accessibility tree asked from pid {pid}: {r:?}");
}

/// No editable element has focus: if the window in front is a Google Docs
/// page, ask the browser for its full tree so the typing box shows up.
pub fn bootstrap(pid: i32) {
    if ENHANCED.lock().map(|d| d.contains(&pid)).unwrap_or(true) {
        return;
    }
    let app = AXElement::application(pid);
    let title = app.element("AXFocusedWindow").and_then(|w| w.string("AXTitle")).unwrap_or_default();
    if title.contains("Google Docs") {
        enhance(pid);
    }
}

fn blank(t: &str) -> bool {
    t.chars().all(|c| c == ZWSP || c == '\n')
}

/// The box's text for the checker. Keeps the maps fresh and turns on braille
/// support when the box is empty.
pub fn text(el: &AXElement, value: String) -> String {
    enhance(el.pid());
    let h = hash(&value);
    let mut guard = STATE.lock().unwrap();
    let st = match guard.as_mut() {
        Some(s) if s.el.same_as(el) => s,
        _ => {
            *guard = Some(State::new(el));
            guard.as_mut().unwrap()
        }
    };
    if h != st.seen_hash {
        st.seen_hash = h;
        st.seen_at = Instant::now();
    }
    let is_blank = blank(&value);
    if !is_blank {
        st.blank_since = None;
    } else if st.blank_since.is_none() {
        st.blank_since = Some(Instant::now());
    }
    let blank_long = st.blank_since.map(|t| t.elapsed() >= BLANK_WAIT).unwrap_or(false);
    match st.braille {
        Braille::Unknown if blank_long => {
            press_braille();
            st.braille = Braille::Pressed { at: Instant::now(), tries: 1 };
        }
        Braille::Unknown if is_blank => {}
        Braille::Unknown => st.braille = Braille::Settled,
        Braille::Pressed { .. } if !is_blank => {
            log::info!("google docs: braille support is on, the document text is readable");
            st.braille = Braille::Settled;
        }
        Braille::Pressed { at, tries } if at.elapsed() > BRAILLE_WAIT => {
            if tries < 2 {
                press_braille();
                st.braille = Braille::Pressed { at: Instant::now(), tries: tries + 1 };
            } else {
                log::warn!("google docs: the typing box stays empty after Cmd+Option+H");
                st.braille = Braille::Settled;
            }
        }
        _ => {}
    }
    if is_blank {
        return String::new();
    }
    if st.seen_at.elapsed() >= SETTLE {
        if st.map_hash != h {
            build_map(st, &value, h);
        }
        if st.lines_hash != h {
            build_lines(st, &value, h);
            st.placed = None;
        }
    }
    // Lines far outside the window: Docs places its mirror at the caret only
    // after the caret moves, and only with magnifier support on.
    if st.lines_hash == h && !st.lines.is_empty() && st.placed.is_none() {
        st.placed = lines_placed(st);
    }
    let pid = st.el.pid();
    let mut toggle = false;
    let quiet = st.seen_at.elapsed() >= Duration::from_millis(1000);
    if st.placed == Some(false) && st.lines_hash == h && quiet {
        let due = match st.magnifier {
            Magnifier::Idle => true,
            Magnifier::Tried { checked, .. } => checked.elapsed() >= PLACED_EVERY,
            Magnifier::GaveUp => false,
        };
        if due {
            // A caret step and back makes Docs re-place the mirror; text is not touched.
            nudge_caret(&st.el);
            sleep(Duration::from_millis(200));
            build_lines(st, &value, h);
            st.placed = lines_placed(st);
            let now = Instant::now();
            match (st.placed, st.magnifier) {
                (Some(true), _) => {
                    log::info!("google docs: the lines are on screen, underlines can be placed");
                    st.magnifier = Magnifier::Idle;
                }
                (_, Magnifier::Idle) => {
                    let pressed_before = MAGNIFIED.lock().map(|m| m.contains(&pid)).unwrap_or(true);
                    toggle = !pressed_before;
                    st.magnifier = Magnifier::Tried { at: now, tries: 0, pressed: pressed_before, checked: now };
                }
                (_, Magnifier::Tried { at, tries, pressed, .. }) => {
                    if !pressed && tries < 2 && !MAGNIFIED.lock().map(|m| m.contains(&pid)).unwrap_or(true) {
                        toggle = true;
                    } else if at.elapsed() >= MAGNIFIER_WAIT {
                        log::warn!("google docs: lines stay outside the window; turn on Tools > Accessibility > screen magnifier support");
                        st.magnifier = Magnifier::GaveUp;
                    } else {
                        st.magnifier = Magnifier::Tried { at, tries, pressed, checked: now };
                    }
                }
                _ => {}
            }
        }
    }
    if toggle {
        let tries = match st.magnifier {
            Magnifier::Tried { tries, .. } => tries + 1,
            _ => 1,
        };
        let box_el = st.el.clone();
        drop(guard);
        let pressed = enable_magnifier(&box_el);
        if pressed {
            if let Ok(mut m) = MAGNIFIED.lock() {
                m.push(pid);
            }
        }
        if let Ok(mut g) = STATE.lock() {
            if let Some(st) = g.as_mut().filter(|s| s.el.same_as(&box_el)) {
                let now = Instant::now();
                st.magnifier = Magnifier::Tried { at: now, tries, pressed, checked: now };
            }
        }
    }
    value
}

/// Move the caret one step and back (index space), so Docs re-places its
/// mirror at the caret. Text is not touched.
fn nudge_caret(el: &AXElement) {
    if let Some((l, n)) = el.range("AXSelectedTextRange") {
        let other = if l > 0 { l - 1 } else { l + 1 };
        let _ = el.set_range("AXSelectedTextRange", other, 0);
        sleep(Duration::from_millis(60));
        let _ = el.set_range("AXSelectedTextRange", l, n);
    }
}

/// Does any mapped line sit inside the window? `None` when no line answers.
fn lines_placed(st: &State) -> Option<bool> {
    let win = st.el.window().and_then(|w| w.frame())?;
    let mut answered = false;
    // A sample is enough: the lines on screen are a run of dozens.
    let step = (st.lines.len() / 200).max(1);
    for l in st.lines.iter().step_by(step) {
        if let Some(r) = l.el.bounds_for_range(0, l.len.min(4)) {
            if r.w >= 0.5 && r.h >= 0.5 {
                answered = true;
                if r.intersect(&win).is_some() {
                    return Some(true);
                }
            }
        }
    }
    answered.then_some(false)
}

/// Turn on Docs' screen magnifier support through its menu search. Types only
/// when the search box has focus, and presses Return only on the "Enable"
/// entry; anything else closes the search with Escape.
fn enable_magnifier(box_el: &AXElement) -> bool {
    let app = AXElement::application(box_el.pid());
    log::info!("google docs: turning on screen magnifier support through the menu search");
    ax::post_key(KEY_SLASH, FLAG_OPT);
    sleep(Duration::from_millis(500));
    // The search box, or (Chrome reports the active row) one of its result rows.
    let in_search = app
        .focused_element()
        .map(|f| f.role().as_deref() == Some("AXComboBox") || f.string_list("AXDOMClassList").iter().any(|c| c == "ac-row"))
        .unwrap_or(false);
    if !in_search {
        log::warn!("google docs: the menu search did not open");
        close_search(&app, box_el);
        return false;
    }
    ax::type_text("screen magnifier");
    sleep(Duration::from_millis(900));
    let row = app.focused_element().and_then(|f| f.string("AXValue")).unwrap_or_default();
    let pressed = row.starts_with("Enable") && row.contains("magnifier");
    if pressed {
        ax::post_key(KEY_RETURN, 0);
        sleep(Duration::from_millis(400));
    } else {
        log::warn!("google docs: menu search offered {row:?}, not the magnifier entry");
    }
    close_search(&app, box_el);
    pressed
}

/// Press Escape if the menu search still has focus (focus not back in the document).
fn close_search(app: &AXElement, box_el: &AXElement) {
    if let Some(f) = app.focused_element() {
        let in_search = f.role().as_deref() == Some("AXComboBox") || f.string_list("AXDOMClassList").iter().any(|c| c == "ac-row");
        if in_search && !f.same_as(box_el) {
            ax::post_key(KEY_ESCAPE, 0);
        }
    }
}

/// Docs' own shortcut for "Turn on braille support" (it also turns on screen
/// reader support). Sent only while the Docs box has focus.
fn press_braille() {
    log::info!("google docs: sending Cmd+Option+H to turn on braille support");
    ax::post_key(KEY_H, FLAG_CMD | FLAG_OPT);
}

/// The selection, in value space.
pub fn selection(el: &AXElement, raw: (usize, usize)) -> (usize, usize) {
    let guard = STATE.lock().unwrap();
    match guard.as_ref() {
        Some(st) if st.el.same_as(el) && !st.idx_to_val.is_empty() => {
            let at = |i: usize| st.idx_to_val[i.min(st.idx_to_val.len() - 1)];
            let s = at(raw.0);
            let e = at(raw.0 + raw.1);
            (s, e.saturating_sub(s))
        }
        _ => raw,
    }
}

/// Value-space range -> index-space range, building a fresh map when needed.
fn to_index(el: &AXElement, value: &str, loc: usize, len: usize) -> Option<(usize, usize)> {
    let h = hash(value);
    let mut guard = STATE.lock().unwrap();
    let st = match guard.as_mut() {
        Some(s) if s.el.same_as(el) => s,
        _ => {
            *guard = Some(State::new(el));
            guard.as_mut().unwrap()
        }
    };
    if st.map_hash != h {
        build_map(st, value, h);
    }
    if st.val_to_idx.is_empty() {
        return None;
    }
    let at = |i: usize| st.val_to_idx[i.min(st.val_to_idx.len() - 1)];
    let s = at(loc);
    let e = at(loc + len);
    Some((s, e.saturating_sub(s)))
}

fn build_map(st: &mut State, value: &str, h: u64) {
    st.map_hash = h;
    let v: Vec<u16> = value.encode_utf16().collect();
    let idx: Vec<u16> = match read_index_text(&st.el, &v) {
        Some(s) => s.encode_utf16().collect(),
        None => {
            st.val_to_idx.clear();
            st.idx_to_val.clear();
            log::warn!("google docs: could not read the index text");
            return;
        }
    };
    match align(&v, &idx) {
        Some((a, b)) => {
            st.val_to_idx = a;
            st.idx_to_val = b;
        }
        None => {
            log::warn!("google docs: value and index text do not line up ({} vs {} units)", v.len(), idx.len());
            st.val_to_idx.clear();
            st.idx_to_val.clear();
        }
    }
}

/// The text in index space. `AXStringForRange` fails for a range past the end,
/// and the index text is the value minus some "\n": search that window.
fn read_index_text(el: &AXElement, v: &[u16]) -> Option<String> {
    if v.is_empty() {
        return Some(String::new());
    }
    let newlines = v.iter().filter(|&&c| c == b'\n' as u16).count();
    let (mut lo, mut hi) = (v.len() - newlines, v.len());
    if el.string_for_range(0, lo).is_none() {
        lo = 0;
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if el.string_for_range(0, mid).is_some() {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    el.string_for_range(0, lo)
}

/// Line up the value with the index text, which may lack some "\n".
/// Returns (value -> index, index -> value), each one longer than its text.
pub fn align(v: &[u16], idx: &[u16]) -> Option<(Vec<usize>, Vec<usize>)> {
    let nl = b'\n' as u16;
    let mut v2i = vec![0usize; v.len() + 1];
    let mut i2v = vec![0usize; idx.len() + 1];
    let (mut i, mut j) = (0usize, 0usize);
    while i < v.len() {
        if j < idx.len() && v[i] == idx[j] {
            v2i[i] = j;
            i2v[j] = i;
            i += 1;
            j += 1;
        } else if v[i] == nl {
            v2i[i] = j;
            i += 1;
        } else {
            return None;
        }
    }
    if j != idx.len() {
        return None;
    }
    v2i[v.len()] = j;
    i2v[idx.len()] = v.len();
    Some((v2i, i2v))
}

/// Walk the box for its static texts (one per line) and find each in the value.
fn build_lines(st: &mut State, value: &str, h: u64) {
    st.lines_hash = h;
    let mut texts: Vec<(AXElement, String)> = Vec::new();
    let mut visited = 0usize;
    collect_texts(&st.el, &mut texts, &mut visited, 0);
    let v: Vec<u16> = value.encode_utf16().collect();
    let pieces: Vec<(AXElement, Vec<u16>)> = texts.into_iter().map(|(e, s)| (e, s.encode_utf16().collect())).collect();
    let spans = place(&v, pieces.iter().map(|(_, w)| w.as_slice()));
    st.lines = pieces
        .into_iter()
        .zip(spans)
        .filter_map(|((el, w), at)| at.map(|start| Line { el, start, len: w.len() }))
        .collect();
    log::debug!("google docs: {} lines mapped ({} nodes)", st.lines.len(), visited);
}

fn collect_texts(el: &AXElement, out: &mut Vec<(AXElement, String)>, visited: &mut usize, depth: usize) {
    if depth > 40 {
        return;
    }
    for c in el.children() {
        *visited += 1;
        if *visited > MAX_NODES {
            return;
        }
        if c.role().as_deref() == Some("AXStaticText") {
            if let Some(s) = c.string("AXValue") {
                out.push((c, s));
            }
        } else {
            collect_texts(&c, out, visited, depth + 1);
        }
    }
}

/// Where each piece sits in `v`, in order. A piece must start within a short
/// gap after the previous one (list markers and "\n" sit between lines);
/// blank pieces and pieces not found get `None`.
pub fn place<'a>(v: &[u16], pieces: impl Iterator<Item = &'a [u16]>) -> Vec<Option<usize>> {
    const GAP: usize = 64;
    let mut out = Vec::new();
    let mut cur = 0usize;
    for w in pieces {
        let is_blank = w.iter().all(|&c| c == b' ' as u16 || c == 0xA0 || c == b'\n' as u16 || c == ZWSP as u16);
        if w.is_empty() || is_blank || w.len() > v.len() {
            out.push(None);
            continue;
        }
        let last = (cur + GAP).min(v.len() - w.len());
        let found = (cur..=last.max(cur)).find(|&p| p + w.len() <= v.len() && &v[p..p + w.len()] == w);
        match found {
            Some(p) => {
                out.push(Some(p));
                cur = p + w.len();
            }
            None => out.push(None),
        }
    }
    out
}

/// Screen rects for a value-space range, one per line it touches. Empty while
/// the line map is out of date (typing), so no underline lands on the wrong word.
pub fn rects_for_range(el: &AXElement, loc: usize, len: usize) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut guard = STATE.lock().unwrap();
    let Some(st) = guard.as_mut().filter(|s| s.el.same_as(el)) else { return out };
    if st.lines_hash != st.seen_hash || st.lines.is_empty() || len == 0 || st.placed != Some(true) {
        return out;
    }
    let end = loc + len;
    let first = st.lines.partition_point(|l| l.start + l.len <= loc);
    // The 1-2 pt typing box sits on the caret line, where the copy is exact.
    let anchor = st.el.frame().filter(|f| f.h <= 6.0).map(|f| f.y);
    let mut asked = 0;
    for l in st.lines[first..].iter().take_while(|l| l.start < end) {
        let s = loc.max(l.start);
        let e = end.min(l.start + l.len);
        if e <= s {
            continue;
        }
        asked += 1;
        if let Some(mut r) = l.el.bounds_for_range(s - l.start, e - s) {
            if r.w >= 0.5 && r.h >= 0.5 {
                if let Some(a) = anchor {
                    r.y = page_y(a, r.y);
                }
                out.push(r);
            }
        }
    }
    if asked > 0 && out.is_empty() {
        // The lines were rebuilt by Docs (the elements went stale): map again next poll.
        st.lines_hash = 0;
    }
    out
}

/// Where Docs draws a line that its hidden copy puts at `y`, given the caret
/// line's `anchor` (the copy is exact there).
pub fn page_y(anchor: f64, y: f64) -> f64 {
    anchor + LINE_RATIO * (y - anchor)
}

/// The editor pane on screen, clipped to the window.
pub fn visible_frame(el: &AXElement) -> Option<Rect> {
    let editor = {
        let mut guard = STATE.lock().unwrap();
        let st = guard.as_mut().filter(|s| s.el.same_as(el))?;
        if st.editor.as_ref().and_then(|e| e.frame()).is_none() && st.editor_tries < 5 {
            st.editor_tries += 1;
            st.editor = find_editor(el);
        }
        st.editor.clone()
    };
    let mut vis = editor.and_then(|e| e.frame()).or_else(|| top_web_area(el).and_then(|w| w.frame()))?;
    if let Some(f) = el.window().and_then(|w| w.frame()) {
        vis = vis.intersect(&f)?;
    }
    Some(vis)
}

/// The page's own web area: the outermost `AXWebArea` above the box.
fn top_web_area(el: &AXElement) -> Option<AXElement> {
    let mut top = None;
    let mut cur = el.parent();
    for _ in 0..30 {
        let Some(c) = cur else { break };
        match c.role().as_deref() {
            Some("AXWebArea") => top = Some(c.clone()),
            Some("AXWindow") | Some("AXApplication") => break,
            _ => {}
        }
        cur = c.parent();
    }
    top
}

fn find_editor(el: &AXElement) -> Option<AXElement> {
    let root = top_web_area(el)?;
    let mut queue = std::collections::VecDeque::from([(root, 0usize)]);
    let mut seen = 0usize;
    while let Some((n, d)) = queue.pop_front() {
        seen += 1;
        if seen > 4000 {
            break;
        }
        if n.string_list("AXDOMClassList").iter().any(|c| c == "kix-appview-editor") {
            return Some(n);
        }
        if d < 14 {
            for c in n.children() {
                // The typing box's own frame holds no editor.
                queue.push_back((c, d + 1));
            }
        }
    }
    None
}

/// Replace a value-space range: select it in index space, paste, read back.
pub fn replace_range(el: &AXElement, pid: i32, loc: usize, len: usize, replacement: &str, before: &str) -> Result<ApplyResult> {
    let live = el.string("AXValue").ok_or_else(|| anyhow!("The document is no longer available."))?;
    let want = slice_utf16(before, loc, loc + len);
    if slice_utf16(&live, loc, loc + len) != want {
        return Err(anyhow!("The text changed since this suggestion was made. Try again."));
    }
    let (sl, sn) = to_index(el, &live, loc, len).ok_or_else(|| anyhow!("GSpot could not find this word in Google Docs. Try again."))?;
    ax::activate_app(pid);
    sleep(Duration::from_millis(150));
    let mut selected = false;
    for _ in 0..3 {
        if el.set_range("AXSelectedTextRange", sl, sn).is_ok() {
            sleep(Duration::from_millis(120));
            if el.string("AXSelectedText").as_deref() == Some(want.as_str()) || el.range("AXSelectedTextRange") == Some((sl, sn)) {
                selected = true;
                break;
            }
        }
        sleep(Duration::from_millis(80));
    }
    if !selected {
        return Err(anyhow!("Google Docs did not select the word. Try again."));
    }
    crate::apply::paste_text(replacement)?;
    let n = replacement.encode_utf16().count();
    for _ in 0..20 {
        sleep(Duration::from_millis(80));
        if let Some(now) = el.string("AXValue") {
            if slice_utf16(&now, loc, loc + n) == replacement && now.encode_utf16().count() + len == live.encode_utf16().count() + n {
                return Ok(ApplyResult { method: Method::Paste, new_text: now });
            }
        }
    }
    Err(anyhow!("Google Docs did not take the change. Press Cmd+Z if the text looks wrong."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn align_drops_newlines_between_filled_paragraphs() {
        // Value as Chrome reports it; index text as AXStringForRange reads it.
        let v = u("Hi im akrit,\nHi im mann \nand we\u{2019}re here.\n-Great but dmsn asking\nAkrit: ok");
        let i = u("Hi im akrit,\nHi im mann and we\u{2019}re here.\n-Great but dmsn askingAkrit: ok");
        let (v2i, i2v) = align(&v, &i).expect("aligns");
        let vs = String::from_utf16(&v).unwrap();
        let is = String::from_utf16(&i).unwrap();
        let at_v = vs.find("dmsn").unwrap();
        let at_i = is.find("dmsn").unwrap();
        assert_eq!(v2i[at_v], at_i);
        assert_eq!(i2v[at_i], at_v);
        assert_eq!(v2i[v.len()], i.len());
        assert_eq!(i2v[i.len()], v.len());
    }

    #[test]
    fn align_refuses_other_differences() {
        assert!(align(&u("abc\nd"), &u("abd")).is_none());
        assert!(align(&u("ab"), &u("abc")).is_none());
    }

    #[test]
    fn place_finds_lines_in_order_and_skips_blanks() {
        let v = u("Mann goes thru story:\n-Open-sourced cluely and flo\n-Great but dmsn asking");
        let pieces = [u("Mann goes thru story:"), u("Open-sourced "), u("cluely"), u(" and flo"), u("  "), u("Great but "), u("dmsn"), u(" asking")];
        let got = place(&v, pieces.iter().map(|p| p.as_slice()));
        let vs = String::from_utf16(&v).unwrap();
        assert_eq!(got[0], Some(0));
        assert_eq!(got[2], Some(vs.find("cluely").unwrap()));
        assert_eq!(got[4], None);
        assert_eq!(got[6], Some(vs.find("dmsn").unwrap()));
        assert_eq!(got[7], Some(vs.find(" asking").unwrap()));
    }

    #[test]
    fn page_y_is_exact_on_the_caret_line_and_closer_elsewhere() {
        assert_eq!(page_y(677.0, 677.0), 677.0);
        // Measured in Docs (Arial 11 pt): the copy put a line at 512, the page drew it 7.4 pt lower.
        assert!((page_y(677.0, 512.0) - 517.8).abs() < 0.1);
        assert!(page_y(677.0, 851.0) < 851.0);
    }

    #[test]
    fn blank_box_means_braille_off() {
        assert!(blank("\u{200B}\u{200B}"));
        assert!(blank(""));
        assert!(!blank("Hi"));
    }
}
