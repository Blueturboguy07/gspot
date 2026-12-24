//! The rules of docs/INVARIANTS.md for Google Docs on Windows, each checked on generated documents
//! and highlights. Every generator starts from a fixed seed, so a run is the same every time; a failure
//! names the smallest example that went wrong.
use gspot_google_docs_tests::{
    commands::{replace_range, run_feature_inner, AppHandle, HostDoc, HostState, MadeFor, Shared, State},
    uia::{paste_in_a_box, Element},
    world::{desk, docs_clipboard_html, new_desk, Block, Kind, Page, SPAN},
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::new(());
fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

struct Rng(u64);
impl Rng {
    fn n(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.n(of.len())]
    }
    fn chance(&mut self, in_ten: usize) -> bool {
        self.n(10) < in_ten
    }
}

/// Every case that went wrong, the shortest first.
#[derive(Default)]
struct Wrong(Vec<(usize, String)>);
impl Wrong {
    fn check(&mut self, ok: bool, size: usize, what: impl FnOnce() -> String) {
        if !ok {
            self.0.push((size, what()));
        }
    }
    fn end(mut self, of: usize) {
        self.0.sort();
        let shown: Vec<&String> = self.0.iter().take(5).map(|(_, w)| w).collect();
        assert!(self.0.is_empty(), "{} failures in {of} cases. The smallest:\n{shown:#?}", self.0.len());
    }
}

const WORDS: &[&str] = &["tank", "oil", "Ann", "caf\u{e9}", "\u{65e5}\u{672c}", "\u{1f600}", "R&D", "<b>", "&amp;", "&#11;", "a\tb", "x  y", "spring.", "\"so\""];

fn words(r: &mut Rng) -> String {
    (0..1 + r.n(4)).map(|_| r.one(WORDS)).collect::<Vec<_>>().join(" ")
}

/// A Google Docs document: paragraphs, headings and list items, with indents, spaces at the ends,
/// Shift+Enter and empty paragraphs.
fn document(r: &mut Rng) -> (String, Vec<Block>) {
    let mut lines = vec![];
    let mut blocks = vec![];
    for _ in 0..1 + r.n(6) {
        let empty = r.chance(2);
        let mut line = String::new();
        if !empty {
            if r.chance(2) {
                line += r.one(&["  ", "\t", " "]);
            }
            line += &words(r);
            if r.chance(2) {
                line.push('\u{b}');
                line += &words(r);
            }
            if r.chance(2) {
                line.push(' ');
            }
        }
        lines.push(line);
        blocks.push(if empty { Block::Para } else { r.one(&[Block::Para, Block::Para, Block::Heading(1), Block::Heading(2), Block::Item(1), Block::Item(2)]) });
    }
    (lines.join("\n") + "\n", blocks)
}

/// The lines of a highlight and the breaks around them: b0 l1 b1 ... ln bn.
fn parts(sel: &str) -> (Vec<String>, Vec<String>) {
    let (mut lines, mut breaks) = (vec![], vec![String::new()]);
    let mut line = String::new();
    for c in sel.chars().map(Some).chain([None]) {
        match c {
            Some('\n') | Some('\u{b}') | None => {
                if !line.trim().is_empty() {
                    lines.push(std::mem::take(&mut line));
                    breaks.push(String::new());
                }
                line.clear();
                if let Some(c) = c {
                    breaks.last_mut().unwrap().push(c);
                }
            }
            Some(c) => line.push(c),
        }
    }
    (lines, breaks)
}
/// Spaces or tabs on a piece of a line that holds nothing else: GD1 does not say what becomes of them
/// (person.rs has a test of its own for them).
fn blank_piece(sel: &str) -> bool {
    sel.split(['\n', '\u{b}']).any(|l| !l.is_empty() && l.trim().is_empty())
}
fn highlight(r: &mut Rng, text: &str) -> Option<(usize, usize)> {
    let cuts: Vec<usize> = (0..=text.len()).filter(|i| text.is_char_boundary(*i)).collect();
    (0..50).find_map(|_| {
        let (a, b) = (r.one(&cuts), r.one(&cuts));
        let (mut a, mut b) = (a.min(b), a.max(b));
        // Whole paragraphs, as a triple click or a drag past the end takes them.
        if r.chance(3) {
            a = text[..a].rfind('\n').map_or(0, |i| i + 1);
            b = text[b..].find('\n').map_or(text.len(), |i| b + i + 1);
        }
        let sel = &text[a..b];
        (!sel.trim().is_empty() && !blank_piece(sel)).then_some((a, b))
    })
}

