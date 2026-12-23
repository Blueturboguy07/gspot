//! One person at a pretend Windows computer, with Google Docs, Notepad and other pages open, using
//! GSpot's tools and Replace. Each test looks at what the person can see afterwards: the document,
//! the other boxes, the clipboard and the message.
use gspot_google_docs_tests::{
    commands::{answer_for, replace_range, replace_range_inner, run_feature_inner, AppHandle, HostDoc, HostState, MadeFor, Shared, State},
    raw::TEXT,
    uia::Element,
    world::{desk, new_desk, Kind, Page},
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
    Page { window, kind, above: above.to_vec(), text: text.into(), highlight: (0, 0), password: false, view_only: false, copy_takes: 30, paste_takes: 40, stopped_programs: 0, waits_for_owner: 0, grabbed_after_copy: 0, grabbed_after_paste: 0 }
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

#[test]
fn replace_changes_only_the_highlight_and_keeps_the_spaces_and_line_breaks_around_it() {
    let _t = turn();
    // Any piece of the story, picked with a fixed seed, also one that is there twice or starts and ends in the white space.
    let cuts: Vec<usize> = (0..=STORY.len()).filter(|i| STORY.is_char_boundary(*i)).collect();
    let mut seed: u64 = 20_261_222;
    let mut pick = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    let mut done = 0;
    while done < 150 {
        let (a, b) = (cuts[pick(cuts.len())], cuts[pick(cuts.len())]);
        let (a, b) = (a.min(b), a.max(b));
        let piece = &STORY[a..b];
        if piece.trim().is_empty() {
            continue;
        }
        done += 1;
        let mut p = docs(STORY);
        p.highlight = (a, b);
        new_desk(vec![p]);
        let before = person_copied(&[("13", b"a phone number")]);
        let shared = look();
        let out = start(&shared, "humanize", json!({})).unwrap();
        // Models like to add or drop white space at the ends of an answer.
        let answer = match done % 3 { 0 => answer_for(piece), 1 => format!("\n{} ", answer_for(piece)), _ => format!("{}\n\n", answer_for(piece)) };
        replace(&shared, &answer, out["original"].as_str().unwrap()).unwrap_or_else(|e| panic!("{piece:?}: {e}"));
        later();
        let core = piece.trim();
        let lead = &piece[..piece.find(core).unwrap()];
        let tail = &piece[lead.len() + core.len()..];
        assert_eq!(text_of(0), format!("{}{lead}{}{tail}{}", &STORY[..a], answer_for(piece), &STORY[b..]), "highlight {piece:?}");
        assert_eq!(clipboard(), before, "highlight {piece:?}");
    }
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
