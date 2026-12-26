//! T3 of docs/INVARIANTS.md: a long text is cut for the model and joined again. Generated texts, fixed seed;
//! `SEED=<n>` moves the generators to other texts.
use grammarlama_lib::features::chunk_paragraphs;

struct Rng(u64);
impl Rng {
    fn n(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.n(of.len())]
    }
}

fn seeded(n: u64) -> Rng {
    let other: u64 = std::env::var("SEED").map_or(0, |s| s.parse().expect("SEED is a number"));
    Rng(n ^ other.wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

#[test]
fn t3_the_pieces_join_to_the_text_and_a_cut_at_a_sentence_keeps_its_space_out_of_the_piece() {
    let mut r = seeded(11);
    let mut wrong: Vec<(usize, String)> = vec![];
    let mut cuts = 0;
    for _ in 0..3_000 {
        let mut text = String::new();
        for _ in 0..1 + r.n(4) {
            for _ in 0..1 + r.n(8) {
                let words: Vec<&str> = (0..1 + r.n(6)).map(|_| r.one(&["The", "tank", "caf\u{e9}", "\u{1f600}", "Dr.", "e.g.", "3.5", "\u{65e5}\u{672c}"])).collect();
                text += &words.join(" ");
                text += r.one(&[".", "!", "?", "...", ".\"", ".)", ""]);
                text += r.one(&[" ", " ", "  ", "\t", "\u{a0}", "\n", "\r\n"]);
            }
            text += r.one(&["\n", "\n\n", "\n \n", "", "\r\n\r\n"]);
        }
        let max = 1 + r.n(120);
        let pieces = chunk_paragraphs(&text, max);
        let joined: String = pieces.iter().map(|(p, s)| format!("{p}{s}")).collect();
        let mut fail = |why: &str| wrong.push((text.len(), format!("{why}: max {max}, text {text:?}, pieces {pieces:?}")));
        if joined != text {
            fail("the pieces do not join to the text");
        }
        for (i, (p, s)) in pieces.iter().enumerate() {
            if !s.chars().all(char::is_whitespace) {
                fail("a separator has words in it, so a rewrite would not touch them");
            }
            // No line break behind it: the piece was cut at a sentence, inside a paragraph.
            if i + 1 < pieces.len() && !s.contains('\n') {
                cuts += 1;
                if p.ends_with(char::is_whitespace) {
                    fail("a piece cut at a sentence ends with a space, which a trimmed rewrite would lose");
                }
                if s.is_empty() && !p.ends_with(['.', '!', '?', '"', ')']) {
                    fail("a cut in the middle of words");
                }
            }
        }
    }
    wrong.sort();
    let shown: Vec<&String> = wrong.iter().take(4).map(|(_, w)| w).collect();
    assert!(wrong.is_empty(), "{} failures. The smallest:\n{shown:#?}", wrong.len());
    assert!(cuts > 1_000, "the texts must be cut inside paragraphs: {cuts}");
}

#[test]
fn t3_the_pieces_of_indented_paragraphs_join_to_the_text() {
    let mut r = seeded(12);
    for _ in 0..3_000 {
        let mut text = String::new();
        for _ in 0..1 + r.n(4) {
            text += r.one(&["", "  ", "\t"]);
            for _ in 0..1 + r.n(6) {
                text += r.one(&["The tank.", "Oil!", "caf\u{e9} \u{1f600}?", "and so on"]);
                text += r.one(&[" ", "  ", "\n"]);
            }
            text += r.one(&["\n", "\n\n", ""]);
        }
        let max = 1 + r.n(60);
        let joined: String = chunk_paragraphs(&text, max).iter().map(|(p, s)| format!("{p}{s}")).collect();
        assert_eq!(joined, text, "max {max}");
    }
}

/// An indented paragraph that is too long follows a short one. The empty line between them must not
/// end up inside a piece: the model's rewrite comes back trimmed, and the two paragraphs would join.
#[test]
fn t3_an_empty_line_before_a_long_indented_paragraph_stays_out_of_the_pieces() {
    let pieces = chunk_paragraphs("Hi.\n\n  Aaaa bbbb cccc.", 10);
    assert!(pieces.iter().all(|(p, _)| p.trim_end() == p), "{pieces:?}");
}

#[test]
fn t3_no_piece_starts_or_ends_with_white_space_and_nothing_of_the_text_is_lost() {
    let mut r = seeded(15);
    let mut wrong: Vec<(usize, String)> = vec![];
    let (mut several, mut leading) = (0, 0);
    // Every kind of white space: spaces, tabs, line breaks of every writing, and wide or unbreakable spaces.
    let space = [" ", " ", "  ", "\t", "\n", "\n\n", "\r\n", "\r", " \n  \n", "\u{b}", "\u{c}", "\u{a0}", "\u{2003}", "\u{3000}", "\u{2028}"];
    let word = ["The", "tank", "caf\u{e9}", "\u{1f600}", "Dr.", "e.g.", "3.5", "\u{65e5}\u{672c}\u{3002}", "oil.", "Why?", "No!", "\"so.\"", "(yes.)", "...", ".", "-", "abcdefghijklmnopqrstuvwxyz"];
    for _ in 0..8_000 {
        let mut text = String::new();
        if r.n(3) == 0 {
            text += r.one(&space);
        }
        for _ in 0..r.n(24) {
            text += r.one(&word);
            for _ in 0..r.one(&[0, 1, 1, 1, 1, 2, 3]) {
                text += r.one(&space);
            }
        }
        let max = 1 + r.one(&[0, 1, 2, 5, 9, 20, 40, 120, 900]) + r.n(4);
        let pieces = chunk_paragraphs(&text, max);
        several += (pieces.len() > 1) as usize;
        leading += text.starts_with(char::is_whitespace) as usize;
        let joined: String = pieces.iter().map(|(p, s)| format!("{p}{s}")).collect();
        let edged = pieces.iter().any(|(p, _)| p.trim() != p);
        let first = !text.starts_with(char::is_whitespace) || pieces.first().is_some_and(|(p, _)| p.is_empty());
        if joined != text || edged || !first {
            wrong.push((text.len(), format!("max {max}, text {text:?}, pieces {pieces:?}")));
        }
    }
    wrong.sort();
    let shown: Vec<&String> = wrong.iter().take(4).map(|(_, w)| w).collect();
    assert!(wrong.is_empty(), "{} failures. The smallest:\n{shown:#?}", wrong.len());
    assert!(several > 2_000 && leading > 1_000, "the texts must be cut, and start with white space: {several} {leading}");
}