fn docs(text: &str, blocks: &[Block], highlight: (usize, usize)) -> Page {
    Page { window: 1, kind: Kind::Drawn, above: vec!["", "about:blank", "https://docs.google.com/document/d/1aBcD/edit"], text: text.into(), highlight, password: false, view_only: false, copy_takes: 30, paste_takes: 40, stopped_programs: 0, waits_for_owner: 0, grabbed_after_copy: 0, grabbed_after_paste: 0, html: None, copy_adds: ("", ""), blocks: blocks.to_vec(), reselect_after_paste: None }
}
fn box_of(window: isize, text: &str) -> Page {
    let mut p = docs(text, &[], (0, 0));
    (p.window, p.kind, p.above) = (window, Kind::Plain, vec!["", ""]);
    p
}
fn look() -> Shared {
    let (front, p) = { let d = desk(); (d.front, d.pages[d.front].clone()) };
    let doc = HostDoc { id: format!("box{front}"), text: if p.kind == Kind::Drawn { String::new() } else { p.text.clone() }, active: true, ..Default::default() };
    Arc::new(Mutex::new(HostState { doc: Some(doc), element: Some(Element::of(front)), ..Default::default() }))
}
fn start(shared: &Shared, tool: &str, args: Value) -> Result<Value, String> {
    let mut f = std::pin::pin!(run_feature_inner(&AppHandle, shared, tool, args));
    loop {
        if let std::task::Poll::Ready(v) = std::future::Future::poll(f.as_mut(), &mut std::task::Context::from_waker(std::task::Waker::noop())) {
            return v;
        }
    }
}
/// The press on Replace under an answer for Google Docs: the command that the panel calls.
fn replace(shared: &Shared, answer: &str, source: &str) -> Result<(), String> {
    let made_for: MadeFor = serde_json::from_value(json!({"doc": "box0", "text": "", "start": 0, "end": 0})).unwrap();
    replace_range(AppHandle, State(shared), 0, 0, answer.into(), Some(source.into()), made_for).map(|_| ())
}
fn later() {
    desk().pass(3_000);
}
type Clip = Vec<(String, Vec<u8>)>;
fn clipboard() -> Clip {
    let d = desk();
    let mut c: Clip = d.clip.iter().map(|(f, b)| (d.names.get(f).cloned().unwrap_or(f.to_string()), b.clone())).filter(|(n, _)| n != "ExcludeClipboardContentFromMonitorProcessing").collect();
    c.sort();
    c
}
fn put_on_clipboard(items: &[(&str, Vec<u8>)]) -> Clip {
    {
        let mut d = desk();
        let items = items.iter().map(|(n, b)| (n.parse().unwrap_or_else(|_| d.register(n)), b.clone())).collect();
        d.set_clip(items);
    }
    clipboard()
}
fn pastes() -> usize {
    desk().keys.iter().filter(|k| k.0 == 'V').count()
}
fn text_of(page: usize) -> String {
    desk().pages[page].text.clone()
}

/// An answer of `n` lines, with what models add around and between them.
fn answer(r: &mut Rng, n: usize) -> String {
    let lines: Vec<String> = (0..n).map(|_| words(r)).collect();
    let mut a = r.one(&["", "\n", " ", "\r\n\r\n"]).to_string();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            a += r.one(&["\n", "\n", "\n\n", "\r\n", "\n\n\n"]);
        }
        a += l;
    }
    a + r.one(&["", "\n", " ", "\n\n"])
}

/// GD1: what the highlight `sel` must have become.
fn exact(sel: &str, a: &str) -> String {
    let (lines, breaks) = parts(sel);
    let mut a = a.replace('\r', "").trim().to_string();
    let new: Vec<String> = a.split('\n').filter(|l| !l.trim().is_empty()).map(String::from).collect();
    let first = &lines[0];
    let last = &lines[lines.len() - 1];
    let indent = &first[..first.len() - first.trim_start().len()];
    let trail = &last[last.trim_end().len()..];
    let body = if new.len() == lines.len() {
        new.iter().enumerate().map(|(i, l)| if i > 0 { breaks[i].clone() + l } else { l.clone() }).collect()
    } else {
        if !sel.trim().replace('\u{b}', "\n").contains("\n\n") {
            while a.contains("\n\n") {
                a = a.replace("\n\n", "\n");
            }
        }
        a
    };
    format!("{}{indent}{body}{trail}{}", breaks[0], breaks[breaks.len() - 1])
}

/// GD1a: the HTML on the clipboard holds spans with no style but `pre-wrap`, and `<br>`, and nothing else.
fn only_plain_spans(html: &str) -> bool {
    let Some(inside) = html.split_once("<!--StartFragment-->").and_then(|(_, r)| r.split_once("<!--EndFragment-->")).map(|(i, _)| i) else { return false };
    // A Shift+Enter is written "&#11;", as measured.
    !inside.contains('\u{b}') && inside.split('<').skip(1).all(|t| {
        let tag = t.split_once('>').map_or("", |(t, _)| t);
        ["span style=\"white-space:pre-wrap\"", "/span", "br"].contains(&tag)
    })
}
/// The numbers of the Windows "HTML Format" header point at the page and at the highlight, in bytes.
fn offsets_right(html: &str) -> bool {
    let at = |name: &str| html.split_once(name).and_then(|(_, r)| r.get(1..11)).and_then(|n| n.parse::<usize>().ok());
    let (Some(a), Some(b), Some(c), Some(d)) = (at("StartHTML"), at("EndHTML"), at("StartFragment"), at("EndFragment")) else { return false };
    html.get(a..b).is_some_and(|p| p.starts_with("<html>") && p.ends_with("</html>")) && html.get(..c).is_some_and(|h| h.ends_with("<!--StartFragment-->")) && html.get(d..).is_some_and(|t| t.starts_with("<!--EndFragment-->"))
}

