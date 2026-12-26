//! Checks of the pretend Google Docs itself: every row of both tables in
//! docs/GOOGLE-DOCS-CLIPBOARD.md. In the document "\n" ends a paragraph and "\u{b}" is Shift+Enter.
use gspot_google_docs_tests::{
    raw::TEXT,
    win::{key, SendInput, VK_C, VK_CONTROL, VK_SHIFT, VK_V},
    world::{desk, new_desk, Block, Kind, Page},
};
use std::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::new(());
fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn docs(text: &str, blocks: &[Block], highlight: (usize, usize)) -> Page {
    Page { window: 1, kind: Kind::Drawn, above: vec![], text: text.into(), highlight, password: false, view_only: false, copy_takes: 30, paste_takes: 40, stopped_programs: 0, waits_for_owner: 0, grabbed_after_copy: 0, grabbed_after_paste: 0, html: None, copy_adds: ("", ""), blocks: blocks.to_vec(), reselect_after_paste: None }
}
fn span_of(text: &str, words: &str) -> (usize, usize) {
    let at = text.find(words).unwrap();
    (at, at + words.len())
}
fn chord(keys: &[gspot_google_docs_tests::win::INPUT]) {
    unsafe { SendInput(keys, 0) };
    desk().pass(1_000);
}
/// Ctrl+C: the plain text (with "¶" for "\r\n") and the highlight's part of the HTML.
fn copy() -> (String, String) {
    chord(&[key(VK_CONTROL, false), key(VK_C, false), key(VK_C, true), key(VK_CONTROL, true)]);
    let mut d = desk();
    let html = d.register("HTML Format");
    let plain = d.clip.iter().find(|(f, _)| *f == TEXT).map(|(_, b)| String::from_utf8(b.clone()).unwrap()).expect("a copy");
    let html = d.clip.iter().find(|(f, _)| *f == html).map(|(_, b)| String::from_utf8(b.clone()).unwrap()).expect("with HTML");
    assert!(html.contains("docs-internal-guid"));
    let inside = html.split_once("id=\"docs-internal-guid-1a2b3c\">").unwrap().1.split_once("</b><!--EndFragment-->").unwrap().0.to_string();
    (plain.replace("\r\n", "¶"), inside)
}
/// The HTML without the styles of its tags.
fn tags(html: &str) -> String {
    let mut out = String::new();
    for (i, piece) in html.split('<').enumerate() {
        if i == 0 {
            out.push_str(piece);
            continue;
        }
        let (tag, after) = piece.split_once('>').unwrap();
        let name = tag.split(' ').next().unwrap();
        out.push('<');
        out.push_str(name);
        out.push('>');
        out.push_str(after);
    }
    out
}

