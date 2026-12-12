//! The suggestion card: when it opens, where it sits, when it goes away.
//!
//! The card is a small window of its own, next to the underlined words and never over
//! them, and the underline layer takes no mouse input. So a click or a drag on
//! underlined text always reaches the app the person writes in (2026-12-07: "whenever
//! one of the suggestions is up I can't touch the text behind it").
//!
//! The card keeps out of the way:
//!
//! * it opens only when the pointer comes to rest on an underline, not when it passes;
//! * a press anywhere outside it closes it, and that underline stays quiet until the
//!   pointer has left it;
//! * typing and scrolling close it, and it stays closed until the pointer moves again.

use crate::geom::Rect;
use crate::host::Shared;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// How long the pointer rests on an underline before the card opens.
const REST: Duration = Duration::from_millis(300);
/// A whole-sentence underline is easy to rest on by accident.
const REST_SENTENCE: Duration = Duration::from_millis(550);
/// The pointer may be outside the words and the card this long (it crosses the gap between them).
const LEAVE: Duration = Duration::from_millis(200);
/// Resting allows this much movement, in points.
const STILL: f64 = 6.0;
/// After typing or scrolling, the pointer counts as moved beyond this many points.
const UNPARK: f64 = 4.0;
/// Space between the words and the card.
const GAP: f64 = 6.0;
const EDGE: f64 = 8.0;
const FAST: Duration = Duration::from_millis(30);
const IDLE: Duration = Duration::from_millis(150);

/// One underlined stretch on one line, in screen points.
#[derive(Clone, Debug)]
pub struct Zone {
    pub id: String,
    pub rect: Rect,
    pub sentence: bool,
}

pub struct Input<'a> {
    pub now: Duration,
    pub pointer: (f64, f64),
    /// A mouse button is down.
    pub down: bool,
    /// A mouse button went down since the last step.
    pub pressed: bool,
    /// Changes whenever the text does.
    pub text: u64,
    pub zones: &'a [Zone],
    /// The card on screen.
    pub card: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Open(String),
    Close,
}

#[derive(Default)]
pub struct Hover {
    open: Option<(String, Rect)>,
    rest: Option<(String, (f64, f64), Duration)>,
    left: Option<Duration>,
    muted: Option<String>,
    parked: Option<(f64, f64)>,
    text: u64,
}

fn grown(r: &Rect, by: f64) -> Rect {
    Rect { x: r.x - by, y: r.y - by, w: r.w + 2.0 * by, h: r.h + 2.0 * by }
}

fn far(a: (f64, f64), b: (f64, f64), limit: f64) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) > limit
}

/// The box around every line of one underline.
pub fn bounds(zones: &[Zone], id: &str) -> Option<Rect> {
    zones.iter().filter(|z| z.id == id).map(|z| z.rect).reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
    })
}

impl Hover {
    pub fn open(&self) -> Option<&str> {
        self.open.as_ref().map(|(id, _)| id.as_str())
    }

    /// Close now (a button on the card was used) and wait for the pointer to move.
    pub fn close(&mut self, pointer: (f64, f64)) -> Option<Change> {
        self.rest = None;
        self.left = None;
        self.parked = Some(pointer);
        self.open.take().map(|_| Change::Close)
    }