/// 500 rewrites of generated highlights: (exact document failures, GD1a failures, GD1a failures for
/// a Shift+Enter that is the only break).
fn rewrites() -> (Wrong, Wrong, Wrong) {
    let mut r = Rng(1);
    let (mut wrong, mut pasted_wrong, mut shift_wrong) = (Wrong::default(), Wrong::default(), Wrong::default());
    let mut done = 0;
    let (mut several, mut same, mut other, mut with_html) = (0, 0, 0, 0);
    while done < 500 {
        let (text, blocks) = document(&mut r);
        let Some((i, j)) = highlight(&mut r, &text) else { continue };
        let sel = &text[i..j];
        let n = parts(sel).0.len();
        let m = if r.chance(6) { n } else { 1 + r.n(4) };
        let a = answer(&mut r, m);
        if a.replace('\r', "").trim() == sel.replace('\u{b}', "\n").trim() {
            continue;
        }
        done += 1;
        (several, same, other) = (several + (n > 1) as usize, same + (m == n) as usize, other + (m != n) as usize);
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec()), ("HTML Format", b"<b>a phone number</b>".to_vec())]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let blocked = out["replace_blocked"].clone();
        let said = replace(&shared, &a, out["original"].as_str().unwrap());
        later();
        let s = exact(sel, &a);
        let expected = format!("{}{s}{}", &text[..i], &text[j..]);
        let got = text_of(0);
        let size = sel.len() + a.len();
        let what = |why: &str| format!("{why}\n document {text:?} {blocks:?}\n highlight {sel:?} at {i}\n answer {a:?}\n said {said:?}\n became   {got:?}\n expected {expected:?}");
        wrong.check(said.is_ok() && got == expected && blocked == json!(false), size, || what("GD1"));
        wrong.check(clipboard() == before, size, || what("A4: the clipboard changed"));
        // GD1a
        let mut p = s.clone();
        if parts(sel).1.last().unwrap().ends_with('\n') && p.ends_with('\n') {
            p.pop();
        }
        let pasted = desk().pasted.clone();
        let format = |name: &str| pasted.first().and_then(|c| c.iter().find(|(f, _)| f == name)).map(|(_, b)| String::from_utf8_lossy(b).into_owned());
        let html = format("HTML Format");
        if p.contains(['\n', '\u{b}']) {
            with_html += 1;
            let into = if p.contains('\n') { &mut pasted_wrong } else { &mut shift_wrong };
            into.check(pasted.len() == 1 && html.as_deref().is_some_and(|h| only_plain_spans(h) && offsets_right(h)), size, || what(&format!("GD1a: {p:?} was pasted with HTML {html:?}")));
        } else {
            pasted_wrong.check(pasted.len() == 1 && format("13").as_deref() == Some(p.as_str()), size, || what(&format!("GD1a: pasted {pasted:?}")));
        }
    }
    assert!(several > 50 && same > 50 && other > 50 && with_html > 50, "the generator must reach each case: {several} {same} {other} {with_html}");
    (wrong, pasted_wrong, shift_wrong)
}

#[test]
fn gd1_a_rewrite_leaves_the_document_as_it_was_outside_the_highlight() {
    let _t = turn();
    rewrites().0.end(500);
}

#[test]
fn gd1a_several_paragraphs_are_pasted_as_plain_spans_too() {
    let _t = turn();
    rewrites().1.end(500);
}

#[test]
fn gd1a_a_shift_enter_without_a_new_paragraph_is_pasted_as_plain_spans_too() {
    let _t = turn();
    rewrites().2.end(500);
}

#[test]
fn gd1_words_in_one_table_cell_leave_the_table_and_the_rest_alone() {
    let _t = turn();
    let mut r = Rng(2);
    let mut wrong = Wrong::default();
    for _ in 0..200 {
        let (before_cell, cell, after) = (words(&mut r), words(&mut r), words(&mut r));
        let text = format!("{before_cell}\n{cell}\n{after}\n");
        let blocks = [Block::Para, Block::Cell, Block::Para];
        let from = before_cell.len() + 1;
        // A triple click, the whole text, or some of it.
        let cuts: Vec<usize> = (from..=from + cell.len()).filter(|i| text.is_char_boundary(*i)).collect();
        let (i, j) = match r.n(3) {
            0 => (from, from + cell.len() + 1),
            1 => (from, from + cell.len()),
            _ => {
                let (a, b) = (r.one(&cuts), r.one(&cuts));
                (a.min(b), a.max(b))
            }
        };
        let sel = text[i..j].trim_end_matches('\n');
        if sel.trim().is_empty() || blank_piece(sel) {
            continue;
        }
        let a = answer(&mut r, 1);
        if a.trim() == sel.trim() {
            continue;
        }
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        let said = replace(&shared, &a, out["original"].as_str().unwrap());
        later();
        let expected = format!("{}{}{}", &text[..i], exact(sel, &a), &text[i + sel.len()..]);
        let got = text_of(0);
        wrong.check(said.is_ok() && got == expected && out["replace_blocked"] == json!(false) && clipboard() == before, sel.len() + a.len(), || format!("document {text:?}, highlight {:?}, answer {a:?}: {said:?}\n became   {got:?}\n expected {expected:?}", &text[i..j]));
    }
    wrong.end(200);
}