#[test]
fn what_ctrl_c_gives_for_each_kind_of_highlight() {
    let _t = turn();
    use Block::*;
    const D: &str = "The water tank is full.\nBring oil.\n\nEnd.";
    let para = [Para, Para, Para, Para];
    let item = [Item(1), Item(1), Item(1), Item(1)];
    let heading = [Heading(2), Para, Para, Para];
    let cell = [Cell, Para, Para, Para];
    let s = |a: &str, b: &str| {
        let from = D.find(a).unwrap();
        (from, from + D[from..].find(b).unwrap() + b.len())
    };
    let rows: &[(&str, &[Block], (usize, usize), &str, &str)] = &[
        ("word", &para, span_of(D, "tank"), "tank", "<span>tank</span>"),
        ("to the full stop", &para, span_of(D, "The water tank is full."), "The water tank is full.", "<span>The water tank is full.</span>"),
        ("triple click: paragraph", &para, s("The", "full.\n"), "The water tank is full.¶", "<p><span>The water tank is full.</span></p>"),
        ("triple click: heading", &heading, s("The", "full.\n"), "The water tank is full.¶", "<h2><span>The water tank is full.</span></h2>"),
        ("triple click: list item", &item, s("Bring", "oil.\n"), "Bring oil.¶", "<ul><li><p><span>Bring oil.</span></p></li></ul>"),
        ("triple click: last paragraph", &para, (D.find("End.").unwrap(), D.len()), "End.", "<span>End.</span>"),
        ("drag past the end of two paragraphs", &para, s("The", "oil.\n"), "The water tank is full.¶Bring oil.¶", "<p><span>The water tank is full.</span></p><p><span>Bring oil.</span></p>"),
        ("one and a half paragraphs", &para, s("The", "Bring"), "The water tank is full.¶Bring¶", "<p><span>The water tank is full.</span></p><p><span>Bring</span></p>"),
        ("empty line between", &para, s("Bring", "End."), "Bring oil.¶¶End.¶", "<p><span>Bring oil.</span></p><br><p><span>End.</span></p>"),
        ("several list items, middle to middle", &item, s("tank", "Bring"), "tank is full.¶Bring¶", "<ul><li><p><span>tank is full.</span></p></li><li><p><span>Bring</span></p></li></ul>"),
        ("middle of a paragraph into the next", &para, s("full", "Bring"), "full.¶Bring¶", "<p><span>full.</span></p><p><span>Bring</span></p>"),
        ("from the end of a paragraph", &para, s("\nBring", "Bring"), "¶Bring¶", "<br><p><span>Bring</span></p>"),
        ("from the end of a list item", &item, s("\nBring", "Bring"), "¶¶Bring¶", "<ul><li><br></li><li><p><span>Bring</span></p></li></ul>"),
    ];
    // The whole last paragraph has no break of its own in the string above: Docs gives it one.
    let last = "First.\nLast.\n";
    new_desk(vec![docs(last, &[], span_of(last, "Last.\n"))]);
    let (plain, html) = copy();
    assert_eq!((plain.as_str(), tags(&html).as_str()), ("Last.¶", "<p><span>Last.</span></p>"));

    for (what, blocks, highlight, plain, html) in rows {
        if *what == "triple click: last paragraph" {
            continue;
        }
        new_desk(vec![docs(D, blocks, *highlight)]);
        let got = copy();
        assert_eq!((got.0.as_str(), tags(&got.1).as_str()), (*plain, *html), "{what}");
    }

    new_desk(vec![docs(D, &cell, s("The", "full.\n"))]);
    let (plain, html) = copy();
    assert_eq!(plain, "¶The water tank is full.¶¶", "triple click in a table cell");
    assert_eq!((html.matches("<table").count(), html.matches("<td").count()), (1, 1), "a table with one cell");

    let shift = "Roses are red,\u{b}violets are blue.";
    new_desk(vec![docs(shift, &[], (0, shift.len()))]);
    let (plain, html) = copy();
    assert_eq!((plain.as_str(), tags(&html).as_str()), ("Roses are red,¶violets are blue.", "<span>Roses are red,<br>violets are blue.</span>"), "Shift+Enter");
}

/// Ctrl+V with `items` on the clipboard, over `words` of `text`: the document afterwards.
fn pasted(text: &str, words: &str, items: &[(&str, &str)]) -> String {
    new_desk(vec![docs(text, &[], span_of(text, words))]);
    {
        let mut d = desk();
        let items = items.iter().map(|(name, data)| (if *name == "text" { TEXT } else { d.register(name) }, data.as_bytes().to_vec())).collect();
        d.set_clip(items);
    }
    chord(&[key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)]);
    desk().pages[0].text.clone()
}
/// The same with HTML, which wins over the plain text that is there too.
fn pasted_html(text: &str, words: &str, inside: &str) -> String {
    let html = format!("<html><body>\r\n<!--StartFragment-->{inside}<!--EndFragment-->\r\n</body></html>");
    pasted(text, words, &[("text", "not this\r\nnor this"), ("HTML Format", &html)])
}
fn line(words: &str) -> String {
    format!("<span style=\"white-space:pre-wrap\">{words}</span>")
}

