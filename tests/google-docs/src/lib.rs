//! A pretend Windows desktop with one person at it, and GSpot's own code for Google Docs running on
//! it (see build.rs). Time is pretend too: it moves only when GSpot sleeps, so a test can say
//! "120 ms after Replace the person clicks in Notepad" and get exactly that.
//!
//! What a page does with the keyboard and the clipboard follows Chromium: Ctrl+C with nothing
//! highlighted leaves the clipboard alone, a copy reaches the clipboard a moment later, line breaks
//! are CR LF on the clipboard, a paste reads the clipboard a moment after the key and ends the highlight.
//!
//! A `Drawn` page is Google Docs as measured in docs/GOOGLE-DOCS-CLIPBOARD.md (tests/measured.rs checks
//! every row of both tables). In `text`, '\n' ends a paragraph and '\u{b}' is Shift+Enter; `blocks`
//! says what each paragraph is. Where the tables say nothing, the pretend page does the plain thing.

pub mod world {
    use std::collections::HashMap;
    use std::sync::{Mutex, MutexGuard};
    use std::thread::ThreadId;
    use std::time::Duration;

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Kind {
        /// Draws its text; its typing box reads as empty.
        Drawn,
        /// An ordinary box.
        Plain,
        /// A terminal in a web page: Ctrl+C stops what runs there.
        Terminal,
    }

    /// What one paragraph of a Google Docs document is.
    #[derive(Clone, Copy, PartialEq, Debug, Default)]
    pub enum Block {
        #[default]
        Para,
        Heading(u8),
        /// A list item and its level, from 1.
        Item(u8),
        /// The one paragraph of a table cell.
        Cell,
    }
    /// The look of plain words, as Docs writes it on every span.
    pub const SPAN: &str = "font-size:11pt;font-family:Arial,sans-serif;color:#000000;background-color:transparent;font-weight:400;font-style:normal;font-variant:normal;text-decoration:none;vertical-align:baseline;white-space:pre-wrap;";

    /// The Windows "HTML Format" of a Google Docs copy: header, fragment marks and Docs' own wrapper.
    pub fn docs_clipboard_html(inside: &str) -> String {
        format!("Version:0.9\r\nStartHTML:0000000105\r\n<html>\r\n<body>\r\n<!--StartFragment--><meta charset='utf-8'><b style=\"font-weight:normal;\" id=\"docs-internal-guid-1a2b3c\">{inside}</b><!--EndFragment-->\r\n</body>\r\n</html>")
    }