fn span(style: &str, words: &str) -> String {
    format!("<span style=\"{style}\">{words}</span>")
}

#[test]
fn gd2_a_highlight_is_refused_exactly_when_the_rule_says_so_and_before_replace() {
    let _t = turn();
    let mut r = Rng(3);
    let mut wrong = Wrong::default();
    let (mut refused_seen, mut allowed_seen) = (0, 0);
    let text = "Before.\nThe words here.\nAfter.\n";
    let sel = "The words here.";
    for _ in 0..300 {
        let picture = r.chance(2);
        let cells = r.one(&[0, 0, 0, 1, 1, 2, 4]);
        let (word_before, word_after) = (cells > 0 && r.chance(3), cells > 0 && r.chance(3));
        let leads = r.chance(3);
        let html_leads = r.chance(5);
        let mut body = format!("<p dir=\"ltr\">{}</p>", span(SPAN, sel));
        if picture {
            body = body.replace("</p>", "<img src=\"https://lh7.googleusercontent.com/x\" width=\"2\"/></p>");
        }
        let mut inside = if cells == 0 {
            body
        } else {
            let tds: String = (0..cells).map(|_| format!("<td>{body}</td>")).collect();
            format!("<div dir=\"ltr\"><table><colgroup><col/></colgroup><tbody><tr>{tds}</tr></tbody></table></div>")
        };
        if html_leads {
            inside = format!("<br />{inside}");
        }
        if word_before {
            inside = format!("<p dir=\"ltr\">{}</p>{inside}", span(SPAN, "Left"));
        }
        if word_after {
            inside += &format!("<p dir=\"ltr\">{}</p>", span(SPAN, "Right"));
        }
        // GD2. A cell is left out of the last clause: Docs starts the plain text of a triple click in a
        // cell with a break that its HTML does not have (measured), and that must be replaceable (GD1).
        let refused = picture || cells > 1 || (cells == 1 && (word_before || word_after)) || (cells == 0 && leads && !html_leads);
        let at = text.find(sel).unwrap();
        let mut p = docs(text, &[], (at, at + sel.len()));
        p.html = Some(docs_clipboard_html(&inside));
        if leads {
            p.copy_adds = ("\n", "");
        }
        new_desk(vec![p]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, "New words.", out["original"].as_str().unwrap());
        later();
        let note = out["replace_note"].as_str().unwrap_or_default();
        let what = || format!("html {inside:?}, plain starts with a break: {leads}; rule says refused: {refused}\n tool said blocked={} note={note:?}; Replace said {said:?}", out["replace_blocked"]);
        if refused {
            refused_seen += 1;
            wrong.check(out["replace_blocked"] == json!(true) && !note.is_empty() && said == Err(note.to_string()) && pastes() == 0 && text_of(0) == text, inside.len(), what);
        } else if !leads {
            allowed_seen += 1;
            wrong.check(out["replace_blocked"] == json!(false) && said.is_ok() && pastes() == 1, inside.len(), what);
        } else {
            wrong.check(out["replace_blocked"] == json!(false), inside.len(), what);
        }
        wrong.check(clipboard() == before, inside.len(), what);
    }
    assert!(refused_seen > 50 && allowed_seen > 50, "{refused_seen} {allowed_seen}");
    wrong.end(300);
}

