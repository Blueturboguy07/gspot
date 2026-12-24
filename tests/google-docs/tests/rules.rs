//! The rules of docs/INVARIANTS.md for Google Docs on Windows, each checked on generated documents
//! and highlights. Every generator starts from a fixed seed, so a run is the same every time; a failure
//! names the smallest example that went wrong. `SEED=<n>` moves all the generators to other examples.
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

/// The generator number `n`. Without `SEED` it is the usual one.
fn seeded(n: u64) -> Rng {
    let other: u64 = std::env::var("SEED").map_or(0, |s| s.parse().expect("SEED is a number"));
    Rng(n ^ other.wrapping_mul(0x9E37_79B9_7F4A_7C15))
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

/// The lines of a highlight and the breaks around them: b0 l1 b1 ... ln bn. The spaces and tabs of a
/// blank line belong to the breaks.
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
                breaks.last_mut().unwrap().push_str(&line);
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
/// A piece of the highlight that is only spaces or tabs. The other tests leave these highlights out;
/// `gd1_spaces_on_blank_lines_...` is the one about blank lines.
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
    let mut a = tidy(a).trim().to_string();
    let new: Vec<String> = a.split('\n').filter(|l| !l.trim().is_empty()).map(String::from).collect();
    let first = &lines[0];
    let last = &lines[lines.len() - 1];
    let indent = &first[..first.len() - first.trim_start().len()];
    let trail = &last[last.trim_end().len()..];
    let body = if new.len() == lines.len() {
        new.iter().enumerate().map(|(i, l)| if i > 0 { breaks[i].clone() + l } else { l.clone() }).collect()
    } else {
        // An empty line inside the highlight: one with nothing on it, not even a space.
        if !breaks[1..lines.len()].iter().any(|b| b.replace('\u{b}', "\n").contains("\n\n")) {
            while a.contains("\n\n") {
                a = a.replace("\n\n", "\n");
            }
        }
        // a': where all breaks between the highlight's lines are Shift+Enter, those of the answer are too.
        if lines.len() >= 2 && !breaks[1..lines.len()].iter().any(|b| b.contains('\n')) {
            a = a.replace('\n', "\u{b}");
        }
        a
    };
    format!("{}{indent}{body}{trail}{}", breaks[0], breaks[breaks.len() - 1])
}