    /// The text that Google Docs takes from pasted HTML.
    pub fn pasted_html(html: &str) -> String {
        let html = html.split_once("<!--StartFragment-->").map_or(html, |(_, rest)| rest.split("<!--EndFragment-->").next().unwrap_or(rest));
        let (mut out, mut line) = (String::new(), String::new());
        // Plain spaces collapse, also in `pre-wrap`; "&#160;" and tabs stay.
        fn flush(out: &mut String, line: &mut String) {
            let words: Vec<&str> = line.split(' ').filter(|w| !w.is_empty()).collect();
            let text = words.join(" ").replace("&#160;", " ").replace("&nbsp;", " ").replace("&#11;", "\u{b}").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
            out.push_str(&text);
            line.clear();
        }
        for (i, piece) in html.split('<').enumerate() {
            let (tag, after) = if i == 0 { ("", piece) } else { piece.split_once('>').unwrap_or((piece, "")) };
            let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or_default().to_ascii_lowercase();
            let block = matches!(name.as_str(), "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
            if (name == "br" && !tag.starts_with('/')) || (block && tag.starts_with('/')) {
                flush(&mut out, &mut line);
                out.push('\n');
            }
            line.extend(after.chars().filter(|c| !matches!(c, '\r' | '\n')));
        }
        flush(&mut out, &mut line);
        out
    }

    #[derive(Clone, Debug)]
    pub struct Page {
        pub window: isize,
        pub kind: Kind,
        /// Page addresses above the box, the nearest first; "" is an element without one.
        pub above: Vec<&'static str>,
        pub text: String,
        /// Highlight, as bytes of `text`.
        pub highlight: (usize, usize),
        pub password: bool,
        pub view_only: bool,
        pub copy_takes: u64,
        pub paste_takes: u64,
        pub stopped_programs: u32,
        /// How long the browser has the clipboard open before its copy is there: what Windows does
        /// while it waits for a busy program that owns the clipboard.
        pub waits_for_owner: u64,
        /// Another program opens the clipboard for this long, the moment that GSpot lets go of it after
        /// it read the copy, or right after the paste.
        pub grabbed_after_copy: u64,
        pub grabbed_after_paste: u64,
        /// The "HTML Format" that the page puts on the clipboard with a copy; `None` for a bare one.
        pub html: Option<String>,
        /// Line breaks that the page adds to the plain text of a copy, in front and behind.
        pub copy_adds: (&'static str, &'static str),
        /// What each paragraph is, from the first; the ones after the end of the list are plain.
        pub blocks: Vec<Block>,
        /// The person highlights this the moment that the page took a paste.
        pub reselect_after_paste: Option<(usize, usize)>,
    }

    impl Page {
        pub fn highlighted(&self) -> &str {
            &self.text[self.highlight.0..self.highlight.1]
        }
        pub fn select(&mut self, words: &str) {
            let at = self.text.find(words).unwrap_or_else(|| panic!("{words:?} is not on the page"));
            self.highlight = (at, at + words.len());
        }
        pub fn write(&mut self, new: &str) {
            self.text.replace_range(self.highlight.0..self.highlight.1, new);
            let caret = self.highlight.0 + new.len();
            self.highlight = (caret, caret);
        }
        pub fn block(&self, paragraph: usize) -> Block {
            self.blocks.get(paragraph).copied().unwrap_or_default()
        }
        fn paragraph_at(&self, byte: usize) -> usize {
            self.text[..byte].matches('\n').count()
        }

        /// What Ctrl+C gives in Google Docs: the plain text ("\n" for each break) and the HTML fragment.
        fn docs_copy(&self) -> (String, String) {
            let sel = self.highlighted();
            let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\u{b}', "<br />");
            let span = |s: &str| format!("<span style=\"{SPAN}\">{}</span>", esc(s));
            let plain = |s: &str| s.replace('\u{b}', "\n");
            // Inside one paragraph: spans only.
            if !sel.contains('\n') {
                return (plain(sel), span(sel));
            }
            let mut pieces: Vec<&str> = sel.split('\n').collect();
            if sel.ends_with('\n') {
                pieces.pop();
            }
            let first = self.paragraph_at(self.highlight.0);
            let p = |s: &str| format!("<p dir=\"ltr\" style=\"line-height:1.38;margin-top:0pt;\">{}</p>", span(s));
            if pieces.len() == 1 && self.block(first) == Block::Cell {
                let table = format!("<div dir=\"ltr\"><table style=\"border:none;\"><colgroup><col width=\"300\"/></colgroup><tbody><tr><td style=\"border-left:solid #000000 1pt;\">{}</td></tr></tbody></table></div>", p(pieces[0]));
                return (format!("\n{}\n\n", plain(pieces[0])), table);
            }
            // Several paragraphs, or a whole one: a break behind the last one, also when it stops half way.
            let mut text = plain(&pieces.join("\n")) + "\n";
            let (mut html, mut listed) = (String::new(), false);
            for (k, piece) in pieces.iter().enumerate() {
                let block = self.block(first + k);
                let empty_item = piece.is_empty() && k == 0 && matches!(block, Block::Item(_));
                // From the end of a list item: one break more in the plain text, one empty item.
                if empty_item {
                    text.insert(0, '\n');
                }
                let item = matches!(block, Block::Item(_)) && (!piece.is_empty() || empty_item);
                if item != listed {
                    html += if item { "<ul style=\"margin-top:0;\">" } else { "</ul>" };
                    listed = item;
                }
                html += &match block {
                    Block::Item(level) if item => format!("<li dir=\"ltr\" style=\"list-style-type:disc;\" aria-level=\"{level}\">{}</li>", if piece.is_empty() { "<br />".into() } else { p(piece) }),
                    _ if piece.is_empty() => "<br />".into(),
                    Block::Heading(n) => format!("<h{n} dir=\"ltr\">{}</h{n}>", span(piece)),
                    _ => p(piece),
                };
            }
            if listed {
                html += "</ul>";
            }
            (text, html)
        }
    }

    pub type Later = Box<dyn FnOnce(&mut World) + Send>;

    #[derive(Default)]
    pub struct World {
        pub now: u64,
        pub pages: Vec<Page>,
        pub front: usize,
        pub clip: Vec<(u32, Vec<u8>)>,
        pub changes: u32,
        /// Another program holds the clipboard open until then.
        pub clip_taken_until: u64,
        pub open_by: Option<ThreadId>,
        pub names: HashMap<u32, String>,
        /// Every key press: which key, in which page.
        pub keys: Vec<(char, usize)>,
        /// Set when a copy arrives: who has the clipboard open then closes it, and another program takes it.
        pub grab_next: u64,
        /// What GSpot told the panel by itself, as text.
        pub told: Vec<String>,
        /// Each side that the panel was moved to.
        pub docked: Vec<String>,
        /// What the tools were given: (tool, text).
        pub asked: Vec<(String, String)>,
        /// What the model answers to the next tools; `None` for `answer_for` of the text.
        pub model_says: Option<String>,
        /// The clipboard at each paste that a page took: (format name or number, bytes).
        pub pasted: Vec<Vec<(String, Vec<u8>)>>,
        later: Vec<(u64, Later)>,
    }

    static WORLD: Mutex<Option<World>> = Mutex::new(None);

    pub struct Desk(MutexGuard<'static, Option<World>>);
    impl std::ops::Deref for Desk {
        type Target = World;
        fn deref(&self) -> &World {
            self.0.as_ref().unwrap()
        }
    }
    impl std::ops::DerefMut for Desk {
        fn deref_mut(&mut self) -> &mut World {
            self.0.as_mut().unwrap()
        }
    }
    pub fn desk() -> Desk {
        let mut g = WORLD.lock().unwrap_or_else(|e| e.into_inner());
        g.get_or_insert_with(World::default);
        Desk(g)
    }
    pub fn new_desk(pages: Vec<Page>) {
        *WORLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(World { pages, now: 1_000, ..World::default() });
    }

    impl World {
        pub fn after(&mut self, ms: u64, what: impl FnOnce(&mut World) + Send + 'static) {
            let at = self.now + ms;
            self.later.push((at, Box::new(what)));
        }
        pub fn pass(&mut self, ms: u64) {
            let until = self.now + ms;
            loop {
                let next = self.later.iter().enumerate().filter(|(_, l)| l.0 <= until).min_by_key(|(i, l)| (l.0, *i)).map(|(i, _)| i);
                let Some(i) = next else { break };
                let (at, what) = self.later.remove(i);
                self.now = self.now.max(at);
                what(self);
            }
            self.now = until;
        }
        pub fn register(&mut self, name: &str) -> u32 {
            if let Some((f, _)) = self.names.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) {
                return *f;
            }
            let f = 0xC000 + self.names.len() as u32;
            self.names.insert(f, name.into());
            f
        }
        pub fn clip_text(&self) -> Option<String> {
            self.clip.iter().find(|(f, _)| *f == super::raw::TEXT).map(|(_, b)| String::from_utf8(b.clone()).unwrap())
        }
        pub fn set_clip(&mut self, items: Vec<(u32, Vec<u8>)>) {
            self.clip = items;
            self.changes += 1;
        }
        fn page_copies(&mut self, page: usize, text: String, span: (usize, usize)) {
            if self.open_by.is_some() || self.clip_taken_until > self.now {
                return self.after(5, move |w| w.page_copies(page, text, span));
            }
            let wait = std::mem::take(&mut self.pages[page].waits_for_owner);
            if wait > 0 {
                self.clip_taken_until = self.now + wait;
                return self.after(wait, move |w| w.page_copies(page, text, span));
            }
            let html = self.register("HTML Format");
            let (front, back) = self.pages[page].copy_adds;
            let docs = self.pages[page].kind == Kind::Drawn;
            // `text` is what was highlighted at the key press; `shape` is how Docs writes it.
            let (text, shape) = if docs { let mut at_press = self.pages[page].clone(); at_press.highlight = span; at_press.text = text; at_press.docs_copy() } else { (text[span.0..span.1].to_string(), String::new()) };
            let plain = format!("{front}{text}{back}").replace('\n', "\r\n");
            let markup = self.pages[page].html.clone().or_else(|| docs.then(|| docs_clipboard_html(&shape)));
            let mut items = vec![(super::raw::TEXT, plain.into_bytes())];
            items.extend(markup.map(|m| (html, m.into_bytes())));
            self.set_clip(items);
            self.grab_next = self.pages[page].grabbed_after_copy;
        }
        fn page_pastes(&mut self, page: usize) {
            if self.open_by.is_some() || self.clip_taken_until > self.now {
                return self.after(5, move |w| w.page_pastes(page));
            }
            if let (Some(text), false) = (self.clip_text(), self.pages[page].view_only) {
                let html = self.register("HTML Format");
                let html = self.clip.iter().find(|(f, _)| *f == html).map(|(_, b)| String::from_utf8_lossy(b).into_owned());
                let seen = self.clip.iter().map(|(f, b)| (self.names.get(f).cloned().unwrap_or(f.to_string()), b.clone())).collect();
                self.pasted.push(seen);
                let p = &mut self.pages[page];
                let mut text = text.replace("\r\n", "\n");
                if p.kind != Kind::Drawn {
                    p.write(&text);
                } else {
                    // Google Docs takes the HTML when there is one. Plain text of several lines gets a
                    // paragraph more, and one that ends in a break two empty lines more.
                    if let Some(html) = html {
                        text = pasted_html(&html);
                    } else if text.ends_with('\n') {
                        text += "\n\n";
                    } else if text.contains('\n') {
                        text += "\n";
                    }
                    // The break that ends the highlight stays in the document.
                    if p.highlighted().ends_with('\n') {
                        p.highlight.1 -= 1;
                    }
                    let (first, gone) = (p.paragraph_at(p.highlight.0), p.highlighted().matches('\n').count());
                    let mut look = p.block(first);
                    // Measured: from an ordinary paragraph through the heading below it, all of it becomes
                    // a heading of that level, an empty line between them too. The other way round all of it
                    // becomes ordinary (GD9). So with a heading in it, the last paragraph with highlighted
                    // words decides. A highlight that takes no words of its first paragraph is not measured.
                    let words_of_first = p.highlighted().split('\n').next().is_some_and(|l| !l.trim().is_empty());
                    let last = p.block(first + p.highlighted().trim_end().matches('\n').count());
                    if words_of_first && (matches!(look, Block::Heading(_)) || matches!(last, Block::Heading(_))) {
                        look = last;
                    }
                    if p.blocks.len() <= first + gone {
                        p.blocks.resize(first + gone + 1, Block::Para);
                    }
                    p.blocks[first] = look;
                    p.blocks.splice(first + 1..first + gone + 1, std::iter::repeat(look).take(text.matches('\n').count()));
                    let at = p.highlight.0;
                    p.write(&text);
                    // In a table cell the pasted text stays highlighted.
                    if look == Block::Cell {
                        p.highlight = (at, at + text.len());
                    }
                }
                if let Some(h) = p.reselect_after_paste {
                    p.highlight = h;
                }
                self.clip_taken_until = self.now + self.pages[page].grabbed_after_paste;
            }
        }
        pub fn ctrl(&mut self, key: char) {
            let page = self.front;
            self.keys.push((key, page));
            let p = self.pages[page].clone();
            match (key, p.kind) {
                ('C', Kind::Terminal) => self.pages[page].stopped_programs += 1,
                ('C', _) if !p.highlighted().is_empty() => {
                    let (text, span) = (p.text.clone(), p.highlight);
                    self.after(p.copy_takes, move |w| w.page_copies(page, text, span));
                }
                ('V', _) => self.after(p.paste_takes, move |w| w.page_pastes(page)),
                _ => {}
            }
        }
    }

    /// GSpot's `sleep`: pretend time goes on, and another thread of GSpot gets a chance to run.
    pub fn sleep(d: Duration) {
        desk().pass(d.as_millis().max(1) as u64);
        std::thread::sleep(Duration::from_micros(20));
    }

    #[derive(Clone, Copy, PartialEq, PartialOrd)]
    pub struct Instant(u64);
    impl Instant {
        pub fn now() -> Instant {
            Instant(desk().now)
        }
        pub fn elapsed(&self) -> Duration {
            Duration::from_millis(desk().now - self.0)
        }
    }
    impl std::ops::Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, d: Duration) -> Instant {
            Instant(self.0 + d.as_millis() as u64)
        }
    }
}