    pub fn step(&mut self, i: &Input) -> Option<Change> {
        let (px, py) = i.pointer;
        let over_card = self.open.is_some() && i.card.map(|c| c.contains(px, py)).unwrap_or(false);
        // Word underlines come first in the list, so a word inside a flagged sentence wins.
        let hit = if over_card { None } else { i.zones.iter().find(|z| grown(&z.rect, 2.0).contains(px, py)) };

        if i.text != self.text {
            self.text = i.text;
            return self.close(i.pointer);
        }
        if (i.pressed || i.down) && !over_card {
            self.muted = hit.map(|z| z.id.clone());
            self.rest = None;
            self.left = None;
            return self.open.take().map(|_| Change::Close);
        }
        if let Some((id, at)) = &self.open {
            // Accepted, dismissed, scrolled or moved: the card would point at the wrong place.
            let moved = match bounds(i.zones, id) {
                Some(b) => far((b.x, b.y), (at.x, at.y), 3.0),
                None => true,
            };
            if moved {
                return self.close(i.pointer);
            }
            if over_card || grown(at, 2.0).contains(px, py) {
                self.left = None;
            } else if i.now - *self.left.get_or_insert(i.now) >= LEAVE {
                self.left = None;
                self.rest = None;
                self.open = None;
                return Some(Change::Close);
            }
        }

        let Some(z) = hit else {
            self.rest = None;
            if !over_card {
                self.muted = None;
            }
            return None;
        };
        if self.muted.as_deref() != Some(z.id.as_str()) {
            self.muted = None;
        }
        if let Some(p) = self.parked {
            if !far(p, i.pointer, UNPARK) {
                return None;
            }
            self.parked = None;
        }
        if self.muted.is_some() || self.open() == Some(z.id.as_str()) {
            self.rest = None;
            return None;
        }
        match &self.rest {
            Some((id, at, since)) if *id == z.id && !far(*at, i.pointer, STILL) => {
                if i.now - *since < if z.sentence { REST_SENTENCE } else { REST } {
                    return None;
                }
                self.rest = None;
                self.left = None;
                self.open = Some((z.id.clone(), bounds(i.zones, &z.id)?));
                Some(Change::Open(z.id.clone()))
            }
            _ => {
                self.rest = Some((z.id.clone(), i.pointer, i.now));
                None
            }
        }
    }
}

/// Below the words, or above them when the screen ends; near the pointer on a wide underline.
pub fn place(words: &Rect, pointer_x: f64, w: f64, h: f64, screen: &Rect) -> Rect {
    let x = (pointer_x - 40.0).max(words.x).min(screen.x + screen.w - w - EDGE).max(screen.x + EDGE);
    let below = words.y + words.h + GAP;
    let above = words.y - GAP - h;
    let y = if below + h <= screen.y + screen.h - EDGE || above < screen.y + EDGE { below } else { above };
    Rect { x, y, w, h }
}

/// What the rest of the app sees of the card.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Card {
    /// The underline the card is open for.
    pub open: Option<String>,
    /// The card on screen, in screen points.
    pub rect: Option<Rect>,
    /// The underline under the pointer, open or not (test introspection).
    pub hovered: Option<String>,
    pub over_card: bool,
    /// The card's own measure of its content, for the suggestion it was made for.
    #[serde(skip)]
    pub size: Option<(String, f64, f64)>,
    /// A button on the card was used.
    #[serde(skip)]
    pub close: bool,
}

pub fn spawn(app: AppHandle, shared: Shared) {
    std::thread::Builder::new()
        .name("hover-loop".into())
        .spawn(move || {
            let t0 = Instant::now();
            let mut hover = Hover::default();
            let mut presses = crate::platform::mouse_presses();
            // The suggestion the card window shows right now.
            let mut placed: Option<String> = None;
            loop {
                let busy = tick(&app, &shared, &mut hover, &mut presses, &mut placed, t0.elapsed());
                std::thread::sleep(if busy { FAST } else { IDLE });
            }
        })
        .expect("hover loop thread");
}