#[test]
fn gd2_nothing_is_pasted_when_the_highlight_changed_another_window_is_in_front_or_the_document_only_shows() {
    let _t = turn();
    let mut r = Rng(4);
    let mut wrong = Wrong::default();
    let mut done = 0;
    while done < 150 {
        let (text, blocks) = document(&mut r);
        let (Some(h), Some(other)) = (highlight(&mut r, &text), highlight(&mut r, &text)) else { continue };
        done += 1;
        let case = r.n(3);
        let mut p = docs(&text, &blocks, h);
        p.view_only = case == 2;
        new_desk(vec![p, box_of(2, "A note.")]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let shared = look();
        let out = start(&shared, "translate", json!({})).unwrap();
        match case {
            0 => desk().pages[0].highlight = other,
            1 => {
                let ms = r.n(560) as u64;
                desk().after(ms, |w| w.front = 1);
            }
            _ => {}
        }
        let changed = case == 0 && text[other.0..other.1] != text[h.0..h.1];
        let said = replace(&shared, "Quite new words.", out["original"].as_str().unwrap());
        later();
        let nothing_may_happen = changed || case == 2;
        let what = || format!("case {case}: document {text:?}, highlight {:?}, other {:?}: {said:?}, document {:?}", &text[h.0..h.1], &text[other.0..other.1], text_of(0));
        if nothing_may_happen {
            wrong.check(said.is_err() && text_of(0) == text, text.len(), what);
        }
        // The other window: either all of it happened in Docs, or nothing did; Notepad never changes.
        wrong.check(text_of(1) == "A note." && said.is_ok() == (text_of(0) != text), text.len(), what);
        wrong.check(clipboard() == before, text.len(), what);
    }
    wrong.end(done);
}

#[test]
fn gd6_a_second_click_within_half_a_second_changes_nothing_about_the_press() {
    let _t = turn();
    let text = "Before.\nThe words here.\nAfter.\n";
    let sel = "The words here.";
    let at = text.find(sel).unwrap();
    let mut wrong = Wrong::default();
    for ms in (0..500).step_by(3).chain([499]) {
        new_desk(vec![docs(text, &[], (at, at + sel.len())), box_of(9, "")]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let shared = look();
        let keys = Arc::new(Mutex::new(None));
        let seen = keys.clone();
        {
            let mut d = desk();
            // The second click lands on the panel and brings it in front.
            d.after(ms, |w| w.front = 1);
            d.after(499, move |w| *seen.lock().unwrap() = Some(w.keys.len()));
        }
        let said = replace(&shared, "New words.", sel);
        later();
        let got = text_of(0);
        wrong.check(said == Ok(()) && got == text.replace(sel, "New words.") && pastes() == 1 && clipboard() == before, ms as usize, || format!("second click after {ms} ms: {said:?}, {got:?}, {} pastes", pastes()));
        wrong.check(*keys.lock().unwrap() == Some(0), ms as usize, || format!("second click after {ms} ms: GSpot pressed a key before 500 ms were over ({:?})", keys.lock().unwrap()));
    }
    wrong.end(168);
}

#[test]
fn gd7_replace_reports_success_did_not_take_or_could_not_see() {
    let _t = turn();
    let mut r = Rng(5);
    let mut wrong = Wrong::default();
    let mut done = 0;
    let mut kinds = [0; 4];
    while done < 250 {
        let (text, blocks) = document(&mut r);
        let (Some(h), Some(other)) = (highlight(&mut r, &text), highlight(&mut r, &text)) else { continue };
        let case = r.n(3);
        let mut p = docs(&text, &blocks, h);
        p.view_only = case == 1;
        // The person highlights something else the moment that the page took the paste.
        if case == 2 {
            p.reselect_after_paste = Some(other);
        }
        let sel = text[h.0..h.1].to_string();
        let new = "Zebras in a quite new line.";
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, new, out["original"].as_str().unwrap());
        later();
        done += 1;
        let ok = match case {
            0 => said.is_ok(),
            1 => said.as_ref().is_err_and(|e| e.contains("did not take")) && text_of(0) == text,
            _ => {
                // What the second Ctrl+C gives decides.
                let now = text_of(0);
                let x = now.get(other.0..other.1);
                match x {
                    None => true,
                    Some("") => said.is_ok(),
                    Some(x) => {
                        let w = |s: &str| s.replace('\u{b}', "\n").trim_matches('\n').to_string();
                        let docs_plain = |s: &str| if s.contains('\n') { s.trim_end_matches('\n').to_string() + "\n" } else { s.to_string() };
                        if docs_plain(x) == docs_plain(&sel) {
                            said.as_ref().is_err_and(|e| e.contains("did not take"))
                        } else if w(x) == w(&exact(&sel, new)) {
                            said.is_ok()
                        } else {
                            said.as_ref().is_err_and(|e| e.contains("could not see"))
                        }
                    }
                }
            }
        };
        kinds[match (&said, case) { (Ok(()), 0) => 0, (Err(e), _) if e.contains("did not take") => 1, (Err(e), _) if e.contains("could not see") => 2, _ => 3 }] += 1;
        wrong.check(ok, text.len(), || format!("case {case}: document {text:?}, highlight {sel:?}, other {:?}: {said:?}", text.get(other.0..other.1)));
    }
    assert!(kinds[0] > 30 && kinds[1] > 30 && kinds[2] > 30, "each report must be reached: {kinds:?}");
    wrong.end(done);
}

#[test]
fn gd9_the_warning_shows_for_links_and_mixed_looks_and_for_nothing_else() {
    let _t = turn();
    let mut r = Rng(6);
    let mut wrong = Wrong::default();
    let (mut warned, mut quiet) = (0, 0);
    let looks = ["", "font-weight:700;", "color:#ff0000;", "font-style:italic;", "text-decoration:underline;", "background-color:#ffff00;", "font-family:Georgia;", "font-size:18pt;", "vertical-align:sub;"];
    let text = "One two three four.\n";
    for _ in 0..400 {
        // Mostly one look for all of it: then there is nothing to warn of.
        let base = r.one(&looks);
        let base_block = r.one(&["p", "h1", "h2", "li1", "li2"]);
        let mut runs = vec![];
        let mut html = String::new();
        let mut tagged = false;
        for _ in 0..1 + r.n(3) {
            let block = if r.chance(2) { r.one(&["p", "h1", "h2", "li1", "li2"]) } else { base_block };
            let mut inside = String::new();
            for _ in 0..1 + r.n(2) {
                let look = if r.chance(2) { r.one(&looks) } else { base };
                let blank = r.chance(1);
                let word = if blank { " " } else { r.one(&["one", "two", "R&amp;D"]) };
                let mut s = span(&format!("font-weight:400;{look}"), word);
                if !blank && r.chance(1) && r.chance(5) {
                    let tag = r.one(&["a href=\"https://example.com\"", "b", "i", "u", "strong", "em"]);
                    s = format!("<{tag}>{s}</{}>", tag.split(' ').next().unwrap());
                    tagged = true;
                }
                if !blank {
                    runs.push((block, look));
                }
                inside += &s;
            }
            html += &match block {
                "li1" => format!("<ul><li aria-level=\"1\"><p dir=\"ltr\">{inside}</p></li></ul>"),
                "li2" => format!("<ul><li aria-level=\"2\"><p dir=\"ltr\">{inside}</p></li></ul>"),
                tag => format!("<{tag} dir=\"ltr\">{inside}</{tag}>"),
            };
        }
        if runs.is_empty() {
            continue;
        }
        let expected = tagged || runs.iter().any(|x| *x != runs[0]);
        let mut p = docs(text, &[], (0, text.len() - 1));
        p.html = Some(docs_clipboard_html(&html));
        new_desk(vec![p]);
        let out = start(&look(), "humanize", json!({})).unwrap();
        let shown = !out["replace_note"].is_null();
        if expected { warned += 1 } else { quiet += 1 }
        wrong.check(shown == expected && out["replace_blocked"] == json!(false), html.len(), || format!("{html:?}: warning expected {expected}, got {}", out["replace_note"]));
    }
    assert!(warned > 50 && quiet > 50, "{warned} {quiet}");
    wrong.end((warned + quiet) as usize);
}

#[test]
fn gd9_documents_as_docs_copies_them_warn_only_when_the_paragraphs_differ() {
    let _t = turn();
    let mut r = Rng(7);
    let mut wrong = Wrong::default();
    let mut done = 0;
    while done < 200 {
        let (text, mut blocks) = document(&mut r);
        if r.chance(5) {
            let one = r.one(&[Block::Para, Block::Heading(2), Block::Item(1)]);
            blocks.iter_mut().for_each(|b| *b = one);
        }
        let Some((i, j)) = highlight(&mut r, &text) else { continue };
        done += 1;
        let first = text[..i].matches('\n').count();
        let inside_one = !text[i..j].contains('\n');
        let kinds: Vec<Block> = text[i..j].split('\n').enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(k, _)| blocks[first + k]).collect();
        // Inside one paragraph Docs copies spans only.
        let expected = !inside_one && kinds.iter().any(|k| *k != kinds[0]);
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let out = start(&look(), "paraphrase", json!({})).unwrap();
        let shown = !out["replace_note"].is_null();
        wrong.check(shown == expected, text.len(), || format!("{text:?} {blocks:?}, highlight {:?}: warning expected {expected}, got {}", &text[i..j], out["replace_note"]));
    }
    wrong.end(done);
}