/// The part of the `clipboard-win` crate that GSpot uses. As on Windows, one program (here: thread)
/// at a time has the clipboard open, and nothing works on a closed clipboard.
pub mod raw {
    use super::world::desk;
    use std::{ffi::c_void, num::NonZeroU32, ptr::NonNull, thread};

    pub const TEXT: u32 = 13;
    type Res<T> = Result<T, String>;

    fn opened() -> Res<super::world::Desk> {
        let d = desk();
        if d.open_by == Some(thread::current().id()) { Ok(d) } else { Err("the clipboard is not open".into()) }
    }
    pub fn seq_num() -> Option<NonZeroU32> {
        NonZeroU32::new(desk().changes + 1)
    }
    pub fn empty() -> Res<()> {
        opened()?.set_clip(vec![]);
        Ok(())
    }
    pub fn set_without_clear(f: u32, data: &[u8]) -> Res<()> {
        let mut d = opened()?;
        d.clip.retain(|(g, _)| *g != f);
        d.clip.push((f, data.to_vec()));
        d.changes += 1;
        Ok(())
    }
    pub fn set_string(text: &str) -> Res<()> {
        opened()?.set_clip(vec![(TEXT, text.as_bytes().to_vec())]);
        Ok(())
    }
    pub fn get_vec(f: u32, out: &mut Vec<u8>) -> Res<usize> {
        let d = opened()?;
        let (_, data) = d.clip.iter().find(|(g, _)| *g == f).ok_or("no such format")?;
        if data.is_empty() {
            return Err("no data".into());
        }
        out.extend_from_slice(data);
        Ok(data.len())
    }
    pub fn get_string(out: &mut Vec<u8>) -> Res<usize> {
        get_vec(TEXT, out)
    }
    pub fn is_format_avail(f: u32) -> bool {
        desk().clip.iter().any(|(g, _)| *g == f)
    }
    pub fn register_format(name: &str) -> Option<NonZeroU32> {
        NonZeroU32::new(desk().register(name))
    }
    pub fn format_name_big(f: u32) -> Option<String> {
        desk().names.get(&f).cloned()
    }
    pub fn get_clipboard_data(f: u32) -> Res<NonNull<c_void>> {
        let mut data = Vec::new();
        get_vec(f, &mut data)?;
        Ok(NonNull::new(super::win::leak(data)).unwrap())
    }
    pub struct EnumFormats(Vec<u32>);
    impl EnumFormats {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            Self(opened().map(|d| d.clip.iter().rev().map(|(f, _)| *f).collect()).unwrap_or_default())
        }
    }
    impl Iterator for EnumFormats {
        type Item = u32;
        fn next(&mut self) -> Option<u32> {
            self.0.pop()
        }
    }
}