/// GD1: (m1 ... mm) = (l1 ... ln), the answer's lines are the highlight's, so nothing is pasted. Spaces
/// and tabs at the ends of lines do not count, and the spaces in front of the first line and behind the
/// last are kept either way (m1, mn).
fn same_lines(sel: &str, a: &str) -> bool {
    let lines = |s: &str| tidy(&s.replace('\u{b}', "\n")).trim().split('\n').filter(|l| !l.trim().is_empty()).map(String::from).collect::<Vec<_>>();
    lines(sel) == lines(a)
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
    let mut r = seeded(1);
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
        if same_lines(sel, &a) {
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
    let mut r = seeded(2);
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
    let mut r = seeded(3);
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

/// What Ctrl+C gives in the document for this highlight: the plain text and the HTML.
fn copy_of(text: &str, blocks: &[Block], highlight: (usize, usize)) -> (Vec<u8>, Vec<u8>) {
    new_desk(vec![docs(text, blocks, highlight)]);
    desk().ctrl('C');
    later();
    let d = desk();
    let html = d.clip.iter().find(|(f, _)| d.names.get(f).is_some_and(|n| n == "HTML Format")).expect("a copy has HTML").1.clone();
    (d.clip_text().expect("a copy has plain text").into_bytes(), html)
}

#[test]
fn gd2_nothing_is_pasted_when_the_highlight_changed_another_window_is_in_front_or_the_document_only_shows() {
    let _t = turn();
    let mut r = seeded(4);
    let mut wrong = Wrong::default();
    let mut done = 0;
    let (mut changed_seen, mut same_copy_seen) = (0, 0);
    while done < 500 {
        let (text, blocks) = document(&mut r);
        let (Some(h), Some(mut other)) = (highlight(&mut r, &text), highlight(&mut r, &text)) else { continue };
        done += 1;
        let case = r.n(3);
        // Often the person only takes in, or lets go of, the break at the end.
        if r.chance(7) {
            let toggled = if text[h.0..h.1].ends_with('\n') { Some((h.0, h.1 - 1)) } else { text[h.1..].starts_with('\n').then_some((h.0, h.1 + 1)) };
            other = toggled.filter(|(i, j)| !text[*i..*j].trim().is_empty()).unwrap_or(other);
        }
        let (first, second) = (copy_of(&text, &blocks, h), copy_of(&text, &blocks, other));
        let changed = case == 0 && first.0 != second.0;
        let unchanged = case == 0 && first == second;
        changed_seen += changed as usize;
        same_copy_seen += (unchanged && h != other) as usize;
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
        let said = replace(&shared, "Quite new words.", out["original"].as_str().unwrap());
        later();
        let what = || format!("case {case}: document {text:?}, highlight {:?}, other {:?}: {said:?}, document {:?}", &text[h.0..h.1], &text[other.0..other.1], text_of(0));
        if changed || case == 2 {
            wrong.check(said.is_err() && text_of(0) == text, text.len(), what);
        }
        if unchanged {
            wrong.check(said.is_ok() && text_of(0) != text, text.len(), || format!("the copy did not change: {}", what()));
        }
        // The other window: either all of it happened in Docs, or nothing did; Notepad never changes.
        wrong.check(text_of(1) == "A note." && said.is_ok() == (text_of(0) != text), text.len(), what);
        wrong.check(clipboard() == before, text.len(), what);
    }
    wrong.end(done);
    assert!(changed_seen > 40 && same_copy_seen > 10, "{changed_seen} {same_copy_seen}");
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
    let mut r = seeded(5);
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
    let mut r = seeded(6);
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
    let mut r = seeded(7);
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
    let mut r = seeded(8);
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
    let mut r = seeded(9);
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
    let mut r = seeded(10);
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
    assert_eq!(text_of(0), "A\u{b}B\n \nC\n");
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

/// Spaces and tabs, as they stand on a line with nothing else.
const BLANKS: &[&str] = &["", " ", "  ", "\t", "    ", " \t "];

/// A document with many blank lines that hold spaces or tabs, between paragraphs and between Shift+Enters.
fn spaced_document(r: &mut Rng) -> (String, Vec<Block>) {
    let (mut paragraphs, mut blocks) = (vec![], vec![]);
    for _ in 0..2 + r.n(5) {
        let lines: Vec<String> = (0..r.one(&[1, 1, 1, 2, 3]))
            .map(|_| if r.chance(4) { r.one(BLANKS).to_string() } else { format!("{}{}{}", r.one(&["", "", "  ", "\t"]), words(r), r.one(&["", "", " "])) })
            .collect();
        let blank = lines.iter().all(|l| l.trim().is_empty());
        paragraphs.push(lines.join("\u{b}"));
        blocks.push(if blank { Block::Para } else { r.one(&[Block::Para, Block::Para, Block::Heading(2), Block::Item(1)]) });
    }
    (paragraphs.join("\n") + "\n", blocks)
}

/// The lines of the document, paragraphs and Shift+Enter lines alike, each with where it starts.
fn lines_at(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive(['\n', '\u{b}']).map(|l| {
        at += l.len();
        (at - l.len(), l.trim_end_matches(['\n', '\u{b}']))
    }).collect()
}

#[test]
fn gd1_spaces_on_blank_lines_inside_and_around_the_highlight_stay_after_replace() {
    let _t = turn();
    let mut r = seeded(13);
    let mut wrong = Wrong::default();
    let mut done = 0;
    let (mut inside, mut outside, mut same, mut other) = (0, 0, 0, 0);
    while done < 600 {
        let (text, blocks) = spaced_document(&mut r);
        let cuts: Vec<usize> = (0..=text.len()).filter(|i| text.is_char_boundary(*i)).collect();
        let (a, b) = (r.one(&cuts), r.one(&cuts));
        let (mut i, mut j) = (a.min(b), a.max(b));
        if r.chance(3) {
            i = text[..i].rfind('\n').map_or(0, |k| k + 1);
            j = text[j..].find('\n').map_or(text.len(), |k| j + k + 1);
        }
        let sel = &text[i..j];
        if sel.trim().is_empty() {
            continue;
        }
        // Some spaces at the end of a line that has words are not a blank line: GD1 does not speak of them.
        let part_of_a_line = lines_at(&text).iter().any(|(at, l)| {
            let (from, to) = (i.max(*at), j.min(at + l.len()));
            from < to && text[from..to].trim().is_empty() && !l.trim().is_empty() && (from == i && to == j || from == i && to == at + l.len() || from == *at && to == j)
        });
        // Docs writes a highlight from the end of a list item with an empty item: not measured enough here.
        if part_of_a_line || (sel.starts_with('\n') && matches!(blocks[text[..i].matches('\n').count()], Block::Item(_))) {
            continue;
        }
        let n = parts(sel).0.len();
        let m = if r.chance(5) { n } else { 1 + r.n(4) };
        let answer = answer(&mut r, m);
        if same_lines(sel, &answer) {
            continue;
        }
        done += 1;
        let spaced = |s: &str| s.split(['\n', '\u{b}']).any(|l| !l.is_empty() && l.trim().is_empty());
        inside += spaced(sel) as usize;
        outside += (spaced(&text[..i]) || spaced(&text[j..])) as usize;
        (same, other) = (same + (m == n && spaced(sel)) as usize, other + (m != n && spaced(sel)) as usize);
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, &answer, out["original"].as_str().unwrap());
        later();
        let expected = format!("{}{}{}", &text[..i], exact(sel, &answer), &text[j..]);
        let got = text_of(0);
        wrong.check(said.is_ok() && got == expected && out["replace_blocked"] == json!(false) && clipboard() == before, sel.len() + answer.len(), || format!("document {text:?} {blocks:?}\n highlight {sel:?} at {i}\n answer {answer:?}\n said {said:?}\n became   {got:?}\n expected {expected:?}"));
    }
    assert!(inside > 150 && outside > 150 && same > 50 && other > 50, "the generator must reach each case: {inside} {outside} {same} {other}");
    wrong.end(done);
}

/// A highlight that holds exactly `n` characters, one break counting as one: letters and spaces, cut by
/// `breaks` breaks of which the first and the last do not stand at an end.
fn long_highlight(r: &mut Rng, n: usize, breaks: usize, kinds: &[&str]) -> String {
    let letter = r.one(&["a", "\u{e9}", "\u{65e5}", "\u{1f600}"]);
    let mut chars: Vec<&str> = (0..n).map(|k| if k % 7 == 3 && k + 1 < n { " " } else { letter }).collect();
    let mut left = breaks;
    while left > 0 {
        let at = 1 + r.n(n - 2);
        if !["\n", "\u{b}"].contains(&chars[at]) {
            chars[at] = r.one(kinds);
            left -= 1;
        }
    }
    chars.concat()
}

#[test]
fn gd3_a_highlight_is_too_long_exactly_from_12_001_characters_not_counting_the_breaks_at_its_ends() {
    let _t = turn();
    let mut r = seeded(14);
    let mut wrong = Wrong::default();
    // [fits or not][one paragraph, many paragraphs, a table cell], then cases with breaks at the ends.
    let (mut seen, mut ends) = ([[0; 3]; 2], [0; 2]);
    let tools = ["paraphrase", "humanize", "translate", "explain", "tone", "reactions", "detector", "plagiarism", "highlight"];
    for case in 0..270 {
        // Both sides of the limit, mostly right at it.
        let n = match r.n(10) {
            0..=2 => 12_000,
            3..=5 => 12_001,
            6 | 7 => 11_990 + r.n(22),
            8 => 2 + r.n(60),
            _ => 12_002 + r.n(9_000),
        };
        let shape = r.n(3);
        let cell = shape == 2;
        let breaks = if n < 8 { 0 } else { match shape { 0 => 0, 1 => r.one(&[1, 2, 9, 99, 600]).min(n / 4), _ => r.one(&[0, 1, 30]).min(n / 4) } };
        let kinds: &[&str] = if cell { &["\u{b}"] } else { &["\n", "\n", "\u{b}"] };
        let body = long_highlight(&mut r, n, breaks, kinds);
        // The breaks at the two ends of the highlight, and the one that a browser may add to the copy.
        let lead = if cell { String::new() } else { "\n".repeat(r.one(&[0, 0, 1, 2, 3])) };
        let trail: String = if cell { String::new() } else { (0..r.one(&[0, 0, 1, 2, 3])).map(|_| r.one(&["\n", "\n", "\u{b}"])).collect() };
        let sel = format!("{lead}{body}{trail}");
        let text = format!("Before.\n{sel}{}After.\n", if trail.ends_with('\n') { "" } else { "\n" });
        let tool = r.one(&tools);
        let blocks = [Block::Para, if cell { Block::Cell } else { Block::Para }];
        let mut p = docs(&text, &blocks, (8, 8 + sel.len()));
        p.copy_adds = ("", r.one(&["", "", "\n", "\n\n"]));
        let many = body.contains('\n');
        let ended = !lead.is_empty() || !trail.is_empty() || !p.copy_adds.1.is_empty();
        new_desk(vec![p]);
        let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
        let out = start(&look(), tool, json!({"style": "Simple", "target": "Spanish", "voice_name": "Plain", "voice_description": "plain", "audience": "Teammates", "audience_desc": "peers"}));
        later();
        let too_long = n > 12_000;
        seen[too_long as usize][if cell { 2 } else { many as usize }] += 1;
        ends[too_long as usize] += ended as usize;
        let got: Vec<String> = if tool == "highlight" { out.iter().filter_map(|o| o["original"].as_str().map(String::from)).collect() } else { desk().asked.iter().map(|a| a.1.clone()).collect() };
        let trimmed = |s: &str| s.replace('\r', "").replace('\u{b}', "\n").trim_matches('\n').to_string();
        let what = || format!("case {case}, {tool}: {n} characters counted, {breaks} breaks, {} in front, {trail:?} behind, cell {cell}: {:?}, the tool got {:?} characters", lead.len(), out.as_ref().map(|_| "an answer"), got.iter().map(|g| g.chars().count()).collect::<Vec<_>>());
        if too_long {
            wrong.check(out.as_ref().is_err_and(|e| e.contains("too long")) && desk().asked.is_empty(), n, what);
        } else {
            wrong.check(out.is_ok() && got.len() == 1 && trimmed(&got[0]) == trimmed(&sel), n, what);
        }
        wrong.check(clipboard() == before && text_of(0) == text && pastes() == 0, n, what);
    }
    assert!(seen.iter().flatten().all(|k| *k > 15) && ends.iter().all(|k| *k > 40), "{seen:?} {ends:?}");
    wrong.end(270);
}

/// Paragraphs of several Shift+Enter lines, some of them empty, as an address or a poem is written.
fn verses(r: &mut Rng) -> (String, Vec<Block>) {
    let (mut paragraphs, mut blocks) = (vec![], vec![]);
    for _ in 0..1 + r.n(3) {
        let mut lines = vec![format!("{}{}", r.one(&["", "", "  ", "\t"]), words(r))];
        for _ in 0..r.n(4) {
            if r.chance(1) {
                lines.push(String::new());
            }
            lines.push(format!("{}{}", words(r), r.one(&["", "", " "])));
        }
        paragraphs.push(lines.join("\u{b}"));
        blocks.push(r.one(&[Block::Para, Block::Para, Block::Heading(2), Block::Item(1), Block::Cell]));
    }
    // A cell stands alone between two paragraphs here: a highlight of more than it is refused.
    for b in blocks.iter_mut().skip(1) {
        if *b == Block::Cell {
            *b = Block::Para;
        }
    }
    if blocks[0] == Block::Cell {
        paragraphs.truncate(1);
        blocks.truncate(1);
    }
    (paragraphs.join("\n") + "\n", blocks)
}

#[test]
fn gd1_shift_enter_lines_stay_shift_enter_when_the_answer_has_another_number_of_lines() {
    let _t = turn();
    let mut r = seeded(15);
    let mut wrong = Wrong::default();
    let mut done = 0;
    // [only Shift+Enter between the highlight's lines, a paragraph break among them, one line]
    let mut seen = [0; 3];
    let mut cells = 0;
    while done < 500 {
        let (text, blocks) = verses(&mut r);
        let Some((i, mut j)) = highlight(&mut r, &text) else { continue };
        // In a cell the highlight stays inside the cell.
        if blocks[0] == Block::Cell {
            j = j.min(text.len() - 1);
        }
        let sel = &text[i..j];
        let (lines, breaks) = parts(sel);
        let n = lines.len();
        let m = 1 + r.n(5);
        let a = answer(&mut r, m);
        if m == n || same_lines(sel, &a) {
            continue;
        }
        done += 1;
        let only_shift = n >= 2 && !breaks[1..n].iter().any(|b| b.contains('\n'));
        seen[if n == 1 { 2 } else { (!only_shift) as usize }] += 1;
        cells += (only_shift && blocks[0] == Block::Cell) as usize;
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, &a, out["original"].as_str().unwrap());
        later();
        let expected = format!("{}{}{}", &text[..i], exact(sel, &a), &text[j..]);
        let got = text_of(0);
        let size = sel.len() + a.len();
        let what = || format!("document {text:?} {blocks:?}\n highlight {sel:?} at {i}\n answer {a:?}\n said {said:?}\n became   {got:?}\n expected {expected:?}");
        wrong.check(said.is_ok() && got == expected, size, what);
        // However many lines come back, a block of Shift+Enter lines stays in its paragraph.
        if only_shift {
            wrong.check(got.matches('\n').count() == text.matches('\n').count(), size, || format!("new paragraphs: {}", what()));
        }
    }
    assert!(seen.iter().all(|k| *k > 50) && cells > 10, "the generator must reach each case: {seen:?} {cells}");
    wrong.end(done);
}

/// The page that a browser hands to a site from the clipboard's "HTML Format", and the text in it that
/// stands outside every span.
fn between_the_tags(html: &str) -> Option<(&str, String)> {
    let page = &html[html.find("<html>")?..];
    let mut outside = String::new();
    let mut in_span = false;
    for piece in page.split('<').skip(1) {
        let (tag, after) = piece.split_once('>')?;
        in_span = tag.starts_with("span") || in_span && tag != "/span";
        if !in_span {
            outside.push_str(after);
        }
    }
    Some((page, outside))
}

#[test]
fn gd1a_no_line_end_or_space_between_the_tags_of_the_pasted_page() {
    let _t = turn();
    let mut r = seeded(16);
    let mut wrong = Wrong::default();
    let mut done = 0;
    let mut pasted_html = 0;
    while done < 400 {
        let (text, blocks) = if r.chance(5) { spaced_document(&mut r) } else { document(&mut r) };
        let Some((i, j)) = highlight(&mut r, &text) else { continue };
        let sel = &text[i..j];
        let m = 1 + r.n(5);
        let a = answer(&mut r, m);
        if same_lines(sel, &a) {
            continue;
        }
        done += 1;
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        let said = replace(&shared, &a, out["original"].as_str().unwrap());
        later();
        if said.is_err() {
            continue;
        }
        for paste in desk().pasted.clone() {
            let Some((_, bytes)) = paste.iter().find(|(f, _)| f == "HTML Format") else { continue };
            pasted_html += 1;
            let html = String::from_utf8_lossy(bytes).into_owned();
            let ok = between_the_tags(&html).is_some_and(|(page, outside)| outside.is_empty() && !page.contains(['\n', '\r']) && page.ends_with("</html>")) && offsets_right(&html);
            wrong.check(ok, html.len(), || format!("highlight {sel:?}, answer {a:?}: {html:?}"));
        }
    }
    assert!(pasted_html > 100, "{pasted_html}");
    wrong.end(done);
}

/// What the panel shows for the answer `a` to the highlight `sel`: GD1.
fn shown_for(sel: &str, a: &str) -> String {
    let s = if same_lines(sel, a) { sel.to_string() } else { exact(sel, a) };
    s.replace('\u{b}', "\n").trim().to_string()
}

#[test]
fn gd1_the_panel_shows_what_the_document_gets_and_no_empty_line_that_it_will_not_have() {
    let _t = turn();
    let mut r = seeded(17);
    let mut wrong = Wrong::default();
    let mut done = 0;
    // [other words, the same lines, the same lines with empty lines added, only Shift+Enter and another number]
    let mut seen = [0; 4];
    while done < 600 {
        let (text, blocks) = match r.n(3) {
            0 => document(&mut r),
            1 => spaced_document(&mut r),
            _ => verses(&mut r),
        };
        let Some((i, mut j)) = highlight(&mut r, &text) else { continue };
        if blocks[0] == Block::Cell {
            j = j.min(text.len() - 1);
        }
        let sel = &text[i..j];
        // As in the test of blank lines: a few spaces of a line with words are not a blank line.
        let part_of_a_line = lines_at(&text).iter().any(|(at, l)| {
            let (from, to) = (i.max(*at), j.min(at + l.len()));
            from < to && text[from..to].trim().is_empty() && !l.trim().is_empty()
        });
        if sel.trim().is_empty() || part_of_a_line || (sel.starts_with('\n') && matches!(blocks[text[..i].matches('\n').count()], Block::Item(_))) {
            continue;
        }
        let (lines, breaks) = parts(sel);
        let own: Vec<&str> = lines.iter().map(String::as_str).collect();
        let kind = r.n(4);
        let a = match kind {
            // The highlight's own lines, as a model gives back a text that it did not change.
            0 => own.join("\n"),
            1 => own.join(r.one(&["\n\n", "\n\n\n", "\r\n\r\n"])),
            _ => {
                let m = if r.chance(4) { lines.len() } else { 1 + r.n(4) };
                answer(&mut r, m)
            }
        };
        done += 1;
        let same = same_lines(sel, &a);
        let only_shift = lines.len() >= 2 && !breaks[1..lines.len()].iter().any(|b| b.contains('\n'));
        seen[match (same, kind) { (true, 1) => 2, (true, _) => 1, _ if only_shift => 3, _ => 0 }] += 1;
        let tool = r.one(&["paraphrase", "humanize", "translate"]);
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        desk().model_says = Some(a.clone());
        let shared = look();
        let out = start(&shared, tool, json!({})).unwrap();
        let shown = out[if tool == "translate" { "translation" } else { "rewritten" }].as_str().unwrap_or_default().to_string();
        // The panel hands back to Replace exactly what it shows.
        let said = replace(&shared, &shown, out["original"].as_str().unwrap());
        later();
        let got = text_of(0);
        let size = sel.len() + a.len();
        let expected_shown = shown_for(sel, &a);
        let expected = if same { text.clone() } else { format!("{}{}{}", &text[..i], exact(sel, &a), &text[j..]) };
        let what = || format!("{tool}: document {text:?} {blocks:?}\n highlight {sel:?} at {i}\n model {a:?}\n panel    {shown:?}\n expected {expected_shown:?}\n said {said:?}\n became   {got:?}\n expected {expected:?}");
        wrong.check(shown == expected_shown, size, what);
        wrong.check(got == expected && said.is_ok() != same, size, what);
        if same {
            wrong.check(said.as_ref().is_err_and(|e| e.contains("same") || e.contains("nothing to replace")) && pastes() == 0, size, what);
        } else {
            // What the person reads is what stands where the highlight was.
            let region = got.get(i..got.len().saturating_sub(text.len() - j)).unwrap_or_default();
            wrong.check(region.replace('\u{b}', "\n").trim() == shown, size, what);
        }
    }
    assert!(seen.iter().all(|k| *k > 30), "the generator must reach each case: {seen:?}");
    wrong.end(done);
}

/// Words of a Docs copy in a paragraph, a heading or a list item. The text is what the warning is
/// about when it says that a heading becomes normal text.
#[test]
fn gd9_a_heading_with_a_plain_paragraph_last_is_said_to_become_normal_text() {
    let _t = turn();
    let mut r = seeded(18);
    let mut wrong = Wrong::default();
    let text = "One two three four.\n";
    // [heading and plain paragraph last, heading and something else last, no heading]
    let mut seen = [0; 3];
    for _ in 0..600 {
        let mut html = String::new();
        let mut runs: Vec<(&str, &str)> = vec![];
        let mut tagged = false;
        for _ in 0..1 + r.n(4) {
            let block = r.one(&["p", "p", "p", "h1", "h2", "h3", "h6", "li", "lih"]);
            if r.chance(1) {
                html += "<br />";
                continue;
            }
            let look = r.one(&["", "", "", "color:#ff0000;"]);
            let mut words = span(&format!("font-weight:400;{look}"), r.one(&["one", "two", "R&amp;D"]));
            if r.chance(1) {
                words = format!("<a href=\"https://example.com\">{words}</a>");
                tagged = true;
            }
            runs.push((block, look));
            html += &match block {
                "li" => format!("<ul><li dir=\"ltr\" aria-level=\"1\"><p dir=\"ltr\">{words}</p></li></ul>"),
                "lih" => format!("<ul><li dir=\"ltr\" aria-level=\"1\"><h2 dir=\"ltr\">{words}</h2></li></ul>"),
                tag => format!("<{tag} dir=\"ltr\">{words}</{tag}>"),
            };
        }
        if runs.is_empty() {
            continue;
        }
        let heading = runs.iter().any(|(b, _)| b.starts_with('h') || *b == "lih");
        let plain_last = runs.last().unwrap().0 == "p";
        let expected = tagged || runs.iter().any(|x| *x != runs[0]);
        let mut p = docs(text, &[], (0, text.len() - 1));
        p.html = Some(docs_clipboard_html(&html));
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let note = out["replace_note"].as_str().unwrap_or_default().to_string();
        let says = note.contains("heading") && note.contains("normal text");
        seen[if !heading { 2 } else { (!plain_last) as usize }] += 1;
        let what = || format!("{html:?}: note {note:?}");
        wrong.check(!note.is_empty() == expected && out["replace_blocked"] == json!(false), html.len(), what);
        wrong.check(says == (heading && plain_last), html.len(), what);
        // A warning never stops Replace.
        let said = replace(&shared, "New words.", out["original"].as_str().unwrap());
        later();
        wrong.check(said.is_ok(), html.len(), what);
    }
    assert!(seen.iter().all(|k| *k > 50), "{seen:?}");
    wrong.end(600);
}

/// A paragraph's style as Docs writes it, with the space above and below that it asks for.
fn spaced_style(r: &mut Rng, align: &str) -> String {
    let mut parts = vec!["line-height:1.38;".to_string(), align.to_string()];
    for name in ["margin-top", "margin-bottom"] {
        if r.chance(7) {
            let gap = r.one(&["", " "]);
            let value = r.one(&["0pt", "6pt", "12pt", "16pt"]);
            let at = r.n(parts.len() + 1);
            parts.insert(at, format!("{name}:{gap}{value};"));
        }
    }
    parts.concat()
}

#[test]
fn gd9_the_space_above_and_below_a_list_item_is_no_difference() {
    let _t = turn();
    let mut r = seeded(19);
    let mut wrong = Wrong::default();
    let text = "one\ntwo\n";
    let (mut quiet, mut warned) = (0, 0);
    for _ in 0..500 {
        let differ = r.n(2) == 0;
        let n = 2 + r.n(3);
        let odd = r.n(n);
        // What may make two items differ: bold words, the level, or where the text stands.
        let how = r.n(3);
        let mut html = String::from("<ul style=\"margin-top:0;margin-bottom:0;\">");
        for k in 0..n {
            let this = differ && k == odd;
            let align = if this && how == 2 { "text-align:right;" } else { "" };
            let level = if this && how == 1 { 2 } else { 1 };
            let weight = if this && how == 0 { "font-weight:700;" } else { "" };
            html += &format!("<li dir=\"ltr\" style=\"list-style-type:disc;\" aria-level=\"{level}\"><p dir=\"ltr\" style=\"{}\" role=\"presentation\">{}</p></li>", spaced_style(&mut r, align), span(&format!("{SPAN}{weight}"), r.one(&["one", "two"])));
        }
        html += "</ul>";
        let mut p = docs(text, &[Block::Item(1), Block::Item(1)], (0, text.len() - 1));
        p.html = Some(docs_clipboard_html(&html));
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        if differ { warned += 1 } else { quiet += 1 }
        wrong.check(!out["replace_note"].is_null() == differ && out["replace_blocked"] == json!(false), html.len(), || format!("{html:?}: warning expected {differ}, got {}", out["replace_note"]));
    }
    assert!(quiet > 100 && warned > 100, "{quiet} {warned}");
    wrong.end(500);
}

/// Only the list's space is excused: the space of an ordinary paragraph is part of how it looks.
#[test]
fn gd9_space_below_a_paragraph_outside_a_list_is_a_difference() {
    let _t = turn();
    let p_of = |style: &str, w: &str| format!("<p dir=\"ltr\" style=\"{style}\">{}</p>", span(SPAN, w));
    let text = "one\ntwo\n";
    for (second, warn) in [("line-height:1.38;margin-bottom:0pt;", false), ("line-height:1.38;margin-bottom:12pt;", true)] {
        let mut p = docs(text, &[], (0, text.len() - 1));
        p.html = Some(docs_clipboard_html(&format!("{}{}", p_of("line-height:1.38;margin-bottom:0pt;", "one"), p_of(second, "two"))));
        new_desk(vec![p]);
        let out = start(&look(), "humanize", json!({})).unwrap();
        assert_eq!(!out["replace_note"].is_null(), warn, "{second}: {}", out["replace_note"]);
    }
}

/// Every name on the clipboard is one of OLE's own notes, or there is none: it holds nothing.
fn holds_nothing(c: &Clip) -> bool {
    c.iter().all(|(n, _)| n.eq_ignore_ascii_case("DataObject") || n.eq_ignore_ascii_case("Ole Private Data"))
}

#[test]
fn a4_a_cleared_clipboard_does_not_stop_a_replace_and_is_empty_again() {
    let _t = turn();
    let mut r = seeded(20);
    let mut wrong = Wrong::default();
    let mut done = 0;
    // [nothing at all, OLE's notes, something that cannot be put back]
    let mut seen = [0; 3];
    while done < 400 {
        let (text, blocks) = document(&mut r);
        let Some(h) = highlight(&mut r, &text) else { continue };
        done += 1;
        let notes = ["DataObject", "Ole Private Data", "dataobject"];
        let mut items: Vec<(&str, Vec<u8>)> = vec![];
        for name in notes {
            if r.chance(4) && !items.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                items.push((name, r.one(&[b"" as &[u8], b"\x08\0\0\0", b"notes about a copy"]).to_vec()));
            }
        }
        // Sometimes there is more: a thing that only the program that copied it can hand over.
        let more = r.chance(3);
        if more {
            items.push((r.one(&["Embed Source", "Native", "Object Descriptor", "Link Source", "MSDEVColumnSelect", "16"]), r.one(&[b"x" as &[u8], b"\x09\x04\0\0"]).to_vec()));
            if items.last().unwrap().0 == "MSDEVColumnSelect" {
                items.last_mut().unwrap().1.clear();
            }
        }
        seen[if more { 2 } else if items.is_empty() { 0 } else { 1 }] += 1;
        let ordinary_box = r.chance(3);
        let view_only = !ordinary_box && r.chance(1);
        let (said, before, document, started) = if ordinary_box {
            new_desk(vec![box_of(2, "A note.")]);
            let before = put_on_clipboard(&items);
            let said = paste_in_a_box("New words.").map_err(|e| e.to_string());
            later();
            (said, before, "A note.".to_string(), true)
        } else {
            let mut p = docs(&text, &blocks, h);
            p.view_only = view_only;
            new_desk(vec![p]);
            let before = put_on_clipboard(&items);
            let shared = look();
            let out = start(&shared, "paraphrase", json!({}));
            later();
            let started = out.is_ok();
            // The tool itself reads the highlight and leaves the clipboard as it found it.
            wrong.check(if more { clipboard() == before } else { holds_nothing(&clipboard()) }, items.len(), || format!("after the tool, clipboard {items:?} became {:?} ({out:?})", clipboard()));
            let said = match &out {
                Ok(o) => replace(&shared, "Quite new words.\nAnd a second line.", o["original"].as_str().unwrap()),
                Err(e) => Err(e.clone()),
            };
            later();
            (said, before, text.clone(), started)
        };
        let size = items.len() * 100 + text.len();
        let what = || format!("clipboard {items:?}, box {ordinary_box}, view only {view_only}: {said:?}, document {:?}, clipboard afterwards {:?}", text_of(0), clipboard());
        if more {
            // Whatever is pasted or not, the person's clipboard is what it was.
            wrong.check(clipboard() == before, size, what);
        } else {
            wrong.check(holds_nothing(&clipboard()), size, what);
            wrong.check(started, size, what);
            if view_only {
                wrong.check(said.as_ref().is_err_and(|e| e.contains("did not take")), size, what);
            } else {
                wrong.check(said.is_ok() && text_of(0) != document && text_of(0).contains("ew words."), size, what);
            }
        }
    }
    assert!(seen.iter().all(|k| *k > 30), "{seen:?}");
    wrong.end(done);
}