fn some_clipboard(r: &mut Rng) -> Vec<(&'static str, Vec<u8>)> {
    let all: [(&str, &[u8]); 12] = [("13", b"a phone number"), ("HTML Format", b"<b>Total</b>"), ("Rich Text Format", b"{\\rtf1 Total}"), ("16", b"\x09\x04\0\0"), ("8", b"dib pixels"), ("17", b"dib v5 pixels"), ("PNG", b"\x89PNG"), ("14", b"enhanced metafile"), ("15", b"C:\\a.txt\0"), ("Preferred DropEffect", b"\x05\0\0\0"), ("MSDEVColumnSelect", b""), ("Chromium internal", b"\x01\x02")];
    let mut items: Vec<(&str, Vec<u8>)> = vec![];
    if r.chance(9) {
        for (n, b) in all {
            if r.chance(3) {
                items.push((n, b.to_vec()));
            }
        }
    }
    // A lone mark or locale says nothing, so GSpot may not promise to keep it.
    if !items.is_empty() && items.iter().all(|(n, b)| b.is_empty() || *n == "16") {
        items.push(("13", b"words".to_vec()));
    }
    items
}

#[test]
fn a4_the_clipboard_is_the_persons_after_every_replace_that_pastes() {
    let _t = turn();
    let mut r = Rng(8);
    let mut wrong = Wrong::default();
    let mut done = 0;
    while done < 400 {
        let (text, blocks) = document(&mut r);
        let Some(h) = highlight(&mut r, &text) else { continue };
        done += 1;
        let items = some_clipboard(&mut r);
        let case = r.n(4);
        // A file that lives only inside the program that copied it cannot be put back.
        let attachment = r.chance(1) && !items.iter().any(|(n, _)| *n == "15");
        let mut items = items;
        if attachment {
            items.push(("FileGroupDescriptorW", b"report.pdf".to_vec()));
        }
        let mut p = docs(&text, &blocks, h);
        p.view_only = case == 1;
        new_desk(vec![p]);
        let before = put_on_clipboard(&items);
        let said = match case {
            2 => {
                new_desk(vec![box_of(2, "A note.")]);
                put_on_clipboard(&items);
                let said = paste_in_a_box("New words.").map_err(|e| e.to_string());
                later();
                // The box took the new words, not what the person had copied.
                if said.is_ok() {
                    wrong.check(text_of(0).contains("New words."), items.len(), || format!("an ordinary box, clipboard {items:?}: {:?}", text_of(0)));
                }
                said
            }
            _ => {
                let shared = look();
                let source = start(&shared, "paraphrase", json!({})).map(|o| o["original"].as_str().unwrap().to_string());
                match (case, source) {
                    (3, Ok(s)) => Ok(()).and_then(|()| replace(&shared, &s, &s)),
                    (_, Ok(s)) => replace(&shared, "New words.\nSecond line.", &s),
                    (_, Err(e)) => Err(e),
                }
            }
        };
        later();
        // What GSpot itself puts there stays out of the clipboard history.
        let kept = desk().pasted.iter().all(|c| c.iter().any(|(f, _)| f == "ExcludeClipboardContentFromMonitorProcessing"));
        wrong.check(kept, items.len() + text.len(), || format!("case {case}: a paste without the history mark"));
        wrong.check(clipboard() == before, items.len() + text.len(), || format!("case {case}, clipboard {items:?}: {said:?}\n afterwards {:?}", clipboard()));
        if attachment {
            wrong.check(said.is_err() && pastes() == 0, text.len(), || format!("case {case}: pasted although {items:?} cannot be put back: {said:?}"));
        }
    }
    wrong.end(done);
}