pub mod clipboard_win {
    use super::world::desk;
    pub struct Clipboard(());
    impl Clipboard {
        pub fn new() -> Result<Self, String> {
            let mut d = desk();
            if d.open_by.is_some() || d.clip_taken_until > d.now {
                return Err("access is denied".into());
            }
            d.open_by = Some(std::thread::current().id());
            Ok(Self(()))
        }
    }
    impl Drop for Clipboard {
        fn drop(&mut self) {
            let mut d = desk();
            d.open_by = None;
            let grab = std::mem::take(&mut d.grab_next);
            if grab > 0 {
                d.clip_taken_until = d.now + grab;
            }
        }
    }
}

/// The few Windows calls and UI Automation calls that the code under test makes itself.
#[allow(non_camel_case_types, non_snake_case, non_upper_case_globals, clippy::missing_safety_doc)]
pub mod win {
    use super::world::desk;
    use std::ffi::c_void;

    pub(crate) fn leak(data: Vec<u8>) -> *mut c_void {
        Box::into_raw(Box::new(data)) as *mut c_void
    }

    pub struct PCWSTR;
    impl PCWSTR {
        pub fn null() -> Self {
            Self
        }
    }
    #[derive(Clone, Copy)]
    pub struct HANDLE(pub *mut c_void);
    #[derive(Clone, Copy)]
    pub struct HENHMETAFILE(pub *mut c_void);
    impl HENHMETAFILE {
        pub fn is_invalid(&self) -> bool {
            self.0.is_null()
        }
    }
    pub unsafe fn CopyEnhMetaFileW(h: HENHMETAFILE, _file: PCWSTR) -> HENHMETAFILE {
        HENHMETAFILE(leak(unsafe { (*(h.0 as *const Vec<u8>)).clone() }))
    }
    pub unsafe fn DeleteEnhMetaFile(_h: Option<HENHMETAFILE>) -> bool {
        true
    }
    pub unsafe fn SetClipboardData(f: u32, h: Option<HANDLE>) -> Result<HANDLE, String> {
        let data = h.map(|h| unsafe { (*(h.0 as *const Vec<u8>)).clone() }).unwrap_or_default();
        super::raw::set_without_clear(f, &data)?;
        h.ok_or("no handle".into())
    }