// --- GD1: the lines of the answer count without the spaces and tabs at their ends ------------

/// What a model leaves at the end of a line.
const TAILS: &[&str] = &["", " ", " ", "  ", "\t", " \t "];

/// The answer with spaces and tabs at the ends of its lines, the blank ones too, with either line end.
fn untidy(r: &mut Rng, a: &str) -> String {
    let lines: Vec<String> = a.replace('\r', "").split('\n').map(|l| format!("{l}{}", r.one(TAILS))).collect();
    lines.join(r.one(&["\n", "\n", "\r\n"]))
}
/// GD1: the lines without the spaces and tabs at their ends.
fn tidy(s: &str) -> String {
    s.replace('\r', "").split('\n').map(|l| l.trim_end_matches([' ', '\t'])).collect::<Vec<_>>().join("\n")
}
/// List items of two levels, some of them ending in a space or made of Shift+Enter lines.
fn items(r: &mut Rng) -> (String, Vec<Block>) {
    let (mut lines, mut blocks) = (vec![], vec![]);
    for _ in 0..2 + r.n(4) {
        let mut line = words(r);
        if r.chance(2) {
            line = format!("{line}{}\u{b}{}", r.one(&["", " "]), words(r));
        }
        if r.chance(3) {
            line.push(' ');
        }
        lines.push(line);
        blocks.push(Block::Item(r.one(&[1, 1, 2])));
    }
    (lines.join("\n") + "\n", blocks)
}

