//! One person at a pretend Windows computer, with Google Docs, Notepad and other pages open, using
//! GSpot's tools and Replace. Each test looks at what the person can see afterwards: the document,
//! the other boxes, the clipboard and the message.
use gspot_google_docs_tests::{
    commands::{answer_for, replace_range, replace_range_inner, run_feature_inner, set_settings, AppHandle, Settings, HostDoc, HostState, MadeFor, Shared, State},
    raw::TEXT,
    uia::{Element, Watcher},
    world::{desk, new_desk, Block, Kind, Page},
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

const DOC: &str = "https://docs.google.com/document/d/1aBcD/edit";
const STORY: &str = "Chapter one.\n\n  The river was high that spring.\nNobody slept well. \n\nChapter two.\nNobody slept well. The end.\n";
const RIVER: &str = "The river was high that spring.";
const NOTE: &str = "We met the new supplier on Monday.";
/// Each tool and what the panel sends with it when the person starts it.
fn eight() -> [(&'static str, Value); 8] {
    [
        ("paraphrase", json!({"style": "Simple"})),
        ("humanize", json!({"voice_name": "The Naturalist", "voice_description": "plain"})),
        ("translate", json!({"target": "Spanish", "whole": true})),
        ("explain", json!({"whole": true})),
        ("tone", json!({})),
        ("reactions", json!({"audience": "Teammates", "audience_desc": "peers"})),
        ("detector", json!({})),
        ("plagiarism", json!({})),
    ]
}

// There is one desktop, so one test at a time.
static TURN: Mutex<()> = Mutex::new(());
fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn page(window: isize, kind: Kind, above: &[&'static str], text: &str) -> Page {
    Page { window, kind, above: above.to_vec(), text: text.into(), highlight: (0, 0), password: false, view_only: false, copy_takes: 30, paste_takes: 40, stopped_programs: 0, waits_for_owner: 0, grabbed_after_copy: 0, grabbed_after_paste: 0, html: None, copy_adds: ("", ""), blocks: vec![], reselect_after_paste: None }
}
/// Google Docs keeps its typing box in a frame that has no address.
fn docs(text: &str) -> Page {
    page(1, Kind::Drawn, &["", "about:blank", "", DOC, "", ""], text)
}
fn docs_with(text: &str, highlight: &str) -> Page {
    let mut p = docs(text);
    p.select(highlight);
    p
}
fn notepad() -> Page {
    page(2, Kind::Plain, &["", ""], NOTE)
}

/// GSpot's host loop looks at the box that has the focus.
fn look() -> Shared {
    let (front, p) = { let d = desk(); (d.front, d.pages[d.front].clone()) };
    let drawn = p.kind != Kind::Plain;
    let doc = HostDoc { id: format!("box{front}"), text: if drawn { String::new() } else { p.text.clone() }, active: true, ..Default::default() };
    Arc::new(Mutex::new(HostState { doc: Some(doc), element: Some(Element::of(front)), ..Default::default() }))
}

fn wait_for<T>(f: impl std::future::Future<Output = T>) -> T {
    let mut f = std::pin::pin!(f);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            return v;
        }
    }
}
fn start(shared: &Shared, tool: &str, args: Value) -> Result<Value, String> {
    wait_for(run_feature_inner(&AppHandle, shared, tool, args))
}
/// The person presses Replace under an answer that was made from `source`.
fn replace(shared: &Shared, answer: &str, source: &str) -> Result<(), String> {
    replace_range_inner(&AppHandle, shared, 0, 0, answer, Some(source)).map(|_| ())
}
fn later() {
    desk().pass(3_000);
}
fn text_of(page: usize) -> String {
    desk().pages[page].text.clone()
}
/// The clipboard without the mark that tells the clipboard history to stay out.
fn clipboard() -> Vec<(String, Vec<u8>)> {
    let d = desk();
    let mut c: Vec<_> = d.clip.iter().map(|(f, b)| (d.names.get(f).cloned().unwrap_or(f.to_string()), b.clone())).filter(|(n, _)| n != "ExcludeClipboardContentFromMonitorProcessing").collect();
    c.sort();
    c
}
fn person_copied(items: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
    {
        let mut d = desk();
        let items = items.iter().map(|(name, data)| (name.parse().unwrap_or_else(|_| d.register(name)), data.to_vec())).collect();
        d.set_clip(items);
    }
    clipboard()
}
/// The clipboard as Windows tools show it: `\r\n` line breaks.
fn crlf(s: &str) -> String {
    s.replace('\n', "\r\n")
}

#[test]
fn every_tool_works_on_exactly_the_highlighted_text() {
    let _t = turn();
    let highlight = "  The river was high that spring.\nNobody slept well. \n";
    for (tool, args) in eight() {
        new_desk(vec![docs_with(STORY, highlight)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let out = start(&look(), tool, args).unwrap_or_else(|e| panic!("{tool}: {e}"));
        later();
        let d = desk();
        assert_eq!(d.asked, [(tool.to_string(), crlf(highlight))], "{tool}");
        assert_eq!(out["original"], json!(crlf(highlight)), "{tool}: Replace has to know what the answer is for");
        assert_eq!(d.keys, [('C', 0)], "{tool}: one Ctrl+C and nothing else");
        assert_eq!(d.pages[0].text, STORY, "{tool}");
        drop(d);
        assert_eq!(clipboard(), before, "{tool}");
    }
}

#[test]
fn what_gspot_runs_by_itself_never_presses_a_key() {
    let _t = turn();
    for (tool, args) in [
        ("score", json!({})),
        ("rewriter_scan", json!({})),
        ("spot_check", json!({"auto": true})),
        ("spot_check", json!({})),
        ("summarize", json!({})),
        // Tone Detector's own check sends the text of the box that it was watching.
        ("tone", json!({"text": NOTE})),
        ("rewrite_phrase", json!({"sentence": NOTE, "phrase": "met"})),
        ("ping_llm", json!({})),
    ] {
        new_desk(vec![docs_with(STORY, RIVER), notepad()]);
        let before = person_copied(&[("13", b"a phone number")]);
        let _ = start(&look(), tool, args);
        later();
        let d = desk();
        assert_eq!(d.keys, [], "{tool}");
        assert!(d.asked.iter().all(|(_, text)| !text.contains("river")), "{tool}: {:?}", d.asked);
        drop(d);
        assert_eq!(clipboard(), before, "{tool}");
    }
}

#[test]
fn only_a_google_docs_document_ever_gets_a_key() {
    let _t = turn();
    let elsewhere: &[(&str, &[&'static str])] = &[
        ("a page that only names Docs in its address", &["https://example.com/?next=https://docs.google.com/document/d/1/edit"]),
        ("a page that names Docs after #", &["https://example.com/#https://docs.google.com/document/d/1/edit"]),
        ("a look-alike host", &["https://docs.google.com.example.com/document/d/1/edit"]),
        ("a look-alike host before", &["https://notdocs.google.com/document/d/1/edit"]),
        ("a name before the host", &["https://docs.google.com@example.com/document/d/1/edit"]),
        ("a page without encryption", &["http://docs.google.com/document/d/1/edit"]),
        ("Google Sheets", &["https://docs.google.com/spreadsheets/d/1/edit"]),
        ("Google Slides", &["https://docs.google.com/presentation/d/1/edit"]),
        ("Google Forms", &["https://docs.google.com/forms/d/1/edit"]),
        ("the start page of Google", &["https://www.google.com/"]),
        ("a code editor in the browser", &["", "https://github.dev/me/repo"]),
        ("a box of another site inside a Docs page", &["https://addon.example.com/sidebar", "", DOC]),
        ("an app without any address", &["", ""]),
        ("an app that is no web page at all", &[]),
    ];
    for (name, above) in elsewhere {
        for (tool, args) in eight() {
            for kind in [Kind::Terminal, Kind::Drawn] {
                let mut p = page(1, kind, above, STORY);
                p.select(RIVER);
                new_desk(vec![p]);
                let before = person_copied(&[("13", b"a phone number")]);
                let shared = look();
                let said = start(&shared, tool, args.clone()).expect_err("there is nothing to read here");
                assert!(!said.trim().is_empty());
                assert!(replace(&shared, "anything", RIVER).is_err(), "{name}");
                later();
                let d = desk();
                assert_eq!(d.keys, [], "{tool} in {name}");
                assert_eq!((d.pages[0].stopped_programs, d.pages[0].text.as_str()), (0, STORY), "{tool} in {name}");
                assert_eq!(d.asked, [], "{tool} in {name}");
                drop(d);
                assert_eq!(clipboard(), before, "{tool} in {name}");
            }
        }
    }
}

#[test]
fn every_address_of_a_google_docs_document_works() {
    let _t = turn();
    for address in [
        DOC,
        "https://docs.google.com/document/d/1aBcD/edit?tab=t.0#heading=h.1",
        "https://docs.google.com/document/u/1/d/1aBcD/edit",
        "https://docs.google.com/a/school.edu/document/d/1aBcD/edit",
    ] {
        let mut p = docs_with(STORY, RIVER);
        p.above = vec!["", "about:blank", address];
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap_or_else(|e| panic!("{address}: {e}"));
        replace(&shared, out["rewritten"].as_str().unwrap(), out["original"].as_str().unwrap()).unwrap();
        later();
        assert_eq!(text_of(0), STORY.replace(RIVER, &answer_for(RIVER)), "{address}");
    }
}

/// GD1 and A5, for highlights of the story picked with a fixed seed, also ones that are there twice or
/// start and end in the white space. The person's spaces and line breaks around the words stay as they are, and
/// each line of an answer with as many lines goes where a line of the highlight was, so the breaks
/// between them stay too. The answer's lines go in without the spaces and tabs at their ends, also where
/// the highlight's own line ends in them; those behind the highlight's last word stay. The two highlights
/// named first start or end with spaces on an otherwise empty piece of a line.
#[test]
fn replace_changes_only_the_highlight_and_keeps_the_spaces_and_line_breaks_around_it() {
    let _t = turn();
    let cuts: Vec<usize> = (0..=STORY.len()).filter(|i| STORY.is_char_boundary(*i)).collect();
    let mut wrong: Vec<(usize, String)> = vec![];
    let other: u64 = std::env::var("SEED").map_or(0, |s| s.parse().expect("SEED is a number"));
    let mut seed: u64 = 20_261_222 ^ other.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut pick = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    // The space that ends a line, with the breaks after it; and the indent of the next line.
    let well = STORY.find(" \n\nChapter").unwrap();
    let one = STORY.find(".\n\n  ").unwrap();
    let mut highlights = vec![(well, well + " \n\nC".len()), (one, one + ".\n\n ".len())];
    while highlights.len() < 400 {
        let (a, b) = (cuts[pick(cuts.len())], cuts[pick(cuts.len())]);
        if !STORY[a.min(b)..a.max(b)].trim().is_empty() {
            highlights.push((a.min(b), a.max(b)));
        }
    }
    let done = highlights.len();
    let mut inner_ends = 0;
    for (n, &(a, b)) in highlights.iter().enumerate() {
        let piece = &STORY[a..b];
        let mut p = docs(STORY);
        p.highlight = (a, b);
        new_desk(vec![p]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        // Models like to add or drop white space at the ends of an answer.
        let answer = match n % 3 { 0 => answer_for(piece), 1 => format!("\n{} ", answer_for(piece)), _ => format!("{}\n\n", answer_for(piece)) };
        let said = replace(&shared, &answer, out["original"].as_str().unwrap());
        later();
        let core = piece.trim();
        let lead = &piece[..piece.find(core).unwrap()];
        let tail = &piece[lead.len() + core.len()..];
        // GD1: the lines of the answer, without spaces and tabs at their ends. A line without words is
        // no line of the answer: the highlight's own stands there.
        let answered = answer_for(piece);
        let new: Vec<&str> = answered.split('\n').map(|l| if l.trim().is_empty() { l } else { l.trim_end_matches([' ', '\t']) }).collect();
        let new = new.join("\n");
        inner_ends += (new != answered) as usize;
        let expected = format!("{}{lead}{new}{tail}{}", &STORY[..a], &STORY[b..]);
        let got = text_of(0);
        if said.is_err() || got != expected || clipboard() != before {
            wrong.push((piece.len(), format!("highlight {piece:?} at {a}: {said:?}\n  became   {got:?}\n  expected {expected:?}")));
        }
    }
    assert!(inner_ends > 20, "too few highlights hold a line that ends in a space: {inner_ends}");
    wrong.sort();
    let shown: Vec<&String> = wrong.iter().take(8).map(|(_, w)| w).collect();
    assert!(wrong.is_empty(), "{} of {done} highlights went wrong. The smallest:\n{shown:#?}", wrong.len());
}

#[test]
fn replace_changes_nothing_when_the_highlight_is_not_the_text_of_the_answer() {
    let _t = turn();
    for (what, now) in [
        ("another sentence", "Chapter two."),
        ("one word less", "The river was high that"),
        ("one more line break", "The river was high that spring.\n"),
        ("the space in front too", " The river was high that spring."),
        ("the same words and the next ones", "The river was high that spring.\nNobody"),
        ("nothing", ""),
    ] {
        new_desk(vec![docs_with(STORY, RIVER)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "translate", json!({})).unwrap();
        desk().pages[0].select(now);
        let said = replace(&shared, out["translation"].as_str().unwrap(), out["original"].as_str().unwrap()).expect_err(what);
        later();
        assert!(said.to_lowercase().contains("highlight"), "{what}: {said:?} does not say what to do");
        assert_eq!(text_of(0), STORY, "{what}");
        assert_eq!(clipboard(), before, "{what}");
    }
}

#[test]
fn replace_never_writes_into_the_box_that_the_person_moved_to() {
    let _t = turn();
    // At any moment after Replace the person clicks in Notepad, or in another box of the same browser window.
    for other_window in [2, 1] {
        let (mut replaced, mut refused) = (0, 0);
        for ms in (0..1_900).step_by(7) {
            let mut other = notepad();
            other.window = other_window;
            new_desk(vec![docs_with(STORY, RIVER), other]);
            let before = person_copied(&[("13", b"a phone number")]);
            let shared = look();
            desk().after(ms, |w| w.front = 1);
            let said = replace(&shared, "New words.", RIVER);
            later();
            assert_eq!(text_of(1), NOTE, "Notepad changed, {ms} ms after Replace");
            let now = text_of(0);
            if now == STORY {
                refused += 1;
                assert!(!said.expect_err("it said Replaced and nothing changed").is_empty());
            } else {
                replaced += 1;
                assert_eq!(now, STORY.replace(RIVER, "New words."), "{ms} ms after Replace");
            }
            assert_eq!(clipboard(), before, "{ms} ms after Replace");
        }
        assert!(replaced > 0 && refused > 0, "the test must see both ends: {replaced} replaced, {refused} refused");
    }
}

#[test]
fn a_tool_reads_nothing_from_the_box_that_the_person_moved_to() {
    let _t = turn();
    // The tool was started in Google Docs; right after that the person clicks in a terminal page of the same window.
    for ms in (0..400).step_by(7) {
        let mut terminal = page(1, Kind::Terminal, &["https://shell.example.com/"], "$ make deploy");
        terminal.select("make deploy");
        new_desk(vec![docs_with(STORY, RIVER), terminal]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        desk().after(ms, |w| w.front = 1);
        let out = start(&shared, "explain", json!({"whole": true}));
        later();
        let d = desk();
        assert_eq!(d.pages[1].stopped_programs, 0, "Ctrl+C went to the terminal, {ms} ms after the press");
        assert!(d.asked.iter().all(|(_, t)| t == RIVER), "{:?}", d.asked);
        assert_eq!(out.is_ok(), d.asked.len() == 1);
        drop(d);
        assert_eq!(clipboard(), before, "{ms}");
    }
}

#[test]
fn a_document_that_only_shows_its_text_stays_and_the_person_hears_it() {
    let _t = turn();
    let mut p = docs_with(STORY, RIVER);
    p.view_only = true;
    new_desk(vec![p]);
    let before = person_copied(&[("13", b"a phone number")]);
    let shared = look();
    let out = start(&shared, "paraphrase", json!({})).unwrap();
    let said = replace(&shared, "New words.", out["original"].as_str().unwrap()).expect_err("nothing was replaced");
    later();
    assert!(said.to_lowercase().contains("edit"), "{said:?}");
    assert_eq!(text_of(0), STORY);
    assert_eq!(clipboard(), before);
}

#[test]
fn a_slow_page_still_gets_the_answer() {
    let _t = turn();
    for (copy, paste) in [(5, 5), (300, 250), (900, 700)] {
        let mut p = docs_with(STORY, RIVER);
        (p.copy_takes, p.paste_takes) = (copy, paste);
        new_desk(vec![p]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        replace(&shared, "New words.", out["original"].as_str().unwrap()).unwrap();
        later();
        assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "copy {copy} ms, paste {paste} ms");
        assert_eq!(clipboard(), before);
    }
}

#[test]
fn a_page_that_is_too_slow_does_not_leave_the_highlight_on_the_clipboard() {
    let _t = turn();
    // A long document on an old computer: the copy arrives after a second and a half.
    let mut p = docs_with(STORY, RIVER);
    p.copy_takes = 1_500;
    new_desk(vec![p]);
    let before = person_copied(&[("13", b"a phone number")]);
    let out = start(&look(), "tone", json!({}));
    later();
    assert_eq!(clipboard(), before, "the tool said {out:?}");
}

#[test]
fn two_runs_at_once_never_mix_and_the_clipboard_survives_them() {
    let _t = turn();
    for round in 0..25 {
        new_desk(vec![docs_with(STORY, RIVER)]);
        let before = person_copied(&[("13", b"a phone number"), ("HTML Format", b"<b>a phone number</b>")]);
        let shared = look();
        let tools = ["paraphrase", "tone", "translate"].map(|tool| {
            let shared = shared.clone();
            std::thread::spawn(move || start(&shared, tool, json!({})))
        });
        for t in tools {
            let out = t.join().unwrap().unwrap_or_else(|e| panic!("round {round}: {e}"));
            assert_eq!(out["original"], json!(RIVER), "round {round}");
        }
        later();
        assert!(desk().asked.iter().all(|(_, t)| t == RIVER), "round {round}: {:?}", desk().asked);
        assert_eq!(clipboard(), before, "round {round}");
    }
}

#[test]
fn a_tool_and_replace_at_once_never_mix() {
    let _t = turn();
    for round in 0..25 {
        new_desk(vec![docs_with(STORY, RIVER)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let other = shared.clone();
        let tool = std::thread::spawn(move || start(&other, "explain", json!({})));
        let replaced = replace(&shared, "New words.", RIVER);
        let explained = tool.join().unwrap();
        later();
        replaced.unwrap_or_else(|e| panic!("round {round}: {e}"));
        assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "round {round}");
        // The tool came first and has the old text, or it came second and nothing was highlighted any more.
        match explained {
            Ok(out) => assert_eq!(out["original"], json!(RIVER), "round {round}"),
            Err(said) => assert!(said.contains("highlight"), "round {round}: {said}"),
        }
        assert!(desk().asked.iter().all(|(_, t)| t == RIVER), "round {round}: {:?}", desk().asked);
        assert_eq!(clipboard(), before, "round {round}");
    }
}

/// What people have on the clipboard. Names are registered formats, numbers are the ones of Windows.
fn clipboards() -> Vec<(&'static str, Vec<(&'static str, &'static [u8])>)> {
    vec![
        ("nothing", vec![]),
        ("text", vec![("13", b"a phone number")]),
        ("a formatted text", vec![("13", b"Total"), ("HTML Format", b"<b>Total</b>"), ("Rich Text Format", b"{\\rtf1 Total}"), ("16", b"\x09\x04\0\0")]),
        ("a screenshot", vec![("8", b"dib pixels"), ("17", b"dib v5 pixels"), ("PNG", b"\x89PNG")]),
        ("a drawing", vec![("14", b"enhanced metafile")]),
        ("a chart and its text", vec![("14", b"enhanced metafile"), ("13", b"Q1 Q2 Q3")]),
        ("files from the Explorer", vec![("15", b"C:\\a.txt\0C:\\b.txt\0"), ("Preferred DropEffect", b"\x05\0\0\0")]),
        ("a column from a code editor", vec![("13", b"a\r\nb\r\nc"), ("MSDEVColumnSelect", b"")]),
    ]
}

#[test]
fn the_clipboard_holds_what_it_held_before_whatever_the_person_does() {
    let _t = turn();
    for (what, items) in clipboards() {
        for case in ["a tool", "a tool and Replace", "Replace over other text", "nothing highlighted", "too much highlighted", "a document that only shows its text"] {
            let long = "x".repeat(12_001);
            let mut p = match case {
                "nothing highlighted" => docs(STORY),
                "too much highlighted" => docs_with(&long, &long),
                _ => docs_with(STORY, RIVER),
            };
            p.view_only = case.contains("only shows");
            new_desk(vec![p]);
            let before = person_copied(&items);
            let shared = look();
            match case {
                "Replace over other text" => assert!(replace(&shared, "New words.", "Chapter two.").is_err()),
                "a document that only shows its text" => assert!(replace(&shared, "New words.", RIVER).is_err()),
                "nothing highlighted" | "too much highlighted" => assert!(start(&shared, "tone", json!({})).is_err()),
                _ => {
                    start(&shared, "tone", json!({})).unwrap_or_else(|e| panic!("{case} with {what}: {e}"));
                    if case.contains("and Replace") {
                        replace(&shared, "New words.", RIVER).unwrap_or_else(|e| panic!("{case} with {what}: {e}"));
                    }
                }
            }
            later();
            assert_eq!(clipboard(), before, "{case}, with {what} on the clipboard");
        }
    }
}

#[test]
fn a_mail_attachment_on_the_clipboard_is_not_lost() {
    let _t = turn();
    // It lives inside the mail program: nobody else can put it back, so GSpot has to leave it alone and say so.
    new_desk(vec![docs_with(STORY, RIVER)]);
    let before = person_copied(&[("FileGroupDescriptorW", b"report.pdf"), ("FileContents", b"")]);
    let shared = look();
    for said in [start(&shared, "detector", json!({})).map(|_| ()), replace(&shared, "New words.", RIVER)] {
        let said = said.expect_err("it had to stop");
        assert!(said.to_lowercase().contains("cop"), "{said:?} does not say what is in the way");
    }
    later();
    assert_eq!(clipboard(), before);
    assert_eq!(text_of(0), STORY);
    assert_eq!(desk().asked, []);
}

#[test]
fn another_program_that_holds_the_clipboard_delays_nothing_and_loses_nothing() {
    let _t = turn();
    // For a moment (a clipboard manager), and for good (a program that hangs).
    for hold in [100, 1_000_000] {
        new_desk(vec![docs_with(STORY, RIVER)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let until = desk().now + hold;
        desk().clip_taken_until = until;
        let shared = look();
        let said = replace(&shared, "New words.", RIVER);
        desk().clip_taken_until = 0;
        later();
        if hold == 100 {
            said.unwrap();
            assert_eq!(text_of(0), STORY.replace(RIVER, "New words."));
        } else {
            assert!(!said.expect_err("nobody can replace now").is_empty());
            assert_eq!(text_of(0), STORY);
        }
        assert_eq!(clipboard(), before, "held for {hold} ms");
    }
}

#[test]
fn twelve_thousand_characters_work_and_one_more_gets_a_clear_message() {
    let _t = turn();
    // Characters as people count them: letters outside English and emoji are one each.
    for letter in ["a", "\u{e9}", "\u{65e5}", "\u{1f600}"] {
        for (tool, args) in eight() {
            let fits = letter.repeat(12_000);
            new_desk(vec![docs_with(&fits, &fits)]);
            start(&look(), tool, args.clone()).unwrap_or_else(|e| panic!("{tool}, 12,000 times {letter}: {e}"));
            assert_eq!(desk().asked, [(tool.to_string(), fits)]);

            let long = letter.repeat(12_001);
            new_desk(vec![docs_with(&long, &long)]);
            let said = start(&look(), tool, args).expect_err("one too many");
            assert!(said.contains("12,000") && said.contains("too long"), "{tool}: {said:?}");
            assert_eq!(desk().asked, [], "{tool}: the text is not sent, and costs nothing");
        }
    }
}

#[test]
fn nothing_highlighted_gets_a_clear_message() {
    let _t = turn();
    for highlight in ["", "\n\n", " \n"] {
        for (tool, args) in eight() {
            new_desk(vec![docs_with(STORY, highlight)]);
            let said = start(&look(), tool, args).expect_err("there is nothing to work on");
            later();
            assert!(said.contains("Google Docs") && said.contains("highlight"), "{tool}: {said:?}");
            assert_eq!(desk().asked, [], "{tool}");
            assert_eq!(text_of(0), STORY);
        }
    }
}

#[test]
fn other_boxes_work_as_before() {
    let _t = turn();
    let selected = "the new supplier";
    let at = NOTE.find(selected).unwrap();
    for (tool, args) in eight() {
        new_desk(vec![notepad()]);
        let before = person_copied(&[("13", b"a phone number")]);
        let out = start(&look(), tool, args).unwrap();
        assert_eq!(desk().asked, [(tool.to_string(), NOTE.to_string())]);
        assert_eq!(out.get("original"), None, "{tool}: that is for Google Docs only");
        assert_eq!(desk().keys, [], "{tool}");
        assert_eq!(clipboard(), before, "{tool}");
    }
    // Selected words, and Replace into the range that GSpot read.
    new_desk(vec![notepad()]);
    let shared = look();
    {
        let mut st = shared.lock().unwrap();
        let d = st.doc.as_mut().unwrap();
        (d.sel_start, d.sel_end, d.selected_text) = (at, at + selected.len(), selected.into());
    }
    let out = start(&shared, "paraphrase", json!({"style": "Simple"})).unwrap();
    assert_eq!((desk().asked[0].1.as_str(), &out["used_selection"]), (selected, &json!(true)));
    replace_range_inner(&AppHandle, &shared, at, at + selected.len(), "Ann", None).unwrap();
    assert_eq!(text_of(0), "We met Ann on Monday.");
    assert_eq!(desk().keys, []);
}

#[test]
fn a_box_that_is_not_in_use_any_more_gets_no_key() {
    let _t = turn();
    new_desk(vec![docs_with(STORY, RIVER)]);
    let shared = look();
    shared.lock().unwrap().doc.as_mut().unwrap().active = false;
    for (tool, args) in eight() {
        assert!(start(&shared, tool, args).is_err(), "{tool}");
    }
    assert_eq!(desk().keys, []);
    assert_eq!(desk().asked, []);

    // The password box of the same page has the focus now.
    let mut password = docs(STORY);
    password.password = true;
    password.select(RIVER);
    new_desk(vec![docs_with(STORY, RIVER), password]);
    let shared = look();
    desk().front = 1;
    assert!(start(&shared, "tone", json!({})).is_err());
    assert_eq!(desk().keys, []);
}

#[test]
fn the_copied_text_is_off_the_clipboard_while_the_tool_works() {
    let _t = turn();
    new_desk(vec![docs_with(STORY, RIVER)]);
    person_copied(&[("13", b"a phone number")]);
    let shared = look();
    start(&shared, "paraphrase", json!({})).unwrap();
    // No waiting here: this is the moment that the answer is there.
    assert_eq!(desk().clip.iter().find(|(f, _)| *f == TEXT).map(|(_, b)| b.clone()), Some(b"a phone number".to_vec()));
}

// --- A busy program, and a clipboard that another program holds -------------------------------

#[test]
fn a_busy_program_that_was_copied_from_hides_nothing_and_costs_nothing() {
    let _t = turn();
    // Windows gives up on a program after 5 seconds; the browser has the clipboard open all that time.
    for wait in [5_000, 5_300, 8_000] {
        for (tool, args) in eight() {
            let mut p = docs_with(STORY, RIVER);
            p.waits_for_owner = wait;
            new_desk(vec![p]);
            let before = person_copied(&[("13", b"a phone number"), ("HTML Format", b"<b>a phone number</b>")]);
            let out = start(&look(), tool, args).unwrap_or_else(|e| panic!("{tool}, busy for {wait} ms: {e}"));
            desk().pass(30_000);
            assert_eq!(out["original"], json!(RIVER), "{tool}, busy for {wait} ms");
            assert_eq!(desk().asked, [(tool.to_string(), RIVER.to_string())], "{tool}, busy for {wait} ms");
            assert_eq!(clipboard(), before, "{tool}, busy for {wait} ms");
        }
        // Replace after copying from a busy program still replaces the highlight and puts the clipboard back.
        let mut p = docs_with(STORY, RIVER);
        p.waits_for_owner = wait;
        new_desk(vec![p]);
        let before = person_copied(&[("13", b"a phone number"), ("HTML Format", b"<b>a phone number</b>")]);
        replace(&look(), "New words.", RIVER).unwrap_or_else(|e| panic!("Replace, busy for {wait} ms: {e}"));
        desk().pass(30_000);
        assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "Replace, busy for {wait} ms");
        assert_eq!(clipboard(), before, "Replace, busy for {wait} ms");
    }
}

/// Everything that reached the person: the answer or the message, and what GSpot told the panel by itself.
fn heard<T: std::fmt::Debug>(out: &T) -> String {
    format!("{out:?} {}", desk().told.join(" ")).to_lowercase()
}
const TOLD: &str = "could not put back what you copied";

#[test]
fn a_clipboard_that_another_program_holds_for_a_while_comes_back() {
    let _t = turn();
    for hold in [300, 3_000, 12_000] {
        let mut p = docs_with(STORY, RIVER);
        p.grabbed_after_copy = hold;
        new_desk(vec![p]);
        let before = person_copied(&[("13", b"a phone number")]);
        let out = start(&look(), "tone", json!({}));
        desk().pass(60_000);
        assert_eq!(clipboard(), before, "held for {hold} ms: {out:?}");
        assert!(!heard(&out).contains(TOLD), "held for {hold} ms: it came back, so there is nothing to tell");
    }
}

#[test]
fn a_clipboard_that_cannot_come_back_is_told_to_the_person() {
    let _t = turn();
    let mut p = docs_with(STORY, RIVER);
    p.grabbed_after_copy = 1_000_000_000;
    new_desk(vec![p]);
    person_copied(&[("13", b"a phone number")]);
    let out = start(&look(), "tone", json!({}));
    assert!(heard(&out).contains(TOLD), "a tool: {}", heard(&out));

    let mut p = docs_with(STORY, RIVER);
    p.grabbed_after_paste = 1_000_000_000;
    new_desk(vec![p]);
    person_copied(&[("13", b"a phone number")]);
    let out = replace(&look(), "New words.", RIVER);
    assert_eq!(text_of(0), STORY.replace(RIVER, "New words."));
    assert!(heard(&out).contains(TOLD), "Replace: {}", heard(&out));
}

// --- The host checks which text an answer was made for ----------------------------------------

/// Two ordinary programs, and in both the same words.
fn two_apps(words: &str) -> Vec<Page> {
    let mut a = notepad();
    a.text = words.into();
    let mut b = a.clone();
    b.window = 3;
    vec![a, b]
}
/// What the panel sends with a tool and with Replace: the box and its words, as it saw them.
fn seen(doc: &str, text: &str, start: usize, end: usize) -> Value {
    json!({"doc": doc, "text": text, "start": start, "end": end})
}
/// The person presses Replace: the command that the panel calls.
fn press_replace(shared: &Shared, made_for: Value, start: usize, end: usize, answer: &str, source: Option<&str>) -> Result<(), String> {
    let made_for: MadeFor = serde_json::from_value(made_for).expect("what the panel sends");
    replace_range(AppHandle, State(shared), start, end, answer.into(), source.map(Into::into), made_for).map(|_| ())
}
/// Positions as the panel counts them: UTF-16 units.
fn at(text: &str, words: &str) -> (usize, usize) {
    let start = text[..text.find(words).unwrap()].encode_utf16().count();
    (start, start + words.encode_utf16().count())
}

#[test]
fn replace_writes_the_answer_into_the_box_that_it_was_made_for() {
    let _t = turn();
    let text = "\u{1f600} We met the new supplier on Monday.";
    for words in [text, "the new supplier", "Monday."] {
        let (a, b) = at(text, words);
        new_desk(two_apps(text));
        press_replace(&look(), seen("box0", words, a, b), a, b, "NEW", None).unwrap_or_else(|e| panic!("{words:?}: {e}"));
        assert_eq!(text_of(0), text.replace(words, "NEW"), "{words:?}");
        assert_eq!(text_of(1), text, "{words:?}");
    }
}

#[test]
fn an_answer_for_one_app_never_goes_to_another_app_with_the_same_words() {
    let _t = turn();
    for words in [NOTE, "the new supplier"] {
        let (a, b) = at(NOTE, words);
        new_desk(two_apps(NOTE));
        desk().front = 1;
        let said = press_replace(&look(), seen("box0", words, a, b), a, b, "NEW", None).expect_err("that is another program");
        assert!(said.contains("other text"), "{said:?}");
        assert_eq!((text_of(0), text_of(1)), (NOTE.to_string(), NOTE.to_string()), "{words:?}");
    }
}

#[test]
fn replace_changes_nothing_when_the_words_are_not_there_any_more() {
    let _t = turn();
    let (a, b) = at(NOTE, "the new supplier");
    for now in ["We met the old supplier on Monday.", "So, we met the new supplier on Monday.", "We met.", ""] {
        let mut p = notepad();
        p.text = now.into();
        new_desk(vec![p]);
        assert!(press_replace(&look(), seen("box0", "the new supplier", a, b), a, b, "NEW", None).is_err(), "{now:?}");
        assert_eq!(text_of(0), now);
    }
    // No box is connected at all.
    new_desk(vec![notepad()]);
    let shared = look();
    shared.lock().unwrap().doc = None;
    assert!(press_replace(&shared, seen("box0", "the new supplier", a, b), a, b, "NEW", None).is_err());
    assert_eq!(text_of(0), NOTE);
}

#[test]
fn an_answer_for_an_ordinary_box_never_goes_over_the_highlight_in_google_docs() {
    let _t = turn();
    let n = NOTE.len();
    // Also when the panel names the Google Docs box itself, which reads as empty.
    for (made_for, start, end) in [(seen("box1", NOTE, 0, n), 0, n), (seen("box0", NOTE, 0, n), 0, n), (seen("box0", "", 0, 0), 0, 0)] {
        new_desk(vec![docs_with(STORY, RIVER), notepad()]);
        let before = person_copied(&[("13", b"a phone number")]);
        assert!(press_replace(&look(), made_for.clone(), start, end, "NEW", None).is_err(), "{made_for}");
        later();
        assert_eq!(text_of(0), STORY, "{made_for}");
        assert_eq!(desk().keys, [], "{made_for}");
        assert_eq!(clipboard(), before, "{made_for}");
    }
    // And the answer for Google Docs never goes into the ordinary box.
    new_desk(vec![docs_with(STORY, NOTE_IN_STORY), notepad()]);
    desk().front = 1;
    assert!(press_replace(&look(), seen("box0", "", 0, 0), 0, 0, "NEW", Some(NOTE_IN_STORY)).is_err());
    later();
    assert_eq!((text_of(0), text_of(1)), (STORY.to_string(), NOTE.to_string()));
}
const NOTE_IN_STORY: &str = "Chapter two.";

#[test]
fn a_tool_runs_only_on_the_box_and_the_words_that_the_panel_saw() {
    let _t = turn();
    // The panel names the text for the tools whose answer can be written back with Replace.
    for (tool, args) in eight().into_iter().take(3) {
        let with = |doc: &str, text: &str| {
            let mut a = args.clone();
            a["made_for"] = seen(doc, text, 0, text.len());
            a
        };
        new_desk(two_apps(NOTE));
        start(&look(), tool, with("box0", NOTE)).unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert_eq!(desk().asked, [(tool.to_string(), NOTE.to_string())]);

        for (what, front, made_for) in [("another app with the same words", 1, with("box0", NOTE)), ("other words in the same box", 0, with("box0", "We met."))] {
            new_desk(two_apps(NOTE));
            desk().front = front;
            let said = start(&look(), tool, made_for).expect_err(what);
            assert!(!said.trim().is_empty());
            assert_eq!(desk().asked, [], "{tool}, {what}: nothing is sent, and it costs nothing");
        }
    }
    // When words are selected in an ordinary box, the tool checks made_for against the selection.
    let selected = "the new supplier";
    let (a, b) = at(NOTE, selected);
    for (tool, args) in [("paraphrase", json!({"style": "Simple"})), ("humanize", json!({"voice_name": "The Naturalist", "voice_description": "plain"})), ("translate", json!({"target": "Spanish"}))] {
        new_desk(two_apps(NOTE));
        let shared = look();
        {
            let mut st = shared.lock().unwrap();
            let d = st.doc.as_mut().unwrap();
            (d.sel_start, d.sel_end, d.selected_text) = (a, b, selected.into());
        }
        let mut ok_args = args.clone();
        ok_args["made_for"] = seen("box0", selected, a, b);
        start(&shared, tool, ok_args).unwrap_or_else(|e| panic!("{tool} selection match: {e}"));
        assert_eq!(desk().asked, [(tool.to_string(), selected.to_string())]);

        new_desk(two_apps(NOTE));
        let shared = look();
        {
            let mut st = shared.lock().unwrap();
            let d = st.doc.as_mut().unwrap();
            (d.sel_start, d.sel_end, d.selected_text) = (a, b, "Monday.".into());
        }
        let mut bad_args = args.clone();
        bad_args["made_for"] = seen("box0", selected, a, b);
        let said = start(&shared, tool, bad_args).expect_err("selection changed");
        assert!(!said.trim().is_empty());
        assert_eq!(desk().asked, [], "{tool} selection changed: nothing is sent");
    }
}

// --- What a person must experience after the nine Google Docs faults ---------------------------

/// The HTML that Google Docs puts on the clipboard: Windows' header, the mark around the highlight,
/// and Docs' own wrapper, which is a `<b>` of normal weight.
fn docs_html(inside: &str) -> String {
    format!("Version:0.9\r\nStartHTML:0000000105\r\n<html>\r\n<body>\r\n<!--StartFragment--><meta charset='utf-8'><b style=\"font-weight:normal;\" id=\"docs-internal-guid-1a2b3c\">{inside}</b><!--EndFragment-->\r\n</body>\r\n</html>")
}
const PLAIN: &str = "font-size:11pt;color:#000000;background-color:transparent;font-weight:400;font-style:normal;text-decoration:none;vertical-align:baseline;";
fn span(style: &str, words: &str) -> String {
    format!("<span style=\"{style}\">{words}</span>")
}
fn para(words: &str) -> String {
    format!("<p dir=\"ltr\" style=\"line-height:1.38;margin-top:0pt;\">{}</p>", span(PLAIN, words))
}
fn table(cells: &[&str]) -> String {
    let cells: String = cells.iter().map(|c| format!("<td style=\"border-left:solid #000000 1pt;\">{c}</td>")).collect();
    format!("<div dir=\"ltr\"><table style=\"border:none;\"><colgroup><col width=\"300\"/></colgroup><tbody><tr>{cells}</tr></tbody></table></div>")
}
/// A Google Docs document with `highlight` in it, whose copy carries `markup`.
fn formatted(text: &str, highlight: &str, markup: &str) -> Page {
    let mut p = docs_with(text, highlight);
    p.html = Some(docs_html(markup));
    p
}
fn pastes() -> usize {
    desk().keys.iter().filter(|k| k.0 == 'V').count()
}

#[test]
fn the_typing_box_of_google_docs_is_never_the_document() {
    let _t = turn();
    // What the hidden box answers: its label, what was copied last, a placeholder, nothing.
    for answer in ["Document content", "a phone number that was copied last", "\u{200B}", "", STORY] {
        new_desk(vec![docs(STORY)]);
        assert_eq!(Watcher::new().reads(0, answer), Some(String::new()), "the box answered {answer:?}");
        assert_eq!(desk().keys, [], "looking at a box presses nothing");
    }
    // Notepad, an ordinary box in the page of a document (Find, a comment), Google Sheets and a page that
    // only names Docs are read as they are.
    for above in [vec!["", ""], vec!["", "", "https://docs.google.com/document/d/1/edit?tab=t.0"], vec!["https://docs.google.com/spreadsheets/d/1/edit"], vec!["https://example.com/?q=https://docs.google.com/document/d/1"]] {
        new_desk(vec![page(2, Kind::Plain, &above, NOTE)]);
        assert_eq!(Watcher::new().reads(0, "Document content"), Some("Document content".into()), "{above:?}");
        assert_eq!(Watcher::new().reads(0, NOTE), Some(NOTE.into()), "{above:?}");
    }
}

#[test]
fn a_table_or_a_picture_is_refused_before_anything_is_changed_and_says_why() {
    let _t = turn();
    let cell = para(RIVER);
    let image = "<span><img src=\"https://lh7.googleusercontent.com/x\" width=\"200\" height=\"100\"/></span>";
    for (what, markup, word) in [
        ("two cells", table(&[&cell, &para("two")]), "table"),
        ("a whole table of four cells", table(&["a", "b", "c", "d"]), "table"),
        ("a paragraph, then a cell", format!("{}{}", para("Before."), table(&[&cell])), "table"),
        ("a cell, then a paragraph", format!("{}{}", table(&[&cell]), para("After.")), "table"),
        ("a word, then a cell", format!("{}{}", span(PLAIN, "Before"), table(&[&cell])), "table"),
        ("a cell, then a word", format!("{}{}", table(&[&cell]), span(PLAIN, "after")), "table"),
        ("a picture between words", format!("{}{image}{}", span(PLAIN, "The "), span(PLAIN, "river")), "picture"),
        ("a picture inside one cell", table(&[&format!("{cell}{image}")]), "picture"),
    ] {
        for (tool, args) in eight() {
            new_desk(vec![formatted(STORY, RIVER, &markup)]);
            let before = person_copied(&[("13", b"a phone number")]);
            let shared = look();
            let out = start(&shared, tool, args).unwrap_or_else(|e| panic!("{tool}, {what}: {e}"));
            // Said before the person presses Replace.
            let note = out["replace_note"].as_str().unwrap_or_default().to_string();
            assert!(note.starts_with("Replace would") && note.contains(word) && note.contains("Copy"), "{tool}, {what}: {note:?}");
            let said = replace(&shared, "New words.", out["original"].as_str().unwrap()).expect_err(what);
            later();
            assert_eq!(said, note, "{tool}, {what}");
            assert_eq!(pastes(), 0, "{tool}, {what}: nothing is pasted");
            assert_eq!(text_of(0), STORY, "{tool}, {what}");
            assert_eq!(clipboard(), before, "{tool}, {what}");
        }
    }
}

#[test]
fn words_inside_one_table_cell_are_replaced_and_nothing_else() {
    let _t = turn();
    // Docs adds line breaks to the plain text of a copy from a cell that the highlight does not have.
    for adds in [("", ""), ("", "\n"), ("\n", ""), ("\n", "\n\n")] {
        for markup in [table(&[&para(RIVER)]), format!("<meta/>\n{}\n<br />", table(&[&para(RIVER)]))] {
            let mut p = formatted(STORY, RIVER, &markup);
            p.copy_adds = adds;
            new_desk(vec![p]);
            let shared = look();
            let out = start(&shared, "paraphrase", json!({})).unwrap();
            replace(&shared, "\nNew words.\n", out["original"].as_str().unwrap()).unwrap_or_else(|e| panic!("{adds:?}: {e}"));
            later();
            assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "{adds:?}");
        }
    }
}

/// GD1 and GD2: a highlight that starts or ends with line breaks is replaced, and every one of those
/// breaks stays. (It used to be allowed to refuse these; now the only refusal is for a copy whose plain
/// text starts with a break that its HTML does not have.)
#[test]
fn line_breaks_at_the_edges_of_a_highlight_are_never_swallowed() {
    let _t = turn();
    let text = "Title\n\nFirst line of words.\nSecond line.\n\nEnd";
    for highlight in ["\nFirst line of words.", "First line of words.\n", "\n\nFirst line of words.\nSecond line.\n\n", "\nSecond line.\n", "First line of words.\nSecond line.\n", "First line of words.\nSecond line.", "of words"] {
        new_desk(vec![docs_with(text, highlight)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        assert_eq!(out["replace_blocked"], json!(false), "{highlight:?}: {}", out["replace_note"]);
        replace(&shared, "  New words.\n", out["original"].as_str().unwrap()).unwrap_or_else(|e| panic!("{highlight:?}: {e}"));
        later();
        assert_eq!(text_of(0), text.replacen(highlight.trim(), "New words.", 1), "{highlight:?}");
        assert_eq!(clipboard(), before, "{highlight:?}");
    }
    // The HTML of the copy has no break where its plain text starts with one: nothing is pasted.
    new_desk(vec![formatted(text, "\nFirst line of words.", &para("First line of words."))]);
    let before = person_copied(&[("13", b"a phone number")]);
    let shared = look();
    let out = start(&shared, "humanize", json!({})).unwrap();
    let why = out["replace_note"].as_str().unwrap().to_string();
    assert_eq!(out["replace_blocked"], json!(true));
    assert!(why.contains("line breaks") && why.contains("Copy"), "{why}");
    assert_eq!(replace(&shared, "New words.", out["original"].as_str().unwrap()), Err(why));
    later();
    assert_eq!((text_of(0).as_str(), pastes()), (text, 0));
    assert_eq!(clipboard(), before);
}

#[test]
fn line_breaks_that_the_copy_adds_are_never_pasted_into_the_document() {
    let _t = turn();
    // Google Docs can put a line break into the plain text of a copy that the highlight does not have.
    for (highlight, adds) in [("was high", ("\n", "")), ("was high", ("\n\n", "\n")), ("The river was high that spring.\nNobody slept well.", ("", "\n"))] {
        let markup: String = highlight.split('\n').map(para).collect();
        let mut p = formatted(STORY, highlight, &markup);
        p.copy_adds = adds;
        new_desk(vec![p]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, "New words.", out["original"].as_str().unwrap());
        later();
        match said {
            Ok(()) => assert_eq!(text_of(0), STORY.replacen(highlight, "New words.", 1), "{highlight:?} {adds:?}"),
            Err(why) => {
                assert!(why.contains("line breaks"), "{why}");
                assert_eq!((text_of(0).as_str(), pastes()), (STORY, 0), "{highlight:?} {adds:?}");
            }
        }
    }
}

#[test]
fn empty_lines_are_not_added_and_the_persons_own_stay() {
    let _t = turn();
    for (highlight, answer, becomes) in [
        ("The river was high that spring.\nNobody slept well.", "One.\n\n\nTwo.\r\n\r\nThree.", "One.\nTwo.\nThree."),
        ("Nobody slept well. \n\nChapter two.", "One.\n\nTwo.", "One.\n\nTwo."),
    ] {
        let at = STORY.find(highlight).unwrap();
        new_desk(vec![docs_with(STORY, highlight)]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        replace(&shared, answer, out["original"].as_str().unwrap()).unwrap();
        later();
        assert_eq!(text_of(0), format!("{}{becomes}{}", &STORY[..at], &STORY[at + highlight.len()..]));
    }
}

#[test]
fn an_answer_that_is_the_highlight_again_changes_nothing_and_says_so() {
    let _t = turn();
    for answer in [RIVER.to_string(), format!("\n{RIVER}  \n"), RIVER.to_string() + "\r\n"] {
        new_desk(vec![docs_with(STORY, RIVER)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        let said = replace(&shared, &answer, out["original"].as_str().unwrap()).expect_err("nothing to do");
        later();
        assert!(said.contains("nothing to replace"), "{said}");
        assert_eq!((text_of(0).as_str(), pastes()), (STORY, 0));
        assert_eq!(clipboard(), before);
    }
}

/// What the three tools with a Replace button tell the panel about Replace.
fn note_for(markup: &str) -> Value {
    let notes: Vec<Value> = eight().into_iter().take(3).map(|(tool, args)| {
        new_desk(vec![formatted(STORY, RIVER, markup)]);
        start(&look(), tool, args).unwrap()["replace_note"].clone()
    }).collect();
    assert!(notes.iter().all(|n| n == &notes[0]), "{notes:?}");
    notes[0].clone()
}
fn says_lost(note: &Value) -> bool {
    note.as_str().is_some_and(|n| n.contains("formatting") && n.contains("lost"))
}

#[test]
fn formatting_in_the_highlight_is_announced_before_replace() {
    let _t = turn();
    let styled = |style: &str| format!("{}{}", span(PLAIN, "The "), span(&format!("{PLAIN}{style}"), "river"));
    for (what, markup) in [
        ("bold", styled("font-weight:700;")),
        ("bold with a space", styled("font-weight: bold;")),
        ("heavier bold", styled("font-weight:900;")),
        ("italic", styled("font-style:italic;")),
        ("underline", styled("text-decoration:underline;")),
        ("struck out", styled("text-decoration:line-through;")),
        ("a link", "<a href=\"https://example.com\">river</a>".to_string()),
        ("a b tag", "The <B>river</B>".to_string()),
        ("a strong tag", "<strong>river</strong>".to_string()),
        ("an i tag", "<i>river</i>".to_string()),
        ("an em tag", "<em>river</em>".to_string()),
        ("a u tag", "<u>river</u>".to_string()),
    ] {
        let note = note_for(&markup);
        assert!(says_lost(&note), "{what}: {note:?}");
        // The warning does not stop Replace.
        new_desk(vec![formatted(STORY, RIVER, &markup)]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        replace(&shared, "New words.", out["original"].as_str().unwrap()).unwrap_or_else(|e| panic!("{what}: {e}"));
        later();
        assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "{what}");
    }
    for (what, markup) in [("plain Docs words", para(RIVER)), ("two plain paragraphs", format!("{}<br />{}", para("One."), para("Two.")))] {
        assert_eq!(note_for(&markup), Value::Null, "{what}");
    }
}

/// GD9: what is lost by Replace is said before it is pressed, and only that. A look that is the same
/// all through stays with the paste (heading, list, color), so it gets no warning; the same looks on a
/// part of the highlight are lost and are announced. (It used to expect a warning for every one.)
#[test]
fn headings_lists_colors_and_raised_text_are_announced_before_replace() {
    let _t = turn();
    let plain = PLAIN.replace("color:#000000;background-color:transparent;", "").replace("vertical-align:baseline;", "");
    let item = |level: u8, words: &str| format!("<li dir=\"ltr\" style=\"list-style-type:disc;\" aria-level=\"{level}\">{}</li>", para(words));
    let head = |n: u8, words: &str| format!("<h{n} dir=\"ltr\">{}</h{n}>", span(PLAIN, words));
    let looks = ["color:#ff0000;", "background-color:#ffff00;", "vertical-align:super;", "font-weight:700;", "font-family:Georgia;", "font-size:18pt;"];
    let mut uniform = vec![
        ("a heading".to_string(), head(1, RIVER)),
        ("a bulleted list".to_string(), format!("<ul>{}{}</ul>", item(1, "The river"), item(1, "was high"))),
        ("a numbered list".to_string(), format!("<ol>{}</ol>", item(1, RIVER))),
    ];
    let mut mixed = vec![
        ("a heading and a paragraph".to_string(), head(1, "The river") + &para("was high")),
        ("two heading levels".to_string(), head(1, "The river") + &head(2, "was high")),
        ("a paragraph and a list item".to_string(), para("The river") + &format!("<ul>{}</ul>", item(1, "was high"))),
        ("two list levels".to_string(), format!("<ul>{}<ul>{}</ul></ul>", item(1, "The river"), item(2, "was high"))),
    ];
    for look in looks {
        let style = format!("{plain}{look}");
        uniform.push((format!("all {look}"), span(&style, "The ") + &span(&style, "river")));
        mixed.push((format!("part {look}"), span(&plain, "The ") + &span(&style, "river")));
    }
    let silent: Vec<&String> = mixed.iter().filter(|(_, markup)| !says_lost(&note_for(markup))).map(|(what, _)| what).collect();
    assert_eq!(silent, Vec::<&String>::new(), "Replace says nothing about these, and loses them");
    let loud: Vec<&String> = uniform.iter().filter(|(_, markup)| !note_for(markup).is_null()).map(|(what, _)| what).collect();
    assert_eq!(loud, Vec::<&String>::new(), "a look that is the same all through stays, so there is nothing to warn of");
    // The warning never stops Replace.
    for (what, markup) in mixed.iter().chain(&uniform) {
        new_desk(vec![formatted(STORY, RIVER, markup)]);
        let shared = look();
        let out = start(&shared, "paraphrase", json!({})).unwrap();
        assert_eq!(out["replace_blocked"], json!(false), "{what}");
        replace(&shared, "New words.", out["original"].as_str().unwrap()).unwrap_or_else(|e| panic!("{what}: {e}"));
        later();
        assert_eq!(text_of(0), STORY.replace(RIVER, "New words."), "{what}");
    }
}

#[test]
fn an_ordinary_box_gets_no_word_about_replace() {
    let _t = turn();
    for (tool, args) in eight() {
        new_desk(vec![notepad()]);
        let out = start(&look(), tool, args).unwrap();
        assert_eq!(out.get("replace_note"), None, "{tool}");
    }
}

/// 12,000 characters as they are highlighted, a line break being one of them.
fn lines() -> String {
    format!("{}\n", "a".repeat(99)).repeat(120).trim_end().to_string() + "a"
}

#[test]
fn twelve_thousand_characters_can_also_be_replaced() {
    let _t = turn();
    let fits = "\u{1f600}\u{e9}".repeat(6_000);
    new_desk(vec![docs_with(&fits, &fits)]);
    let shared = look();
    let out = start(&shared, "paraphrase", json!({})).unwrap();
    replace(&shared, "New words.", out["original"].as_str().unwrap()).unwrap();
    later();
    assert_eq!(text_of(0), "New words.");
}

// Was a fault, fixed on 2026-12-23: on the Windows clipboard a line break is two characters, and both
// are counted, so a highlight of 12,000 characters with paragraphs is refused.
#[test]
fn twelve_thousand_characters_with_line_breaks_work() {
    let _t = turn();
    let fits = lines();
    assert_eq!(fits.chars().count(), 12_000);
    new_desk(vec![docs_with(&fits, &fits)]);
    start(&look(), "paraphrase", json!({})).unwrap();
}

// --- The panel's side ----------------------------------------------------------------------------

fn settings(dock: &str, rail: &str, provider: &str) -> Settings {
    let mut s = Settings { dock_side: dock.into(), rail_side: rail.into(), target_language: "Spanish".into(), ..Default::default() };
    s.llm.provider = provider.into();
    s
}

#[test]
fn the_panel_moves_only_when_the_side_changes() {
    let _t = turn();
    new_desk(vec![docs(STORY)]);
    let shared: Shared = Arc::new(Mutex::new(HostState { settings: settings("left", "right", "publik"), ..Default::default() }));
    let save = |s: Settings| {
        set_settings(AppHandle, State(&shared), s).unwrap();
        std::mem::take(&mut desk().docked)
    };
    let none: [&str; 0] = [];
    assert_eq!(save(settings("left", "right", "publik")), none, "the same settings again");
    assert_eq!(save(settings("left", "left", "publik")), none, "the icon rail");
    assert_eq!(save(settings("left", "left", "ollama")), none, "the model");
    assert_eq!(save(Settings { target_language: "French".into(), ..settings("left", "left", "ollama") }), none, "the language");
    assert_eq!(save(settings("right", "left", "ollama")), ["right"]);
    assert_eq!(save(settings("right", "right", "ollama")), none);
    assert_eq!(save(settings("left", "right", "ollama")), ["left"]);
    assert_eq!(shared.lock().unwrap().settings.dock_side, "left");
}

// --- The six faults found in a real document on 2026-12-24 ----------------------------------------

/// The person asks a tool with a Replace button, reads the answer in the panel and presses Replace.
/// Returns what the panel showed, the warning, and what Replace reported.
fn ask_and_replace(tool: &str, model: &str) -> (String, Value, Result<(), String>) {
    desk().model_says = Some(model.into());
    let shared = look();
    let (args, field) = match tool {
        "paraphrase" => (json!({"style": "Simple"}), "rewritten"),
        "humanize" => (json!({"voice_name": "The Naturalist", "voice_description": "plain"}), "rewritten"),
        _ => (json!({"target": "Spanish"}), "translation"),
    };
    let out = start(&shared, tool, args).unwrap_or_else(|e| panic!("{tool}: {e}"));
    let shown = out[field].as_str().unwrap().to_string();
    let said = replace(&shared, &shown, out["original"].as_str().unwrap());
    later();
    (shown, out["replace_note"].clone(), said)
}
const REWRITERS: [&str; 3] = ["paraphrase", "humanize", "translate"];

/// GD1: an address written with Shift+Enter, in one paragraph, stays in one paragraph when the model
/// gives it back on fewer or more lines.
#[test]
fn an_address_of_shift_enter_lines_stays_one_paragraph_with_more_or_fewer_lines() {
    let _t = turn();
    let text = "Send it to:\nAnn Lee\u{b}12 Mill Road\u{b}Old Town\nThank you.\n";
    for tool in REWRITERS {
        // A triple click takes the break at the end too; a drag does not.
        for highlight in ["Ann Lee\u{b}12 Mill Road\u{b}Old Town\n", "Ann Lee\u{b}12 Mill Road\u{b}Old Town"] {
            for (model, lines) in [("Ann Lee, 12 Mill Road\nOld Town", "Ann Lee, 12 Mill Road\u{b}Old Town"), ("Ann\nLee\n12 Mill Road\nOld Town", "Ann\u{b}Lee\u{b}12 Mill Road\u{b}Old Town")] {
                new_desk(vec![docs_with(text, highlight)]);
                let (shown, _, said) = ask_and_replace(tool, model);
                assert_eq!(said, Ok(()), "{tool}");
                assert_eq!(shown, model, "{tool}");
                assert_eq!(text_of(0), format!("Send it to:\n{lines}\nThank you.\n"), "{tool} {highlight:?}");
            }
        }
    }
}

/// With a paragraph break among the highlight's lines, the answer's own breaks are pasted.
#[test]
fn a_highlight_with_paragraphs_and_shift_enter_gets_the_breaks_of_the_answer() {
    let _t = turn();
    let text = "Before.\nOne\u{b}Two\nThree\nAfter.\n";
    new_desk(vec![docs_with(text, "One\u{b}Two\nThree")]);
    let (_, _, said) = ask_and_replace("paraphrase", "First\nSecond");
    assert_eq!(said, Ok(()));
    assert_eq!(text_of(0), "Before.\nFirst\nSecond\nAfter.\n");
}

/// GD1: the panel shows the empty lines that the document will get, and no others.
#[test]
fn what_the_person_reads_in_the_panel_is_what_stands_in_the_document() {
    let _t = turn();
    let text = "Title\nFirst line of words.\nSecond line of words.\nThe end.\n";
    let highlight = "First line of words.\nSecond line of words.";
    for tool in REWRITERS {
        new_desk(vec![docs_with(text, highlight)]);
        let (shown, _, said) = ask_and_replace(tool, "\n\nOne line.\n\n\nTwo lines.\r\n\r\n");
        assert_eq!(said, Ok(()), "{tool}");
        assert_eq!(shown, "One line.\nTwo lines.", "{tool}");
        assert_eq!(text_of(0), "Title\nOne line.\nTwo lines.\nThe end.\n", "{tool}");

        // The model only put an empty line between the same words: nothing would change.
        new_desk(vec![docs_with(text, highlight)]);
        let before = person_copied(&[("13", b"a phone number")]);
        let (shown, _, said) = ask_and_replace(tool, "First line of words.\n\nSecond line of words.");
        assert_eq!(shown, highlight, "{tool}: the panel shows no empty line that will not come");
        let said = said.expect_err("there is nothing to replace");
        assert!(said.contains("same") && said.contains("nothing to replace"), "{said}");
        assert_eq!((text_of(0).as_str(), pastes()), (text, 0), "{tool}");
        assert_eq!(clipboard(), before, "{tool}");
    }
}

/// The empty line that the person has between two paragraphs is shown, and stays.
#[test]
fn the_persons_own_empty_line_is_shown_and_stays() {
    let _t = turn();
    new_desk(vec![docs_with(STORY, "Nobody slept well. \n\nChapter two.")]);
    let (shown, _, said) = ask_and_replace("paraphrase", "All lay awake.\n\nPart two.");
    assert_eq!(said, Ok(()));
    assert_eq!(shown, "All lay awake.\n\nPart two.");
    assert_eq!(text_of(0), STORY.replacen("Nobody slept well. \n\nChapter two.", "All lay awake.\n\nPart two.", 1));
}

/// GD1a: what the page is handed for several lines has no line end or space between its tags, where
/// Google Docs would take one for a space of the document.
#[test]
fn several_lines_reach_the_page_with_nothing_between_the_tags() {
    let _t = turn();
    new_desk(vec![docs_with(STORY, "  The river was high that spring.\nNobody slept well. ")]);
    let (_, _, said) = ask_and_replace("humanize", "The water rose.\nAll lay awake.");
    assert_eq!(said, Ok(()));
    let pasted = desk().pasted.clone();
    let html = pasted[0].iter().find(|(f, _)| f == "HTML Format").map(|(_, b)| String::from_utf8(b.clone()).unwrap()).unwrap();
    let page = &html[html.find("<html>").unwrap()..];
    assert_eq!(page, "<html><body><!--StartFragment--><span style=\"white-space:pre-wrap\">&#160;&#160;The&#160;water&#160;rose.</span><br><span style=\"white-space:pre-wrap\">All&#160;lay&#160;awake.&#160;</span><!--EndFragment--></body></html>");
    assert_eq!(text_of(0), STORY.replacen("  The river was high that spring.\nNobody slept well. ", "  The water rose.\nAll lay awake. ", 1));
}

/// GD9: a heading highlighted together with the paragraph under it becomes normal text, and the panel
/// says so before Replace.
#[test]
fn a_heading_with_the_paragraph_under_it_is_announced_as_becoming_normal_text() {
    let _t = turn();
    let text = "Spring\nThe river was high.\nSummer\n";
    for tool in REWRITERS {
        let mut p = docs_with(text, "Spring\nThe river was high.");
        p.blocks = vec![gspot_google_docs_tests::world::Block::Heading(2), Default::default(), gspot_google_docs_tests::world::Block::Heading(2)];
        new_desk(vec![p]);
        let (_, note, said) = ask_and_replace(tool, "Autumn\nThe river was low.");
        let note = note.as_str().unwrap_or_default();
        assert!(note.contains("heading") && note.contains("normal text"), "{tool}: {note:?}");
        assert_eq!(said, Ok(()), "{tool}: the warning does not stop Replace");
        assert_eq!(text_of(0), "Autumn\nThe river was low.\nSummer\n", "{tool}");
    }
    // The other way round, the text is not turned into normal text by this rule.
    let mut p = docs_with(text, "The river was high.\nSummer");
    p.blocks = vec![gspot_google_docs_tests::world::Block::Heading(2), Default::default(), gspot_google_docs_tests::world::Block::Heading(2)];
    new_desk(vec![p]);
    let (_, note, _) = ask_and_replace("paraphrase", "Water.\nAutumn");
    let note = note.as_str().unwrap_or_default();
    assert!(!note.is_empty() && !note.contains("normal text"), "{note:?}");
}

/// The list items of a Google Docs copy, with the space above the first and below the last.
fn docs_list(items: &[&str]) -> String {
    let last = items.len() - 1;
    let li: String = items.iter().enumerate().map(|(i, words)| {
        let (top, bottom) = (if i == 0 { 12 } else { 0 }, if i == last { 12 } else { 0 });
        format!("<li dir=\"ltr\" style=\"list-style-type:disc;\" aria-level=\"1\"><p dir=\"ltr\" style=\"line-height:1.38;margin-top:{top}pt;margin-bottom:{bottom}pt;\" role=\"presentation\">{}</p></li>", span(PLAIN, words))
    }).collect();
    format!("<ul style=\"margin-top:0;margin-bottom:0;\">{li}</ul>")
}

/// GD9: a plain list is one look, so there is nothing to warn of.
#[test]
fn a_plain_list_gets_no_warning_although_the_first_and_last_item_have_space_around() {
    let _t = turn();
    let text = "Buy:\nmilk\neggs\nbread\nToday.\n";
    for items in [&["milk", "eggs"][..], &["milk", "eggs", "bread"][..]] {
        let highlight = items.join("\n");
        for tool in REWRITERS {
            new_desk(vec![formatted(text, &highlight, &docs_list(items))]);
            let answer = vec!["oats"; items.len()].join("\n");
            let (_, note, said) = ask_and_replace(tool, &answer);
            assert_eq!(note, Value::Null, "{tool} {items:?}");
            assert_eq!(said, Ok(()));
            assert_eq!(text_of(0), text.replacen(&highlight, &answer, 1));
        }
    }
}

/// A4: a person whose clipboard was cleared (by a password manager, or .NET's Clipboard.Clear()) can
/// still press Replace, and the clipboard is empty afterwards.
#[test]
fn replace_works_with_a_cleared_clipboard_and_leaves_it_empty() {
    let _t = turn();
    let notes: [&[(&str, &[u8])]; 4] = [&[], &[("DataObject", b"\x10\x03")], &[("Ole Private Data", b"notes")], &[("DataObject", b"\x10\x03"), ("Ole Private Data", b"notes")]];
    for left in notes {
        for tool in REWRITERS {
            new_desk(vec![docs_with(STORY, RIVER)]);
            person_copied(left);
            let (_, _, said) = ask_and_replace(tool, "The water rose.");
            assert_eq!(said, Ok(()), "{tool} {left:?}");
            assert_eq!(text_of(0), STORY.replace(RIVER, "The water rose."));
            assert!(clipboard().iter().all(|(n, _)| n == "DataObject" || n == "Ole Private Data"), "{tool} {left:?}: {:?}", clipboard());
        }
    }
}

// --- Spaces at the ends of a model's lines (GD1), and headings (GD9) --------------------------

/// The person highlights `highlight` of `text`, whose paragraphs are `blocks`.
fn marked(text: &str, blocks: &[Block], highlight: &str) -> Page {
    let mut p = docs_with(text, highlight);
    p.blocks = blocks.to_vec();
    p
}

/// GD1: (what, document, highlight, the model's answer, what stands in the highlight's place).
fn line_end_cases() -> Vec<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    const THREE: &str = "Top.\nred one\nred two\nred three\nEnd.\n";
    const ADDRESS: &str = "To:\nAnn Lee\u{b}12 Mill Road\u{b}Old Town\nThanks.\n";
    const GAP: &str = "Top.\nred one\n\nred two\nEnd.\n";
    const ENDS: &str = "Top.\nred one  \nred two \nEnd.\n";
    const TABS: &str = "Top.\nred one\t\nred two \t\nEnd.\n";
    const SOFT_TABS: &str = "Top.\nred one\t\u{b}red two\t\nEnd.\n";
    const HARD: &str = "Top.\nred one\u{a0}\nred two\nEnd.\n";
    const HARD_LINE: &str = "Top.\nred one\n\u{a0}\nred two\nEnd.\n";
    const HARD_SOFT: &str = "Top.\nred one\u{b}\u{a0}\u{b}red two\nEnd.\n";
    let three = "red one\nred two\nred three";
    let address = "Ann Lee\u{b}12 Mill Road\u{b}Old Town";
    vec![
        ("paragraphs, as many", THREE, three, "Uno. \nDos.  \r\nTres.\t ", "Uno.\nDos.\nTres."),
        ("paragraphs, fewer", THREE, three, "Uno dos. \r\nTres. \t\nFin. ", "Uno dos.\nTres.\nFin."),
        ("paragraphs, two", THREE, three, "Uno dos. \nTres. ", "Uno dos.\nTres."),
        ("paragraphs, more", THREE, three, "A. \nB.\t\nC. \r\nD. ", "A.\nB.\nC.\nD."),
        ("a blank line of spaces from the model, as many", THREE, three, "Uno. \n   \nDos. \n\t\nTres. ", "Uno.\nDos.\nTres."),
        ("a blank line of spaces from the model, fewer", THREE, three, "Uno. \n   \nDos. ", "Uno.\nDos."),
        ("the answer's own indent stays, as many", THREE, three, "Uno \n    Dos \n\tTres ", "Uno\n    Dos\n\tTres"),
        ("the answer's own indent stays, fewer", THREE, three, "Uno \n  Dos ", "Uno\n  Dos"),
        ("only the indent of a line changes, and its end", THREE, three, "red one \n  red two \nred three ", "red one\n  red two\nred three"),
        ("tabs inside a line stay", THREE, three, "a\tb \nc\t\td\t\ne\tf", "a\tb\nc\t\td\ne\tf"),
        ("an address, as many", ADDRESS, address, "Bo Ray \n3 Hill Way\t\nNew Town ", "Bo Ray\u{b}3 Hill Way\u{b}New Town"),
        ("an address, fewer", ADDRESS, address, "Bo Ray, 3 Hill Way \r\nNew Town ", "Bo Ray, 3 Hill Way\u{b}New Town"),
        ("an address, more", ADDRESS, address, "Bo \nRay \n3 Hill Way \nNew Town ", "Bo\u{b}Ray\u{b}3 Hill Way\u{b}New Town"),
        ("the person's empty line, a line more", GAP, "red one\n\nred two", "Uno. \n \t \nDos. \nTres. ", "Uno.\n\nDos.\nTres."),
        ("the person's own spaces at the ends, new words", ENDS, "red one  \nred two ", "Uno \nDos  ", "Uno\nDos "),
        ("the person's own spaces at the ends, one line more", ENDS, "red one  \nred two ", "Uno \nDos  \nTres\t", "Uno\nDos\nTres "),
        ("one line that ends in the person's space", ENDS, "red two ", "Dos.  \t", "Dos. "),
        ("the person's tabs at the ends, new words", TABS, "red one\t\nred two \t", "Uno \nDos  ", "Uno\nDos \t"),
        ("the person's tabs at the ends, one line more", TABS, "red one\t\nred two \t", "Uno\t\nDos\t\nTres ", "Uno\nDos\nTres \t"),
        ("one line that ends in the person's tab", TABS, "red two \t", "Dos.  ", "Dos. \t"),
        ("Shift+Enter lines that end in tabs", SOFT_TABS, "red one\t\u{b}red two\t", "Uno\nDos", "Uno\u{b}Dos\t"),
        ("the person's no-break space at an inner line end goes with its line", HARD, "red one\u{a0}\nred two", "red one \nred two\t", "red one\nred two"),
        ("a line of one no-break space that the answer keeps", HARD_LINE, "red one\n\u{a0}\nred two", "Uno \n\u{a0} \t\nDos ", "Uno\n\u{a0}\nDos"),
        ("a line of one no-break space between Shift+Enters", HARD_SOFT, "red one\u{b}\u{a0}\u{b}red two", "Uno\n\u{a0}\nDos\t", "Uno\u{b}\u{a0}\u{b}Dos"),
    ]
}

#[test]
fn the_spaces_a_model_leaves_at_its_line_ends_do_not_reach_the_document() {
    let _t = turn();
    let mut wrong = vec![];
    for listed in [false, true] {
        for (what, text, highlight, model, new) in line_end_cases() {
            let blocks = vec![if listed { Block::Item(1) } else { Block::Para }; text.matches('\n').count()];
            for tool in REWRITERS {
                new_desk(vec![marked(text, &blocks, highlight)]);
                let before = person_copied(&[("13", b"a phone number")]);
                let (shown, _, said) = ask_and_replace(tool, model);
                let expected = text.replacen(highlight, new, 1);
                let expected_shown = new.replace('\u{b}', "\n").trim().to_string();
                if said != Ok(()) || text_of(0) != expected || shown != expected_shown || clipboard() != before {
                    wrong.push(format!("{what}, {tool}, list {listed}: model {model:?}\n  panel    {shown:?} not {expected_shown:?}\n  said {said:?}\n  became   {:?}\n  expected {expected:?}", text_of(0)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} failures:\n{}", wrong.len(), wrong.join("\n"));
}

/// GD1: the lines lose their spaces and tabs, and nothing else: a no-break space is neither.
#[test]
fn a_no_break_space_of_the_answer_stays_also_at_the_end_of_a_line() {
    let _t = turn();
    let text = "Top.\nred one\nred two\nred three\nEnd.\n";
    new_desk(vec![docs_with(text, "red one\nred two\nred three")]);
    let (_, _, said) = ask_and_replace("paraphrase", "5\u{a0}km\u{a0} \nPrix\u{a0}: 3\u{a0}\u{a0}\u{20ac} \nSee\u{a0}\nyou. ");
    assert_eq!(said, Ok(()));
    assert_eq!(text_of(0), "Top.\n5\u{a0}km\u{a0}\nPrix\u{a0}: 3\u{a0}\u{a0}\u{20ac}\nSee\u{a0}\nyou.\nEnd.\n");
}

/// GD1: the last line of the answer is a line like the others: a no-break space that ends it stays.
#[test]
fn a_no_break_space_that_ends_the_answers_last_line_stays() {
    let _t = turn();
    let text = "Top.\nred one\nred two\nEnd.\n";
    let mut wrong = vec![];
    for (what, highlight, model, new) in [
        ("one line", "red one", "Uno\u{a0}", "Uno\u{a0}"),
        ("as many lines", "red one\nred two", "Uno\nDos\u{a0}", "Uno\nDos\u{a0}"),
        ("spaces and a break behind it", "red one\nred two", "Uno\nDos\u{a0} \t\n", "Uno\nDos\u{a0}"),
        ("another number of lines", "red one\nred two", "Uno\u{a0}", "Uno\u{a0}"),
        ("nothing else is new", "red one\nred two", "red one\nred two\u{a0}", "red one\nred two\u{a0}"),
    ] {
        for through_the_panel in [true, false] {
            new_desk(vec![docs_with(text, highlight)]);
            let before = person_copied(&[("13", b"a phone number")]);
            let said = if through_the_panel {
                ask_and_replace("paraphrase", model).2
            } else {
                let shared = look();
                let out = start(&shared, "paraphrase", json!({})).unwrap();
                let said = replace(&shared, model, out["original"].as_str().unwrap());
                later();
                said
            };
            let expected = text.replacen(highlight, new, 1);
            if said != Ok(()) || text_of(0) != expected || clipboard() != before {
                wrong.push(format!("{what}, panel {through_the_panel}: highlight {highlight:?}, model {model:?}: said {said:?}\n  became   {:?}\n  expected {expected:?}", text_of(0)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} failures:\n{}", wrong.len(), wrong.join("\n"));
}

/// GD1: an answer that differs from the highlight only by spaces and tabs at line ends is the same text.
#[test]
fn an_answer_that_only_differs_by_spaces_at_line_ends_is_the_same_text() {
    let _t = turn();
    let mut wrong = vec![];
    for (what, text, highlight, model) in [
        ("paragraphs", "Top.\nred one\nred two\nEnd.\n", "red one\nred two", "red one \nred two\t"),
        ("paragraphs with CR LF and a line of spaces", "Top.\nred one\nred two\nEnd.\n", "red one\nred two", "red one \r\n  \r\nred two "),
        ("an address", "Ann Lee\u{b}12 Mill Road\u{b}Old Town\nBye.\n", "Ann Lee\u{b}12 Mill Road\u{b}Old Town", "Ann Lee \n12 Mill Road  \nOld Town "),
        ("the highlight's lines end in spaces, the model's do not", "Top.\nred one  \nred two \nEnd.\n", "red one  \nred two ", "red one\nred two"),
        ("both end in spaces, not in the same number", "Top.\nred one  \nred two \nEnd.\n", "red one  \nred two ", "red one \nred two   "),
        ("Shift+Enter lines that end in spaces", "red one \u{b}red two\nEnd.\n", "red one \u{b}red two", "red one\nred two "),
        ("an empty line of the person's", "red one\n\nred two\nEnd.\n", "red one\n\nred two", "red one \n\t\nred two "),
        ("a no-break space inside the line", "Top.\n5\u{a0}km\nred two\n", "5\u{a0}km\nred two", "5\u{a0}km \nred two "),
        ("the highlight's lines end in tabs, the model's do not", "Top.\nred one\t\nred two\t\nEnd.\n", "red one\t\nred two\t", "red one\nred two"),
        ("Shift+Enter lines that end in tabs", "red one\t\u{b}red two\nEnd.\n", "red one\t\u{b}red two", "red one \nred two\t"),
        ("a line of one no-break space", "Top.\nred one\n\u{a0}\nred two\n", "red one\n\u{a0}\nred two", "red one \n\u{a0} \nred two\t"),
    ] {
        for listed in [false, true] {
            for tool in REWRITERS {
                let blocks = vec![if listed { Block::Item(1) } else { Block::Para }; text.matches('\n').count()];
                for through_the_panel in [true, false] {
                    new_desk(vec![marked(text, &blocks, highlight)]);
                    let before = person_copied(&[("13", b"a phone number")]);
                    let (shown, said) = if through_the_panel {
                        let (shown, _, said) = ask_and_replace(tool, model);
                        (Some(shown), said)
                    } else {
                        let shared = look();
                        let out = start(&shared, "paraphrase", json!({})).unwrap();
                        let said = replace(&shared, model, out["original"].as_str().unwrap());
                        later();
                        (None, said)
                    };
                    let own = highlight.replace('\u{b}', "\n");
                    let same = said.as_ref().is_err_and(|e| e.contains("same") && e.contains("nothing to replace"));
                    if !same || text_of(0) != text || pastes() != 0 || clipboard() != before || shown.as_ref().is_some_and(|s| s != own.trim()) {
                        wrong.push(format!("{what}, {tool}, list {listed}: model {model:?}: panel {shown:?}, said {said:?}, document {:?}", text_of(0)));
                    }
                }
            }
        }
    }
    // A link in the highlight stays where it is, because nothing is pasted.
    let text = "See the map\nand go.\n";
    let linked = format!("<p dir=\"ltr\"><a href=\"https://example.com\">{}</a></p><p dir=\"ltr\">{}</p>", span(PLAIN, "See the map"), span(PLAIN, "and go."));
    new_desk(vec![formatted(text, "See the map\nand go.", &linked)]);
    let (_, _, said) = ask_and_replace("humanize", "See the map \nand go.\t");
    if !said.as_ref().is_err_and(|e| e.contains("nothing to replace")) || pastes() != 0 {
        wrong.push(format!("a link: {said:?}, {} pastes", pastes()));
    }
    assert!(wrong.is_empty(), "{} failures:\n{}", wrong.len(), wrong.join("\n"));
}

/// The warning for this highlight, the same from each tool with a Replace button.
fn warning(text: &str, blocks: &[Block], highlight: &str, markup: Option<&str>) -> String {
    let notes: Vec<String> = eight().into_iter().take(3).map(|(tool, args)| {
        let mut p = marked(text, blocks, highlight);
        p.html = markup.map(gspot_google_docs_tests::world::docs_clipboard_html);
        new_desk(vec![p]);
        let out = start(&look(), tool, args).unwrap();
        assert_eq!(out["replace_blocked"], json!(false), "{highlight:?}");
        out["replace_note"].as_str().unwrap_or_default().to_string()
    }).collect();
    assert!(notes.iter().all(|n| n == &notes[0]), "{notes:?}");
    notes[0].clone()
}
/// (says that the text above becomes a heading, says that a heading becomes normal text)
fn heading_sentences(note: &str) -> (bool, bool) {
    (note.contains("above") && note.contains("heading"), note.contains("normal text"))
}

/// The case measured in a real document: an ordinary paragraph, an empty line and the heading below.
#[test]
fn a_paragraph_highlighted_through_the_heading_below_it_is_announced_as_becoming_a_heading() {
    let _t = turn();
    use Block::*;
    let text = "Intro words.\n\nSpring\nThe river.\n";
    let blocks = [Para, Para, Heading(2), Para];
    for highlight in ["Intro words.\n\nSpring", "Intro words.\n\nSpring\n", "words.\n\nSpr"] {
        let note = warning(text, &blocks, highlight, None);
        assert_eq!(heading_sentences(&note), (true, false), "{highlight:?}: {note:?}");
    }
    for tool in REWRITERS {
        new_desk(vec![marked(text, &blocks, "Intro words.\n\nSpring")]);
        let (_, note, said) = ask_and_replace(tool, "First words.\n\nAutumn");
        assert_eq!(said, Ok(()), "{tool}: the warning does not stop Replace");
        assert!(heading_sentences(note.as_str().unwrap_or_default()).0, "{tool}: {note}");
        assert_eq!(text_of(0), "First words.\n\nAutumn\nThe river.\n", "{tool}");
        // What the warning speaks of is what Google Docs does.
        let d = desk();
        assert_eq!([0, 1, 2, 3].map(|k| d.pages[0].block(k)), [Heading(2), Heading(2), Heading(2), Para], "{tool}");
    }
}

#[test]
fn a_heading_alone_gets_no_warning() {
    let _t = turn();
    use Block::*;
    let text = "Intro words.\n\nSpring\n\n   \nThe river.\n";
    let blocks = [Para, Para, Heading(1), Para, Para, Para];
    for highlight in ["Spring", "Spr", "Spring\n", "Spring\n\n", "Spring\n\n   \n", "\nSpring", "\n\nSpring\n"] {
        assert_eq!(warning(text, &blocks, highlight, None), "", "{highlight:?}");
    }
    // Several headings of one level look the same, and stay as they are.
    let text = "Spring\n\nSummer\nAutumn\nThe end.\n";
    let blocks = [Heading(2), Para, Heading(2), Heading(2), Para];
    for highlight in ["Spring\n\nSummer", "Summer\nAutumn\n", "Spring\n\nSummer\nAutumn"] {
        assert_eq!(warning(text, &blocks, highlight, None), "", "{highlight:?}");
    }
}

#[test]
fn the_heading_warnings_go_with_what_stands_last() {
    let _t = turn();
    use Block::*;
    let text = "One\nTwo\nThree\n";
    for (blocks, highlight, above, normal) in [
        // Headings of different levels: something is lost, but no text above turns into a heading.
        ([Heading(1), Heading(2), Para], "One\nTwo", false, false),
        ([Heading(3), Heading(1), Heading(2)], "One\nTwo\nThree", false, false),
        // A list item above a heading becomes a heading too.
        ([Item(1), Heading(2), Para], "One\nTwo", true, false),
        ([Item(2), Item(1), Heading(4)], "One\nTwo\nThree", true, false),
        ([Heading(2), Item(1), Para], "One\nTwo", false, false),
        ([Item(1), Para, Para], "One\nTwo", false, false),
        // Several headings.
        ([Heading(1), Para, Heading(2)], "One\nTwo\nThree", true, false),
        ([Para, Heading(2), Heading(2)], "One\nTwo\nThree", true, false),
        ([Heading(2), Heading(2), Para], "One\nTwo\nThree", false, true),
        ([Para, Heading(2), Para], "One\nTwo\nThree", false, true),
    ] {
        let note = warning(text, &blocks, highlight, None);
        assert!(!note.is_empty(), "{blocks:?}: no warning");
        assert_eq!(heading_sentences(&note), (above, normal), "{blocks:?} {highlight:?}: {note:?}");
    }
}

#[test]
fn a_link_in_or_above_a_heading_gets_the_right_warning() {
    let _t = turn();
    let text = "One\nTwo\n";
    let a = |words: &str| format!("<a href=\"https://example.com\">{}</a>", span(PLAIN, words));
    let h = |inside: String| format!("<h2 dir=\"ltr\">{inside}</h2>");
    let p = |inside: String| format!("<p dir=\"ltr\">{inside}</p>");
    for (markup, above, normal) in [
        // A heading that is a link: the link is lost, and nothing else turns into anything.
        (h(a("One")) + "<br />", false, false),
        (h(a("One")) + &h(a("Two")), false, false),
        (p(a("One")) + &h(span(PLAIN, "Two")), true, false),
        (p(span(PLAIN, "One")) + &h(a("Two")), true, false),
        (h(a("One")) + &p(span(PLAIN, "Two")), false, true),
        // Lines that hold only spaces or tabs are no text of their own.
        (p(span(PLAIN, "One")) + &h(span(PLAIN, "Two")) + &p(span(PLAIN, "  \t")), true, false),
        (h(span(PLAIN, "One")) + &p(span(PLAIN, "Two")) + &h(span(PLAIN, "   ")), false, true),
        (p(span(PLAIN, "   ")) + &h(a("Two")), false, false),
    ] {
        let note = warning(text, &[], "One\nTwo", Some(&markup));
        assert!(!note.is_empty(), "{markup}: no warning");
        assert_eq!(heading_sentences(&note), (above, normal), "{markup}: {note:?}");
    }
}