    #[derive(Clone, Copy, PartialEq)]
    pub struct VIRTUAL_KEY(pub char);
    pub const VK_CONTROL: VIRTUAL_KEY = VIRTUAL_KEY('^');
    pub const VK_C: VIRTUAL_KEY = VIRTUAL_KEY('C');
    pub const VK_V: VIRTUAL_KEY = VIRTUAL_KEY('V');
    pub const VK_SHIFT: VIRTUAL_KEY = VIRTUAL_KEY('+');
    #[derive(Clone, Copy)]
    pub struct INPUT(pub char, pub bool);
    pub fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        INPUT(vk.0, up)
    }
    pub unsafe fn SendInput(inputs: &[INPUT], _size: i32) -> u32 {
        let (mut ctrl, mut shift) = (false, false);
        for i in inputs {
            match i {
                INPUT('^', up) => ctrl = !up,
                INPUT('+', up) => shift = !up,
                INPUT(k, false) if ctrl && !shift => desk().ctrl(*k),
                _ => {}
            }
        }
        inputs.len() as u32
    }

    /// An element above a text box: (page, how far up).
    #[derive(Clone)]
    pub struct Node(pub usize, pub usize);
    pub struct IUIAutomationValuePattern(pub(crate) String);
    impl IUIAutomationValuePattern {
        pub unsafe fn CurrentValue(&self) -> Result<String, String> {
            Ok(self.0.clone())
        }
    }
    pub const UIA_ValuePatternId: i32 = 10002;
    pub const UIA_DocumentControlTypeId: i32 = 50030;
    impl Node {
        /// A page and a frame are documents, and they are what answers an address.
        pub unsafe fn CurrentControlType(&self) -> Result<i32, String> {
            let value = unsafe { self.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) };
            Ok(if value.is_ok() { UIA_DocumentControlTypeId } else { 50026 })
        }
        pub unsafe fn GetCurrentPatternAs<T: From<IUIAutomationValuePattern>>(&self, _id: i32) -> Result<T, String> {
            let d = desk();
            match self.1.checked_sub(1).and_then(|i| d.pages[self.0].above.get(i)) {
                Some(a) if !a.is_empty() => Ok(IUIAutomationValuePattern(a.to_string()).into()),
                _ => Err("no value".into()),
            }
        }
    }
    pub struct Automation;
    pub struct Walker;
    impl Automation {
        pub unsafe fn RawViewWalker(&self) -> Result<Walker, String> {
            Ok(Walker)
        }
        pub unsafe fn ControlViewWalker(&self) -> Result<Walker, String> {
            Ok(Walker)
        }
    }
    impl Walker {
        pub unsafe fn GetParentElement(&self, n: &Node) -> Result<Node, String> {
            if n.1 < desk().pages[n.0].above.len() { Ok(Node(n.0, n.1 + 1)) } else { Err("the desktop".into()) }
        }
    }
}