/// The answer goes to the document twice: as the panel shows it and hands it back, and as the model
/// gave it, straight to the command.
#[test]
fn gd1_the_spaces_and_tabs_at_the_ends_of_the_answers_lines_never_reach_the_document() {
    let _t = turn();
    let mut r = seeded(21);
    let (mut wrong, mut raw_wrong) = (Wrong::default(), Wrong::default());
    let mut done = 0;
    // [as many lines, more or fewer, only the spaces differ]
    let mut seen = [0; 3];
    // [only Shift+Enter between the lines, list items, the highlight's own lines end in spaces, in a tab]
    let mut of = [0; 4];
    while done < 700 {
        let (text, blocks) = match r.n(4) {
            0 => document(&mut r),
            1 => verses(&mut r),
            2 => items(&mut r),
            _ => spaced_document(&mut r),
        };
        // Half of the time the spaces at the ends of the person's lines are tabs.
        let text = if r.chance(5) { text.replace(" \n", "\t\n").replace(" \u{b}", "\t\u{b}") } else { text };
        let Some((i, mut j)) = highlight(&mut r, &text) else { continue };
        if blocks[0] == Block::Cell {
            j = j.min(text.len() - 1);
        }
        let sel = &text[i..j];
        let part_of_a_line = lines_at(&text).iter().any(|(at, l)| {
            let (from, to) = (i.max(*at), j.min(at + l.len()));
            from < to && text[from..to].trim().is_empty() && !l.trim().is_empty()
        });
        if sel.trim().is_empty() || part_of_a_line || (sel.starts_with('\n') && matches!(blocks[text[..i].matches('\n').count()], Block::Item(_))) {
            continue;
        }
        let (lines, breaks) = parts(sel);
        let n = lines.len();
        let a = match r.n(4) {
            // The highlight's own words: nothing but the white space at the line ends is the model's.
            0 => {
                let own = tidy(&lines.join("\n"));
                untidy(&mut r, &own)
            }
            k => {
                let m = if k == 1 { n } else { 1 + r.n(4) };
                let said = answer(&mut r, m);
                untidy(&mut r, &said)
            }
        };
        done += 1;
        let same = same_lines(&tidy(&sel.replace('\u{b}', "\n")), &tidy(&a));
        let m = tidy(&a).split('\n').filter(|l| !l.trim().is_empty()).count();
        seen[if same { 2 } else { (m != n) as usize }] += 1;
        of[0] += (n >= 2 && !breaks[1..n].iter().any(|b| b.contains('\n'))) as usize;
        of[1] += matches!(blocks[text[..i].matches('\n').count()], Block::Item(_)) as usize;
        of[2] += lines.iter().any(|l| l.ends_with(' ')) as usize;
        of[3] += lines.iter().any(|l| l.ends_with('\t')) as usize;
        let s = if same { sel.to_string() } else { exact(sel, &tidy(&a)) };
        let expected = if same { text.clone() } else { format!("{}{s}{}", &text[..i], &text[j..]) };
        let expected_shown = s.replace('\u{b}', "\n").trim().to_string();
        let size = sel.len() + a.len();
        for through_the_panel in [true, false] {
            new_desk(vec![docs(&text, &blocks, (i, j))]);
            desk().model_says = Some(a.clone());
            let before = put_on_clipboard(&[("13", b"a phone number".to_vec())]);
            let shared = look();
            let out = start(&shared, "paraphrase", json!({})).unwrap();
            let shown = out["rewritten"].as_str().unwrap_or_default().to_string();
            let said = replace(&shared, if through_the_panel { &shown } else { &a }, out["original"].as_str().unwrap());
            later();
            let got = text_of(0);
            let what = || format!("document {text:?} {blocks:?}\n highlight {sel:?} at {i}\n model {a:?}\n panel    {shown:?}\n expected {expected_shown:?}\n said {said:?}\n became   {got:?}\n expected {expected:?}");
            let into = if through_the_panel { &mut wrong } else { &mut raw_wrong };
            if through_the_panel {
                into.check(shown == expected_shown, size, what);
            }
            into.check(got == expected && clipboard() == before, size, what);
            if same {
                into.check(said.as_ref().is_err_and(|e| e.contains("same") || e.contains("nothing to replace")) && pastes() == 0, size, what);
            } else {
                into.check(said.is_ok(), size, what);
            }
        }
    }
    assert!(seen.iter().all(|k| *k > 100) && of.iter().all(|k| *k > 80), "the generator must reach each case: {seen:?} {of:?}");
    wrong.0.extend(raw_wrong.0);
    wrong.end(done * 2);
}