fn tick(app: &AppHandle, shared: &Shared, hover: &mut Hover, presses: &mut u64, placed: &mut Option<String>, now: Duration) -> bool {
    let (zones, text, card, size, close, keep_open) = {
        let mut st = shared.lock().unwrap();
        let g = &st.geometry;
        let zones: Vec<Zone> = g.rects.iter().map(|r| Zone { id: r.id.clone(), rect: Rect { x: g.origin_x + r.x, y: g.origin_y + r.y, w: r.w, h: r.h }, sentence: r.sentence }).collect();
        (zones, st.last_text_hash, st.card.rect, st.card.size.clone(), std::mem::take(&mut st.card.close), st.settings.keep_panel_open)
    };
    let total = crate::platform::mouse_presses();
    let pressed = total != *presses;
    *presses = total;
    if pressed {
        crate::overlay::fold_on_press(app, keep_open);
    }
    if zones.is_empty() && hover.open().is_none() && placed.is_none() {
        return false;
    }
    let Some(pointer) = crate::platform::mouse_location() else { return false };
    let input = Input { now, pointer, down: crate::platform::mouse_down(), pressed, text, zones: &zones, card };
    let mut change = if close { hover.close(pointer) } else { hover.step(&input) };
    // Our own panel can lie over the field; an underline beneath it is not being pointed at.
    if matches!(change, Some(Change::Open(_))) && crate::overlay::panel_at(app, pointer.0, pointer.1) {
        change = hover.close(pointer);
    }

    match &change {
        Some(Change::Open(id)) => {
            let alert = {
                let mut st = shared.lock().unwrap();
                st.card.open = Some(id.clone());
                st.card.size = None;
                st.alerts.iter().find(|a| a.id == *id).cloned()
            };
            let _ = app.emit_to("card", "host://card", &alert);
            let _ = app.emit_to("underlines", "host://open", Some(id));
        }
        Some(Change::Close) => {
            if let Some(w) = app.get_webview_window("card") {
                let _ = w.hide();
            }
            *placed = None;
            {
                let mut st = shared.lock().unwrap();
                st.card.open = None;
                st.card.rect = None;
                st.card.size = None;
            }
            let _ = app.emit_to("card", "host://card", Option::<crate::engine::Alert>::None);
            let _ = app.emit_to("underlines", "host://open", Option::<String>::None);
        }
        None => {}
    }

    // The card has measured itself: put its window beside the words.
    if let (Some(id), Some((for_id, w, h))) = (hover.open().map(str::to_string), size) {
        if for_id == id && placed.as_deref() != Some(id.as_str()) {
            if let (Some(words), Some(win)) = (bounds(&zones, &id), app.get_webview_window("card")) {
                let rect = place(&words, pointer.0, w, h, &crate::overlay::screen_at(app, pointer.0, pointer.1));
                crate::overlay::show_card(&win, &rect);
                shared.lock().unwrap().card.rect = Some(rect);
                *placed = Some(id);
            }
        }
    }

    let mut st = shared.lock().unwrap();
    st.card.over_card = st.card.rect.map(|r| r.contains(pointer.0, pointer.1)).unwrap_or(false);
    st.card.hovered = if st.card.over_card { None } else { zones.iter().find(|z| grown(&z.rect, 2.0).contains(pointer.0, pointer.1)).map(|z| z.id.clone()) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORD: (f64, f64) = (120.0, 110.0);
    const CARD: Rect = Rect { x: 100.0, y: 126.0, w: 200.0, h: 80.0 };

    fn zones() -> Vec<Zone> {
        vec![
            Zone { id: "word".into(), rect: Rect { x: 100.0, y: 100.0, w: 60.0, h: 20.0 }, sentence: false },
            Zone { id: "sentence".into(), rect: Rect { x: 50.0, y: 300.0, w: 400.0, h: 20.0 }, sentence: true },
            Zone { id: "sentence".into(), rect: Rect { x: 20.0, y: 320.0, w: 90.0, h: 20.0 }, sentence: true },
        ]
    }

    /// Steps every 30 ms, like the loop.
    struct Desk {
        h: Hover,
        zones: Vec<Zone>,
        now: u64,
        text: u64,
        card: Option<Rect>,
    }
    impl Desk {
        fn new() -> Desk {
            Desk { h: Hover::default(), zones: zones(), now: 0, text: 0, card: None }
        }
        fn step(&mut self, pointer: (f64, f64), down: bool, pressed: bool) -> Option<Change> {
            self.now += 30;
            let c = self.h.step(&Input { now: Duration::from_millis(self.now), pointer, down, pressed, text: self.text, zones: &self.zones, card: self.card });
            match &c {
                Some(Change::Open(_)) => self.card = Some(CARD),
                Some(Change::Close) => self.card = None,
                None => {}
            }
            c
        }
        fn stay(&mut self, pointer: (f64, f64), ms: u64) -> Vec<Change> {
            (0..ms / 30).filter_map(|_| self.step(pointer, false, false)).collect()
        }
        fn opened() -> Desk {
            let mut d = Desk::new();
            assert_eq!(d.stay(WORD, 600), vec![Change::Open("word".into())]);
            d
        }
    }

    #[test]
    fn the_card_opens_on_rest_and_not_on_the_way_past() {
        let mut d = Desk::new();
        for x in (90..170).step_by(8) {
            assert_eq!(d.step((x as f64, 110.0), false, false), None, "passing over the word");
        }
        assert!(d.stay(WORD, 240).is_empty(), "not at once");
        assert_eq!(d.stay(WORD, 200), vec![Change::Open("word".into())]);
        let mut d = Desk::new();
        assert!(d.stay((200.0, 310.0), 450).is_empty(), "a sentence takes longer");
        assert_eq!(d.stay((200.0, 310.0), 300), vec![Change::Open("sentence".into())]);
    }

    #[test]
    fn a_click_on_the_words_closes_the_card_and_keeps_them_quiet() {
        let mut d = Desk::opened();
        assert_eq!(d.step(WORD, true, true), Some(Change::Close));
        assert!(d.stay(WORD, 3000).is_empty(), "the caret is there now; no card over the next line");
        assert!(d.stay((400.0, 600.0), 90).is_empty());
        assert_eq!(d.stay(WORD, 600), vec![Change::Open("word".into())], "coming back asks again");
    }

    #[test]
    fn a_short_tap_counts_and_a_drag_never_opens_it() {
        let mut d = Desk::opened();
        assert_eq!(d.step(WORD, false, true), Some(Change::Close), "down and up between two looks");
        let mut d = Desk::new();
        assert_eq!(d.step((50.0, 110.0), true, true), None);
        for _ in 0..60 {
            assert_eq!(d.step(WORD, true, false), None, "selecting text across the word");
        }
        assert!(d.stay(WORD, 900).is_empty(), "nor when the button comes up there");
    }

    #[test]
    fn the_card_stays_while_the_pointer_is_on_it_and_goes_soon_after() {
        let mut d = Desk::opened();
        assert!(d.stay((120.0, 123.5), 120).is_empty(), "crossing the gap");
        assert!(d.stay((150.0, 160.0), 3000).is_empty(), "on the card");
        assert_eq!(d.step((150.0, 160.0), true, true), None, "a press on the card belongs to the card");
        assert!(d.stay((500.0, 160.0), 180).is_empty());
        assert_eq!(d.stay((500.0, 160.0), 120), vec![Change::Close]);
    }

    #[test]
    fn typing_scrolling_and_a_fixed_word_close_it() {
        let mut d = Desk::opened();
        d.text = 1;
        assert_eq!(d.step(WORD, false, false), Some(Change::Close));
        assert!(d.stay(WORD, 3000).is_empty(), "the pointer only lies there while the person types");
        assert_eq!(d.stay((128.0, 112.0), 600), vec![Change::Open("word".into())], "it moved: the person is pointing");
        for z in &mut d.zones {
            z.rect.y -= 12.0;
        }
        assert_eq!(d.step((128.0, 100.0), false, false), Some(Change::Close), "scrolled");
        let mut d = Desk::opened();
        d.zones.remove(0);
        assert_eq!(d.step((150.0, 160.0), false, false), Some(Change::Close), "the underline is gone");
    }

    #[test]
    fn a_word_inside_an_open_sentence_takes_over() {
        let mut d = Desk::new();
        d.zones.insert(0, Zone { id: "inner".into(), rect: Rect { x: 300.0, y: 300.0, w: 40.0, h: 20.0 }, sentence: false });
        d.stay((100.0, 310.0), 900);
        assert_eq!(d.h.open(), Some("sentence"));
        assert_eq!(d.stay((320.0, 310.0), 600), vec![Change::Open("inner".into())]);
    }

    #[test]
    fn the_card_sits_beside_the_words_and_on_the_screen() {
        let screen = Rect { x: 0.0, y: 0.0, w: 1440.0, h: 900.0 };
        let words = bounds(&zones(), "sentence").unwrap();
        assert_eq!(words, Rect { x: 20.0, y: 300.0, w: 430.0, h: 40.0 });
        let c = place(&words, 200.0, 280.0, 90.0, &screen);
        assert_eq!((c.x, c.y), (160.0, 346.0), "under the last line, near the pointer");
        assert!(c.intersect(&words).is_none(), "never over the words");
        let low = Rect { x: 1380.0, y: 860.0, w: 50.0, h: 20.0 };
        let c = place(&low, 1400.0, 280.0, 90.0, &screen);
        assert_eq!((c.x, c.y), (1152.0, 764.0), "above the words at the bottom of the screen, pulled in at the right");
        assert!(c.intersect(&low).is_none());
        let second = Rect { x: -1920.0, y: 0.0, w: 1920.0, h: 1080.0 };
        assert_eq!(place(&Rect { x: -1915.0, y: 50.0, w: 30.0, h: 20.0 }, -1900.0, 280.0, 90.0, &second).x, -1912.0, "a screen to the left");
    }
}