#[allow(dead_code, unused_imports)]
pub mod uia {
    use super::win::*;
    use super::world::{desk, sleep, Instant};
    use super::{clipboard_win, raw};
    use anyhow::{anyhow, Result};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const CF_BITMAP: u32 = 2;
    const CF_METAFILEPICT: u32 = 3;
    const CF_DIB: u32 = 8;
    const CF_PALETTE: u32 = 9;
    const CF_UNICODETEXT: u32 = 13;
    const CF_ENHMETAFILE: u32 = 14;
    const CF_HDROP: u32 = 15;
    const CF_LOCALE: u32 = 16;
    const CF_OWNERDISPLAY: u32 = 0x80;
    const CF_GDIOBJLAST: u32 = 0x3FF;

    pub struct Inner {
        el: Node,
        top: isize,
        /// The typing box, as `text` sees it: what its value answers.
        vp: Option<IUIAutomationValuePattern>,
        last_text: Mutex<String>,
        google_docs: AtomicBool,
    }
    /// No box here has a text pattern.
    pub struct Range;
    #[allow(non_snake_case)]
    impl Range {
        pub unsafe fn GetText(&self, _max: i32) -> std::result::Result<String, String> {
            Err("no text pattern".into())
        }
    }
    #[derive(Clone)]
    pub struct Element(Arc<Inner>);
    impl Element {
        pub fn of(page: usize) -> Element {
            Element::answering(page, None)
        }
        fn answering(page: usize, value: Option<&str>) -> Element {
            let top = desk().pages[page].window;
            Element(Arc::new(Inner { el: Node(page, 0), top, vp: value.map(|v| IUIAutomationValuePattern(v.into())), last_text: Mutex::new(String::new()), google_docs: AtomicBool::new(false) }))
        }
        pub fn page(&self) -> usize {
            self.0.el.0
        }
        pub fn same_as(&self, other: &Element) -> bool {
            self.page() == other.page()
        }
        fn doc_range(&self) -> Option<Range> {
            None
        }
        fn detect_mode(&self, _text: &str) {}
    }
    fn foreground() -> isize {
        let d = desk();
        d.pages[d.front].window
    }
    fn set_foreground(window: isize) -> bool {
        let mut d = desk();
        if d.pages[d.front].window != window {
            // The box that had the focus in that window gets it back.
            d.front = d.pages.iter().position(|p| p.window == window).unwrap();
        }
        true
    }
    pub struct Watcher {
        auto: Option<Automation>,
    }
    impl Watcher {
        pub fn new() -> Watcher {
            Watcher { auto: Some(Automation) }
        }
        pub fn focused_editable(&self) -> Option<(Element, String)> {
            let page = desk().front;
            let password = desk().pages[page].password;
            (!password).then(|| (Element::of(page), "Edit".into()))
        }
    }