// --- GD9: the warning that the text above becomes a heading --------------------------------

fn says_heading_above(note: &str) -> bool {
    note.contains("above") && note.contains("heading")
}
fn says_normal_text(note: &str) -> bool {
    note.contains("normal text")
}

/// Copies of headings of every level, paragraphs, list items (also with a heading in them), links,
/// empty paragraphs and lines that hold only spaces or tabs, which are no runs of text.
#[test]
fn gd9_a_heading_last_under_other_text_is_said_to_turn_that_text_into_a_heading() {
    let _t = turn();
    let mut r = seeded(22);
    let mut wrong = Wrong::default();
    let text = "One two three four.\n";
    // [heading last under other text, only headings, heading above a plain paragraph, heading and a list item last, no heading]
    let mut seen = [0; 5];
    let mut blank_behind = 0;
    for _ in 0..1500 {
        let mut html = String::new();
        let mut runs: Vec<(&str, &str)> = vec![];
        let mut tagged = false;
        let kinds: &[&str] = match r.n(7) {
            0 => &["h1", "h2", "h3", "h4", "h5", "h6"],
            1 => &["h2"],
            _ => &["p", "p", "h1", "h2", "h3", "li", "lih"],
        };
        let mut blank_last = false;
        for _ in 0..1 + r.n(5) {
            if r.chance(1) {
                html += "<br />";
                continue;
            }
            let blank = r.chance(2);
            let block = if blank { r.one(&["p", "h1", "h2", "li"]) } else { r.one(kinds) };
            let look = if r.chance(8) { "" } else { "color:#ff0000;" };
            let word = if blank { r.one(&[" ", "  ", "\t", " \t "]) } else { r.one(&["one", "two", "R&amp;D", "a\tb", "x\u{a0}y", "end "]) };
            let mut words = span(&format!("font-weight:400;{look}"), word);
            if !blank && r.chance(1) {
                words = format!("<a href=\"https://example.com\" style=\"text-decoration:none;\">{words}</a>");
                tagged = true;
            }
            if !blank {
                runs.push((block, look));
            }
            blank_last = blank;
            let head = |tag: &str| format!("<{tag} dir=\"ltr\" style=\"line-height:1.38;margin-top:18pt;margin-bottom:6pt;\">{words}</{tag}>");
            html += &match block {
                "li" => format!("<ul><li dir=\"ltr\" aria-level=\"1\"><p dir=\"ltr\">{words}</p></li></ul>"),
                "lih" => format!("<ul><li dir=\"ltr\" aria-level=\"1\">{}</li></ul>", head("h2")),
                "p" => format!("<p dir=\"ltr\">{words}</p>"),
                tag => head(tag),
            };
        }
        if runs.is_empty() {
            continue;
        }
        let in_heading = |b: &str| b.starts_with('h') || b == "lih";
        let heading = runs.iter().any(|(b, _)| in_heading(b));
        let last = runs.last().unwrap().0;
        let above = in_heading(last) && runs.iter().any(|(b, _)| !in_heading(b));
        let normal = heading && last == "p";
        let warned = tagged || runs.iter().any(|x| *x != runs[0]);
        seen[if !heading { 4 } else if above { 0 } else if normal { 2 } else if runs.iter().all(|(b, _)| in_heading(b)) { 1 } else { 3 }] += 1;
        blank_behind += (blank_last && above) as usize;
        let mut p = docs(text, &[], (0, text.len() - 1));
        p.html = Some(docs_clipboard_html(&html));
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let note = out["replace_note"].as_str().unwrap_or_default().to_string();
        let what = || format!("{html:?}: note {note:?} (above {above}, normal text {normal}, warning {warned})");
        wrong.check(!note.is_empty() == warned && out["replace_blocked"] == json!(false), html.len(), what);
        wrong.check(says_heading_above(&note) == above, html.len(), what);
        wrong.check(says_normal_text(&note) == normal, html.len(), what);
        // A warning never stops Replace.
        let said = replace(&shared, "New words.", out["original"].as_str().unwrap());
        later();
        wrong.check(said.is_ok(), html.len(), what);
    }
    assert!(seen.iter().all(|k| *k > 50) && blank_behind > 20, "{seen:?} {blank_behind}");
    wrong.end(1500);
}