#[test]
fn what_a_paste_does() {
    let _t = turn();
    const D: &str = "Before x after.\nNext.";
    let into = |new: &str| D.replacen('x', new, 1);
    assert_eq!(pasted(D, "x", &[("text", "tank")]), into("tank"), "one line of plain text");
    assert_eq!(pasted(D, "x", &[("text", "tank\r\n")]), into("tank\n\n\n"), "plain text ending in a break: two empty lines more");
    assert_eq!(pasted(D, "x", &[("text", "A\r\nB")]), into("A\nB\n"), "plain text of several lines: one paragraph more");
    assert_eq!(pasted_html(D, "x", "<p>A</p><p>B</p>"), into("A\nB\n"), "two <p>: one paragraph more");
    assert_eq!(pasted_html(D, "x", &format!("{}<br>{}", line("A"), line("B"))), into("A\nB"), "spans and <br>: exact");
    assert_eq!(pasted_html(D, "x", &format!("{}<br><br>{}", line("A"), line("B"))), into("A\n\nB"), "<br><br>: one empty line");
    assert_eq!(pasted_html(D, "x", &line("  A   B  ")), into("A B"), "plain double and outer spaces collapse");
    assert_eq!(pasted_html(D, "x", &line("&#160;&#160;A&#160;&#160;&#160;B&#160;")), into("  A   B "), "&#160; keeps them");
    assert_eq!(pasted_html(D, "x", &line("\tA\tB")), into("\tA\tB"), "tabs stay");
    assert_eq!(pasted_html(D, "x", &line("A&#11;B")), into("A\u{b}B"), "&#11; is Shift+Enter");

    // Ctrl+Shift+V does nothing in this browser.
    new_desk(vec![docs(D, &[], span_of(D, "x"))]);
    desk().set_clip(vec![(TEXT, b"tank".to_vec())]);
    chord(&[key(VK_CONTROL, false), key(VK_SHIFT, false), key(VK_V, false), key(VK_V, true), key(VK_SHIFT, true), key(VK_CONTROL, true)]);
    assert_eq!(desk().pages[0].text, D);
}

#[test]
fn a_paste_keeps_the_break_that_ends_the_highlight_and_leaves_a_cell_highlighted() {
    let _t = turn();
    assert_eq!(pasted_html("One.\nTwo.\nThree.", "Two.\n", &line("New.")), "One.\nNew.\nThree.");

    let text = "Name\nAnn Lee\nAge";
    new_desk(vec![docs(text, &[Block::Para, Block::Cell, Block::Para], span_of(text, "Ann Lee\n"))]);
    desk().set_clip(vec![(TEXT, b"Bo".to_vec())]);
    chord(&[key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)]);
    let d = desk();
    assert_eq!((d.pages[0].text.as_str(), d.pages[0].highlighted()), ("Name\nBo\nAge", "Bo"));
}

/// Measured in a real document: a highlight from an ordinary paragraph through the heading below it,
/// replaced, makes the paragraph a heading of the same level, and an empty line between them too.
/// The other way round (GD9) the heading becomes ordinary.
#[test]
fn a_paste_over_a_paragraph_and_a_heading_gives_all_of_it_the_look_of_the_last() {
    let _t = turn();
    use Block::*;
    let two = format!("{}<br>{}", line("A"), line("B"));
    let three = format!("{}<br><br>{}", line("A"), line("B"));
    for (text, blocks, words, inside, becomes, kinds) in [
        ("Plain.\nHead\nNext.", vec![Para, Heading(2), Para], "Plain.\nHead", &two, "A\nB\nNext.", vec![Heading(2), Heading(2), Para]),
        ("Plain.\n\nHead\nNext.", vec![Para, Para, Heading(3), Para], "Plain.\n\nHead", &three, "A\n\nB\nNext.", vec![Heading(3), Heading(3), Heading(3), Para]),
        ("Head\nPlain.\nNext.", vec![Heading(1), Para, Para], "Head\nPlain.", &two, "A\nB\nNext.", vec![Para, Para, Para]),
    ] {
        new_desk(vec![docs(text, &blocks, span_of(text, words))]);
        {
            let mut d = desk();
            let html = d.register("HTML Format");
            let page = format!("<html><body><!--StartFragment-->{inside}<!--EndFragment--></body></html>");
            d.set_clip(vec![(TEXT, b"not this".to_vec()), (html, page.into_bytes())]);
        }
        chord(&[key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)]);
        let d = desk();
        assert_eq!(d.pages[0].text, becomes, "{text:?}");
        assert_eq!((0..kinds.len()).map(|k| d.pages[0].block(k)).collect::<Vec<_>>(), kinds, "{text:?}");
    }
}