    include!(concat!(env!("OUT_DIR"), "/uia.rs"));

    /// GSpot's paste over the selection of an ordinary box.
    pub fn paste_in_a_box(text: &str) -> Result<()> {
        paste_text(text, &|| true)
    }

    impl Watcher {
        /// The focus moves to the box of `page`, whose value answers `value`: what GSpot takes for its
        /// text. The two calls are the ones that `focused_editable` and the host make.
        pub fn reads(&self, page: usize, value: &str) -> Option<String> {
            let el = Element::answering(page, Some(value));
            el.0.google_docs.store(self.in_google_docs(&el), Ordering::Relaxed);
            text(&el)
        }
    }
}

pub mod apply {
    #[derive(Debug, PartialEq)]
    pub enum Method {
        Ax,
        Paste,
    }
    #[derive(Debug)]
    pub struct ApplyResult {
        pub method: Method,
        pub new_text: String,
    }
}

/// GSpot's own counting of positions, as it is.
#[path = "../../../src-tauri/src/textmap.rs"]
pub mod textmap;

pub mod platform {
    pub use super::uia::Element;
    /// The way for ordinary boxes: write into the range that GSpot read.
    pub fn replace_range(el: &Element, _pid: i32, start: usize, len: usize, new: &str, _before: &str) -> anyhow::Result<super::apply::ApplyResult> {
        let mut d = super::world::desk();
        let p = &mut d.pages[el.page()];
        p.text = super::textmap::splice_utf16(&p.text, start, len, new);
        Ok(super::apply::ApplyResult { method: super::apply::Method::Ax, new_text: p.text.clone() })
    }
}