#[test]
fn a5_the_outer_spaces_and_line_breaks_of_the_replaced_words_stay() {
    let _t = turn();
    let mut r = Rng(9);
    let mut wrong = Wrong::default();
    let outer = |r: &mut Rng| (0..r.n(4)).map(|_| r.one(&[" ", "\n", "\r\n"])).collect::<String>();
    for _ in 0..400 {
        let o = format!("{}{}{}", outer(&mut r), words(&mut r), outer(&mut r));
        let a = format!("{}{}{}", outer(&mut r), words(&mut r), outer(&mut r));
        let (head, tail) = (r.one(&["", "Say: ", "\u{1f600} "]), r.one(&["", " End.", "\n"]));
        // The outer spaces of `o` are those of the replaced words, also when head or tail add their own.
        let text = format!("{head}{o}{tail}");
        let start_at = head.encode_utf16().count();
        let end = start_at + o.encode_utf16().count();
        new_desk(vec![box_of(2, &text)]);
        let shared = look();
        let made_for: MadeFor = serde_json::from_value(json!({"doc": "box0", "text": o, "start": start_at, "end": end})).unwrap();
        let said = replace_range(AppHandle, State(&shared), start_at, end, a.clone(), None, made_for).map(|_| ());
        let x = &o[..o.len() - o.trim_start().len()];
        let y = &o[o.trim_end().len()..];
        let expected = format!("{head}{x}{}{y}{tail}", a.trim());
        wrong.check(said.is_ok() && text_of(0) == expected, o.len() + a.len(), || format!("words {o:?}, answer {a:?}: {said:?}, {:?} not {expected:?}", text_of(0)));
    }
    wrong.end(400);
}

#[test]
fn c8_ai_chat_reads_the_whole_highlight_on_a_press_and_says_when_there_is_none() {
    let _t = turn();
    let mut r = Rng(10);
    let mut wrong = Wrong::default();
    let mut done = 0;
    while done < 200 {
        let (text, blocks) = document(&mut r);
        let Some((i, j)) = highlight(&mut r, &text) else { continue };
        done += 1;
        let sel = &text[i..j];
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let out = start(&look(), "highlight", json!({}));
        later();
        let original = out.as_ref().ok().and_then(|o| o["original"].as_str()).unwrap_or_default().replace('\r', "");
        // Every word of the highlight, in order, and nothing from outside it.
        let lines = |s: &str| s.split(['\n', '\u{b}']).filter(|l| !l.trim().is_empty()).map(String::from).collect::<Vec<_>>();
        let keys: Vec<char> = desk().keys.iter().map(|k| k.0).collect();
        wrong.check(lines(&original) == lines(sel) && keys == ['C'] && desk().asked.is_empty() && clipboard() == before && text_of(0) == text, sel.len(), || format!("highlight {sel:?}: {out:?}, keys {keys:?}"));
    }
    for empty in [(0, 0), (4, 5), (5, 7)] {
        new_desk(vec![docs("One.\n\n \nTwo.\n", &[], empty)]);
        let out = start(&look(), "highlight", json!({}));
        later();
        wrong.check(out.as_ref().is_err_and(|e| e.contains("highlight")) && desk().asked.is_empty(), 0, || format!("highlight {empty:?}: {out:?}"));
    }
    // An ordinary box has its text already: nothing is copied from it.
    new_desk(vec![box_of(2, "A note.")]);
    let out = start(&look(), "highlight", json!({}));
    wrong.check(desk().keys.is_empty(), 0, || format!("a key in Notepad: {out:?}"));
    wrong.end(done);
}