/// The warning against what Google Docs then does: paragraphs and headings, empty paragraphs and lines
/// of spaces between them. A highlight that starts or ends on a line without words is left out, as what
/// Docs does with it is not measured.
#[test]
fn gd9_the_warning_says_what_replace_then_does_to_headings_and_paragraphs() {
    let _t = turn();
    let mut r = seeded(23);
    let mut wrong = Wrong::default();
    let mut done = 0;
    // [the text above became a heading, a heading became normal text, neither]
    let mut seen = [0; 3];
    let mut empty_between = 0;
    while done < 500 {
        let (mut lines, mut blocks) = (vec![], vec![]);
        let paragraphs = 2 + r.n(4);
        for k in 0..paragraphs {
            // Empty lines and lines of spaces stand between the others more often than at an end.
            if r.chance(if k > 0 && k + 1 < paragraphs { 4 } else { 1 }) {
                lines.push(r.one(&["", "", "  ", "\t"]).to_string());
                blocks.push(Block::Para);
            } else {
                let mut line = words(&mut r);
                if r.chance(2) {
                    line = format!("{line}\u{b}{}", words(&mut r));
                }
                if r.chance(2) {
                    line.push(' ');
                }
                lines.push(line);
                blocks.push(r.one(&[Block::Para, Block::Para, Block::Heading(1), Block::Heading(2), Block::Heading(3)]));
            }
        }
        let text = lines.join("\n") + "\n";
        let Some((mut i, mut j)) = highlight(&mut r, &text) else { continue };
        if r.chance(3) {
            (i, j) = (0, text.len());
        }
        let sel = &text[i..j];
        let body = sel.strip_suffix('\n').unwrap_or(sel);
        let with_words = |p: &str| !p.trim().is_empty();
        if !body.split('\n').next().is_some_and(with_words) || !body.split('\n').next_back().is_some_and(with_words) {
            continue;
        }
        done += 1;
        let first = text[..i].matches('\n').count();
        let pieces: Vec<&str> = body.split('\n').collect();
        let kinds: Vec<Block> = pieces.iter().enumerate().filter(|(_, p)| with_words(p)).map(|(k, _)| blocks[first + k]).collect();
        let is_heading = |b: &Block| matches!(b, Block::Heading(_));
        // Inside one paragraph Docs copies spans only, and the paragraph keeps its kind.
        let several = pieces.len() > 1;
        let last = *kinds.last().unwrap();
        let above = several && is_heading(&last) && kinds.iter().any(|k| !is_heading(k));
        let normal = several && !is_heading(&last) && kinds.iter().any(is_heading);
        seen[if above { 0 } else if normal { 1 } else { 2 }] += 1;
        empty_between += (above && pieces.iter().any(|p| !with_words(p))) as usize;
        let m = 1 + r.n(4);
        let a = answer(&mut r, m);
        if same_lines(sel, &a) {
            continue;
        }
        new_desk(vec![docs(&text, &blocks, (i, j))]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        let note = out["replace_note"].as_str().unwrap_or_default().to_string();
        let said = replace(&shared, &a, out["original"].as_str().unwrap());
        later();
        let now = desk().pages[0].clone();
        // The paragraphs that came out of the highlight.
        let others = text.matches('\n').count() - sel.strip_suffix('\n').unwrap_or(sel).matches('\n').count();
        let after: Vec<Block> = (first..first + (now.text.matches('\n').count() - others) + 1).map(|k| now.block(k)).collect();
        let what = || format!("document {text:?} {blocks:?}\n highlight {sel:?}\n answer {a:?}: {said:?}\n note {note:?}\n became {:?} {after:?}", now.text);
        wrong.check(said.is_ok(), text.len(), what);
        wrong.check(says_heading_above(&note) == above, text.len(), what);
        wrong.check(says_normal_text(&note) == normal, text.len(), what);
        if above {
            wrong.check(after.iter().all(|b| *b == last), text.len(), what);
        }
        if normal {
            wrong.check(after.iter().all(|b| *b == Block::Para), text.len(), what);
        }
    }
    wrong.end(done);
    assert!(seen.iter().all(|k| *k > 60) && empty_between > 15, "{seen:?} {empty_between}");
}