/// What the commands need around them. A tool writes down the text that it was given.
#[allow(dead_code, unused_variables, clippy::all)]
pub mod commands {
    use super::uia::Element;
    use serde::Serialize;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};

    pub struct AppHandle;
    impl AppHandle {
        fn emit<T: Serialize>(&self, event: &str, payload: T) -> Result<(), ()> {
            crate::world::desk().told.push(format!("{event} {}", serde_json::to_string(&payload).unwrap_or_default()));
            Ok(())
        }
    }
    /// What Tauri hands to a command.
    pub struct State<'a, T>(pub &'a T);
    impl<T> std::ops::Deref for State<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            self.0
        }
    }
    #[derive(Clone, Default, Serialize)]
    pub struct HostDoc {
        pub id: String,
        pub app_name: String,
        pub pid: i32,
        pub text: String,
        pub sel_start: usize,
        pub sel_end: usize,
        pub selected_text: String,
        pub active: bool,
    }
    #[derive(Clone, Default, Serialize)]
    pub struct LlmConfig {
        pub provider: String,
    }
    #[derive(Clone, Default, Serialize)]
    pub struct Settings {
        pub dock_side: String,
        pub rail_side: String,
        pub llm: LlmConfig,
        pub search: (),
        pub target_language: String,
        pub custom_voices: Vec<settings::Voice>,
        pub custom_audiences: Vec<settings::Audience>,
    }
    #[derive(Default)]
    pub struct HostState {
        pub doc: Option<HostDoc>,
        pub element: Option<Element>,
        pub settings: Settings,
        pub alerts: Vec<()>,
    }
    impl HostState {
        fn after_edit(&mut self, _start: usize, _end: usize, _text: &str, _old: &str, new: &str, _id: Option<&str>) {
            if let Some(d) = self.doc.as_mut() {
                d.text = new.into();
            }
        }
    }
    impl HostState {
        fn visible_alerts(&self) -> Vec<()> {
            self.alerts.clone()
        }
    }
    pub type Shared = Arc<Mutex<HostState>>;

    fn effective_llm(_: &Settings) -> Result<LlmConfig, String> {
        Ok(LlmConfig::default())
    }
    async fn spot_check_inner(_: &AppHandle, _: &Shared, _: Option<&LlmConfig>, _: &Value) -> Result<Value, String> {
        Ok(json!({"checked": 0}))
    }
    mod settings {
        use super::Serialize;
        #[derive(Clone, Serialize)]
        pub struct Voice { pub id: String, pub name: String, pub description: String, pub custom: bool }
        #[derive(Clone, Serialize)]
        pub struct Audience { pub id: String, pub name: String, pub description: String, pub custom: bool }
        pub fn save(_: &super::Settings) -> Result<(), String> {
            Ok(())
        }
    }
    mod chrono {
        pub struct Utc;
        impl Utc {
            pub fn now() -> Utc { Utc }
            pub fn timestamp_millis(&self) -> i64 { 0 }
        }
    }
    mod llm {
        pub fn msg(role: &str, text: &str) -> (String, String) { (role.into(), text.into()) }
        pub async fn complete(_: &super::LlmConfig, _: &str, _: &[(String, String)], _: bool, _: f32) -> anyhow::Result<String> { Ok("pong".into()) }
    }
    pub fn answer_for(text: &str) -> String {
        format!("NEW({})", text.trim())
    }
    pub(crate) mod features {
        use super::{answer_for, json, LlmConfig, Value};
        use anyhow::Result;
        fn given(tool: &str, text: &str) -> Result<Value> {
            crate::world::desk().asked.push((tool.into(), text.into()));
            let said = crate::world::desk().model_says.clone().unwrap_or_else(|| answer_for(text));
            // A model takes a while: the person and the other tools go on.
            for _ in 0..10 {
                crate::world::sleep(std::time::Duration::from_millis(5));
            }
            Ok(json!({"rewritten": said, "translation": said}))
        }
        pub async fn paraphrase(_: &LlmConfig, text: &str, _: &str) -> Result<Value> { given("paraphrase", text) }
        pub async fn humanize(_: &LlmConfig, text: &str, _: &str, _: &str) -> Result<Value> { given("humanize", text) }
        pub async fn create_voice(_: &LlmConfig, text: &str, _: &str) -> Result<Value> { given("create_voice", text) }
        pub async fn reader_reactions(_: &LlmConfig, text: &str, _: &str, _: &str) -> Result<Value> { given("reactions", text) }
        pub async fn translate(_: &LlmConfig, text: &str, _: &str) -> Result<Value> { given("translate", text) }
        pub async fn explain(_: &LlmConfig, text: &str, _: bool) -> Result<Value> { given("explain", text) }
        pub async fn tone(_: &LlmConfig, text: &str) -> Result<Value> { given("tone", text) }
        pub async fn rewrite_phrase(_: &LlmConfig, text: &str, _: &str) -> Result<Value> { given("rewrite_phrase", text) }
        pub async fn summarize(_: &LlmConfig, text: &str) -> Result<String> { given("summarize", text).map(|_| String::new()) }
        pub mod detector {
            pub async fn detect(_: &super::LlmConfig, text: &str) -> anyhow::Result<super::Value> { super::given("detector", text) }
        }
        pub mod plagiarism {
            pub async fn check(_: &(), _: Option<&()>, text: &str) -> anyhow::Result<super::Value> { super::given("plagiarism", text) }
        }
    }

    include!(concat!(env!("OUT_DIR"), "/commands.rs"));
}
pub mod overlay {
    pub fn dock_panel(_: &super::commands::AppHandle, side: &str) {
        super::world::desk().docked.push(side.into());
    }
}
pub mod publik {
    pub fn sync_choice(_: &str, _: &str) {}
    pub fn search_credential(_: &super::commands::Settings) -> Option<()> { None }
}
pub mod aiphrases {
    pub fn find(_: &str) -> Vec<String> { vec![] }
}
pub mod score {
    pub fn word_count(t: &str) -> usize { t.split_whitespace().count() }
    pub fn compute(_: &str, _: &[()]) -> usize { 0 }
}