/// Chrome can end a copy with a `<br>` of its own, which is not a line of the document.
#[test]
fn gd1_the_break_that_the_browser_adds_to_a_copy_is_not_one_of_the_document() {
    let _t = turn();
    let text = "Before.\none\ntwo\nAfter.\n";
    let at = text.find("one").unwrap();
    let p_of = |w: &str| format!("<p dir=\"ltr\">{}</p>", span(SPAN, w));
    let mut p = docs(text, &[], (at, at + 8));
    p.html = Some(docs_clipboard_html(&format!("{}{}<br class=\"Apple-interchange-newline\">", p_of("one"), p_of("two"))));
    new_desk(vec![p]);
    let shared = look();
    let out = start(&shared, "paraphrase", json!({})).unwrap();
    replace(&shared, "Un\nDeux", out["original"].as_str().unwrap()).unwrap();
    later();
    assert_eq!(text_of(0), "Before.\nUn\nDeux\nAfter.\n");
}

/// A paragraph that holds only a space is not one of the lines that get new words, so the Shift+Enter
/// beside it stays a Shift+Enter.
#[test]
fn gd1_a_paragraph_of_one_space_in_the_middle_does_not_move_the_breaks() {
    let _t = turn();
    let text = "one\u{b}two\n \nthree\n";
    new_desk(vec![docs(text, &[], (0, text.len() - 1))]);
    let shared = look();
    let out = start(&shared, "humanize", json!({})).unwrap();
    replace(&shared, "A\nB\nC", out["original"].as_str().unwrap()).unwrap();
    later();
    assert_eq!(text_of(0).replace(" \n", "\n"), "A\u{b}B\n\nC\n");
}

/// A copy whose HTML does not show the paragraphs: the breaks of the plain text are the ones to keep.
#[test]
fn gd1_html_that_does_not_go_with_the_text_still_keeps_the_breaks() {
    let _t = turn();
    let text = "Before.\n  one\ntwo\nthree\nAfter.\n";
    let at = text.find("  one").unwrap();
    let end = text.find("\nAfter").unwrap();
    let mut p = docs(text, &[], (at, end));
    p.html = Some(docs_clipboard_html(&span(SPAN, "one two three")));
    new_desk(vec![p]);
    let shared = look();
    let out = start(&shared, "paraphrase", json!({})).unwrap();
    replace(&shared, "Un\nDeux\nTrois", out["original"].as_str().unwrap()).unwrap();
    later();
    assert_eq!(text_of(0), "Before.\n  Un\nDeux\nTrois\nAfter.\n");
}

/// What Ctrl+C gives after the paste may end in a break, and writes a Shift+Enter as a new line: both
/// are still the new words.
#[test]
fn gd7_the_new_words_are_recognised_with_an_outer_break_or_a_shift_enter() {
    let _t = turn();
    for (old, answer, extra) in [("old words here", "New zebra words.", 1), ("old\u{b}words", "New\nzebra", 0)] {
        let text = format!("keep me\n{old}\nend\n");
        let at = text.find(old).unwrap();
        let mut p = docs(&text, &[], (at, at + old.len()));
        p.reselect_after_paste = Some((at, at + answer.len() + extra));
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        assert_eq!(replace(&shared, answer, out["original"].as_str().unwrap()), Ok(()), "{old:?}");
    }
}

#[test]
fn c8_ai_chat_has_the_same_limit_for_the_highlight_as_the_tools() {
    let _t = turn();
    let long = "a".repeat(12_001);
    new_desk(vec![docs(&long, &[], (0, long.len()))]);
    let said = start(&look(), "highlight", json!({})).expect_err("one character too many");
    later();
    assert!(said.contains("too long"), "{said:?}");
}

#[test]
fn gd9_css_spacing_is_immaterial_but_the_end_of_a_colored_span_matters() {
    let _t = turn();
    let red = span("color:red;", "One");
    for (rest, warn) in [(span("color: red;", " two"), false), (" two".into(), true)] {
        let mut page = docs("One two", &[], (0, 7));
        page.html = Some(docs_clipboard_html(&format!("{red}{rest}")));
        new_desk(vec![page]);
        let out = start(&look(), "humanize", json!({})).unwrap();
        assert_eq!(out["replace_blocked"], false);
        assert_eq!(!out["replace_note"].is_null(), warn, "{rest:?}");
    }
}

/// The panel asks for the highlight just as the person is in an empty ordinary box: there is nothing
/// to read, and GSpot says so instead of answering with nothing.
#[test]
fn c8_asking_for_the_highlight_in_an_empty_box_says_that_there_is_none() {
    let _t = turn();
    new_desk(vec![box_of(2, "")]);
    let out = start(&look(), "highlight", json!({}));
    assert!(out.is_err(), "{out:?}");
    assert!(desk().keys.is_empty() && desk().asked.is_empty());
}
