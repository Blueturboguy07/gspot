//! The correctness engine: Harper lints mapped onto Grammarly's four outcome
//! categories, plus small rule-based Delivery/Engagement passes.

use crate::textmap::TextMap;
use harper_core::linting::{LintGroup, LintKind, Linter, Suggestion};
use harper_core::spell::{Dictionary, FstDictionary};
use harper_core::{Dialect, Document};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Correctness,
    Clarity,
    Engagement,
    Delivery,
}

impl Category {
    pub fn color(&self) -> &'static str {
        match self {
            Category::Correctness => "#ff7a74",
            Category::Clarity => "#7d99f0",
            Category::Engagement => "#2cc9b6",
            Category::Delivery => "#a598f0",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub category: Category,
    pub kind: String,
    pub title: String,
    pub message: String,
    /// char offsets
    pub start: usize,
    pub end: usize,
    /// UTF-16 offsets (what AX wants)
    pub u16_start: usize,
    pub u16_end: usize,
    pub original: String,
    pub suggestions: Vec<String>,
    pub priority: u8,
    /// Stable across edits elsewhere in the document: hash(kind, original, first suggestion).
    pub stable_hash: u64,
}

/// Harper rules that judge style, not mistakes: they censor ("fuck" → "****"), spell out
/// shorthands, or point at a word with nothing to offer.
const RULES_OFF: &[&str] = &["AvoidCurses", "AvoidContractions", "BoringWords", "Hedging", "SpelledNumbers", "ExpandTimeShorthands", "ExpandMemoryShorthands", "ExpandPeople"];

/// Chat words and modern words the dictionary lacks: not misspelled, not in need of a capital.
const KNOWN_WORDS: &[&str] = &[
    "lol", "lmao", "lmfao", "ngl", "tbh", "idk", "imo", "btw", "omg", "wtf", "rn", "fr", "smh", "ty", "np", "nvm", "haha", "hahaha", "hmm", "nah", "yep", "yeah", "gonna", "wanna", "gotta", "kinda", "yall", "signup",
    "signups", "cofounder", "cofounders", "publik",
];

/// The small words people type backwards.
const SHORT_WORDS: &[&str] = &["to", "of", "is", "it", "in", "on", "at", "as", "an", "be", "by", "do", "he", "if", "my", "or", "so", "we", "the", "and", "for", "you", "was", "but", "not", "are", "can"];

/// Edit distance with adjacent swaps as one edit ("ot" → "to" is 1), case ignored.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let sub = d[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// The same letters with two neighbours swapped: the most common typing slip.
fn swapped(a: &str, b: &str) -> bool {
    a.chars().count() == b.chars().count() && edits(a, b) == 1 && {
        let sort = |s: &str| {
            let mut v: Vec<char> = s.to_lowercase().chars().collect();
            v.sort_unstable();
            v
        };
        sort(a) == sort(b)
    }
}

fn titlecase(w: &str) -> bool {
    let mut cs = w.chars();
    cs.next().map(|c| c.is_uppercase()).unwrap_or(false) && w.chars().count() > 1 && cs.all(|c| !c.is_uppercase())
}

/// A capital inside a sentence marks a name ("Priya", "Globex"), not a typo.
fn inside_sentence(source: &[char], start: usize) -> bool {
    let before = source[..start].iter().rev().take_while(|c| **c != '\n').find(|c| !c.is_whitespace() && !matches!(c, '"' | '“' | '‘' | '\'' | '('));
    before.map(|c| !matches!(c, '.' | '!' | '?' | ':' | '•' | '-' | '*')).unwrap_or(false)
}

/// Harper's suggestion for one word, put right: None = there is no mistake here.
fn word_fixes(kind: LintKind, source: &[char], start: usize, original: &str, mut fixes: Vec<String>) -> Option<Vec<String>> {
    let low = original.to_lowercase();
    if !matches!(kind, LintKind::Spelling | LintKind::Typo | LintKind::Capitalization) {
        return Some(fixes);
    }
    if KNOWN_WORDS.contains(&low.as_str()) {
        return None;
    }
    if kind == LintKind::Capitalization {
        // "Sam" → "SAM": a name that is also an acronym.
        let shout = fixes.first().map(|f| f.chars().count() > 1 && f.chars().all(|c| c.is_uppercase())).unwrap_or(false);
        return if titlecase(original) && shout { None } else { Some(fixes) };
    }
    if low == "im" {
        return Some(vec!["I'm".into()]);
    }
    if titlecase(original) {
        // One slip from a name ("Wendesday"), or a long word one slip from an everyday one ("the Goverment"):
        // a typo. A short word one slip from an everyday one ("Globex") is a name itself.
        let letters = original.chars().count();
        let close = fixes.first().map(|f| edits(original, f) == 1 && (letters >= 8 || (letters >= 5 && !FstDictionary::curated().contains_exact_word_str(&f.to_lowercase())))).unwrap_or(false);
        let named_elsewhere = || {
            let w: Vec<char> = original.chars().collect();
            source.windows(w.len()).enumerate().any(|(i, x)| i != start && x == w.as_slice() && inside_sentence(source, i))
        };
        if (inside_sentence(source, start) && !close) || (!inside_sentence(source, start) && named_elsewhere()) {
            return None;
        }
    }
    if let Some(i) = fixes.iter().position(|f| swapped(original, f)) {
        let f = fixes.remove(i);
        fixes.insert(0, f);
    } else if let Some(w) = SHORT_WORDS.iter().find(|w| original == low && swapped(original, w)) {
        // Harper offers "out" for "ot", never "to".
        fixes.insert(0, w.to_string());
    }
    Some(fixes)
}

pub struct Engine {
    group: LintGroup,
}

impl Engine {
    pub fn new() -> Self {
        let mut group = LintGroup::new_curated(FstDictionary::curated(), Dialect::American);
        for rule in RULES_OFF {
            group.config.set_rule_enabled(rule, false);
        }
        Engine { group }
    }

    pub fn check(&mut self, text: &str) -> Vec<Alert> {
        let map = TextMap::new(text);
        let doc = Document::new_plain_english_curated(text);
        let source = doc.get_source();
        let lints = self.group.lint(&doc);
        let mut out: Vec<Alert> = Vec::with_capacity(lints.len());
        for lint in lints {
            let start = lint.span.start.min(source.len());
            let end = lint.span.end.min(source.len()).max(start);
            if end == start {
                continue;
            }
            let original: String = source[start..end].iter().collect();
            let mut suggestions: Vec<String> = Vec::new();
            for s in &lint.suggestions {
                match s {
                    Suggestion::ReplaceWith(chars) => suggestions.push(chars.iter().collect()),
                    Suggestion::Remove => suggestions.push(String::new()),
                    Suggestion::InsertAfter(chars) => {
                        let mut v = original.clone();
                        v.extend(chars.iter());
                        suggestions.push(v)
                    }
                    #[allow(unreachable_patterns)]
                    _ => {}
                }
            }
            suggestions.dedup();
            let kind = lint.lint_kind;
            let Some(mut suggestions) = word_fixes(kind, source, start, &original, suggestions) else { continue };
            let (mut start, mut end, mut original) = (start, end, original);
            // Harper only measures the long sentence. Offer the lossless split at its middle
            // joint, on the joint's own words (", and it" → ". It"); with no joint there is
            // nothing to offer, and a sentence-long underline that only complains helps nobody.
            if matches!(kind, LintKind::Readability) && suggestions.is_empty() {
                let cut = crate::features::spotcheck::plain_split(&original).and_then(|s| crate::features::spotcheck::narrow(&original, &s));
                let Some((a, b, new)) = cut else { continue };
                end = start + b;
                start += a;
                original = source[start..end].iter().collect();
                suggestions.push(new);
            }
            let category = category_for(kind);
            let title = title_for(kind, &original, suggestions.first().map(|s| s.as_str()), &lint.message);
            let message = if matches!(kind, LintKind::Readability) {
                format!("{} Two sentences read faster. The split keeps every word.", lint.message.trim())
            } else {
                lint.message.clone()
            };
            let stable_hash = stable_hash(&kind.to_string(), &original, suggestions.first().map(|s| s.as_str()));
            let id = format!("{:x}-{}", stable_hash, start);
            out.push(Alert {
                id,
                category,
                kind: kind.to_string(),
                title,
                message,
                start,
                end,
                u16_start: map.char_to_utf16(start),
                u16_end: map.char_to_utf16(end),
                original,
                suggestions,
                priority: lint.priority,
                stable_hash,
            });
        }
        out.extend(wordy_rules(text, &map));
        out.extend(delivery_rules(text, &map));
        out.extend(engagement_rules(text, &map));
        // Remove overlapping duplicates (keep the first, higher-priority entry).
        out.sort_by(|a, b| a.start.cmp(&b.start).then(a.priority.cmp(&b.priority)));
        let mut kept: Vec<Alert> = Vec::with_capacity(out.len());
        for a in out {
            if let Some(last) = kept.last() {
                if a.start < last.end && a.category == last.category {
                    continue;
                }
            }
            kept.push(a);
        }
        kept
    }
}

pub fn stable_hash(kind: &str, original: &str, suggestion: Option<&str>) -> u64 {
    let mut h = DefaultHasher::new();
    kind.hash(&mut h);
    original.to_lowercase().hash(&mut h);
    suggestion.unwrap_or("").hash(&mut h);
    h.finish()
}

pub fn category_for(kind: LintKind) -> Category {
    match kind {
        LintKind::Spelling
        | LintKind::Typo
        | LintKind::Capitalization
        | LintKind::Punctuation
        | LintKind::Grammar
        | LintKind::Agreement
        | LintKind::BoundaryError
        | LintKind::Malapropism
        | LintKind::Eggcorn
        | LintKind::Usage
        | LintKind::Nonstandard
        | LintKind::WordOrder
        | LintKind::Regionalism
        | LintKind::Formatting => Category::Correctness,
        LintKind::Readability | LintKind::Redundancy | LintKind::Repetition | LintKind::WordChoice | LintKind::Style | LintKind::Miscellaneous => {
            Category::Clarity
        }
        LintKind::Enhancement => Category::Engagement,
        #[allow(unreachable_patterns)]
        _ => Category::Clarity,
    }
}

pub fn title_for(kind: LintKind, original: &str, suggestion: Option<&str>, message: &str) -> String {
    let sugg = suggestion.unwrap_or("");
    match kind {
        LintKind::Spelling | LintKind::Typo => "Correct your spelling".into(),
        LintKind::Capitalization => {
            if original.chars().next().map(|c| c.is_lowercase()).unwrap_or(false) && sugg.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
                "Capitalize the word".into()
            } else {
                "Fix capitalization".into()
            }
        }
        LintKind::Punctuation => {
            let o_commas = original.matches(',').count();
            let s_commas = sugg.matches(',').count();
            if s_commas > o_commas {
                "Add a comma".into()
            } else if s_commas < o_commas {
                "Remove the comma".into()
            } else if sugg.ends_with('.') && !original.ends_with('.') {
                "Add a period".into()
            } else if sugg.contains('\'') && !original.contains('\'') {
                "Add an apostrophe".into()
            } else {
                "Punctuation problem".into()
            }
        }
        LintKind::Grammar => "Correct the grammar".into(),
        LintKind::Agreement => "Fix subject-verb agreement".into(),
        LintKind::BoundaryError => "Fix the word boundary".into(),
        LintKind::Malapropism | LintKind::Eggcorn => "Use the right word".into(),
        LintKind::Usage | LintKind::Nonstandard => "Fix nonstandard usage".into(),
        LintKind::WordOrder => "Fix the word order".into(),
        LintKind::Regionalism => "Use the American spelling".into(),
        LintKind::Formatting => "Fix formatting".into(),
        LintKind::Readability => "Split the long sentence".into(),
        LintKind::Redundancy => "Remove redundancy".into(),
        LintKind::Repetition => "Avoid repetition".into(),
        LintKind::WordChoice => "Change the wording".into(),
        LintKind::Style => "Rephrase for clarity".into(),
        LintKind::Enhancement => "Make it more engaging".into(),
        LintKind::Miscellaneous => {
            let m = message.trim_end_matches('.');
            if m.len() < 40 {
                m.to_string()
            } else {
                "Review this".into()
            }
        }
        #[allow(unreachable_patterns)]
        _ => "Review this".into(),
    }
}

struct Rule {
    re: Regex,
    title: &'static str,
    message: &'static str,
    replacement: Option<&'static str>,
}

fn delivery_rule_set() -> &'static Vec<Rule> {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mk = |pat: &str, title: &'static str, message: &'static str, replacement: Option<&'static str>| Rule {
            re: Regex::new(pat).expect("delivery regex"),
            title,
            message,
            replacement,
        };
        vec![
            mk(r"(?i)\bI (?:just )?think (?:that )?", "Sound more confident", "Hedging words like “I think” can make your statement sound uncertain. Consider stating it directly.", Some("")),
            mk(r"(?i)\bI feel like ", "Sound more confident", "“I feel like” softens your point. Readers trust a direct claim more.", Some("")),
            mk(r"(?i)\b(?:kind of|sort of) ", "Remove the hedge", "“Kind of” and “sort of” weaken your delivery.", Some("")),
            mk(r"(?i)\bjust ", "Remove the filler", "“Just” often adds nothing. Removing it makes the sentence more assertive.", Some("")),
            mk(r"(?i)\bactually ", "Remove the filler", "“Actually” can sound dismissive or unsure.", Some("")),
            mk(r"(?i)\bbasically ", "Remove the filler", "“Basically” is a filler word that weakens delivery.", Some("")),
            mk(r"(?i)\breally ", "Choose a stronger word", "“Really” is a weak intensifier.", Some("")),
            mk(r"!{2,}", "Tone down the punctuation", "Multiple exclamation marks can read as unprofessional.", Some("!")),
            mk(r"(?i)\bsorry to bother you\b", "Sound more confident", "Apologizing before asking undermines your request.", None),
        ]
    })
}

/// Wordy phrases, each underlined on its own words ("in order to" → "to").
fn wordy_rules(text: &str, map: &TextMap) -> Vec<Alert> {
    crate::features::spotcheck::wordy_phrases(text)
        .into_iter()
        .map(|p| {
            let stable = stable_hash("Wordy", &p.original, Some(&p.plain));
            Alert {
                id: format!("{:x}-{}", stable, p.start),
                category: Category::Clarity,
                kind: "Wordy".into(),
                title: "Make it concise".into(),
                message: "Fewer words say the same thing.".into(),
                start: p.start,
                end: p.end,
                u16_start: map.char_to_utf16(p.start),
                u16_end: map.char_to_utf16(p.end),
                original: p.original,
                suggestions: vec![p.plain],
                priority: 140,
                stable_hash: stable,
            }
        })
        .collect()
}

/// One "just" or "I think" is how people write. Two or more softeners in one sentence
/// bury the point, and only then is it worth a word; never in casual writing.
fn delivery_rules(text: &str, map: &TextMap) -> Vec<Alert> {
    let mut out = Vec::new();
    let chars_prefix = char_prefix(text);
    let sents = crate::features::spotcheck::split_sentences(text);
    let sentence_of = |at: usize| sents.iter().position(|s| s.start <= at && at < s.end);
    let mut softeners: std::collections::HashMap<usize, usize> = Default::default();
    for rule in delivery_rule_set().iter().filter(|r| r.replacement == Some("")) {
        for m in rule.re.find_iter(text) {
            if let Some(k) = sentence_of(chars_prefix[m.start()]) {
                *softeners.entry(k).or_default() += 1;
            }
        }
    }
    for rule in delivery_rule_set() {
        for m in rule.re.find_iter(text) {
            let (bs, be) = (m.start(), m.end());
            let start = chars_prefix[bs];
            let end = chars_prefix[be];
            let Some(k) = sentence_of(start) else { continue };
            if crate::features::spotcheck::casual_voice(&sents[k].text) || (rule.replacement == Some("") && softeners.get(&k).copied().unwrap_or(0) < 2) {
                continue;
            }
            let original = m.as_str().to_string();
            let suggestions: Vec<String> = rule.replacement.map(|r| vec![r.to_string()]).unwrap_or_default();
            let stable = stable_hash("Delivery", original.trim(), suggestions.first().map(|s| s.as_str()));
            out.push(Alert {
                id: format!("{:x}-{}", stable, start),
                category: Category::Delivery,
                kind: "Delivery".into(),
                title: rule.title.into(),
                message: rule.message.into(),
                start,
                end,
                u16_start: map.char_to_utf16(start),
                u16_end: map.char_to_utf16(end),
                original,
                suggestions,
                priority: 200,
                stable_hash: stable,
            });
        }
    }
    out
}

fn engagement_rules(text: &str, map: &TextMap) -> Vec<Alert> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\b(good|bad|nice|big|small|thing|things|stuff)\b").unwrap());
    let chars_prefix = char_prefix(text);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for m in re.find_iter(text) {
        let word = m.as_str().to_lowercase();
        if !seen.insert(word.clone()) {
            continue; // one engagement note per overused word
        }
        let count = re.find_iter(text).filter(|x| x.as_str().eq_ignore_ascii_case(&word)).count();
        if count < 4 {
            continue;
        }
        let start = chars_prefix[m.start()];
        let end = chars_prefix[m.end()];
        let stable = stable_hash("Engagement", &word, None);
        out.push(Alert {
            id: format!("{:x}-{}", stable, start),
            category: Category::Engagement,
            kind: "Engagement".into(),
            title: "Choose a more vivid word".into(),
            message: format!("“{}” appears {} times. A more specific word keeps readers engaged.", word, count),
            start,
            end,
            u16_start: map.char_to_utf16(start),
            u16_end: map.char_to_utf16(end),
            original: m.as_str().to_string(),
            suggestions: vec![],
            priority: 220,
            stable_hash: stable,
        });
    }
    out
}

/// byte offset → char index table (len = bytes + 1)
fn char_prefix(text: &str) -> Vec<usize> {
    let mut v = vec![0usize; text.len() + 1];
    let mut ci = 0;
    let mut last = 0;
    for (bi, _) in text.char_indices() {
        for b in last..=bi {
            v[b] = ci;
        }
        last = bi + 1;
        ci += 1;
    }
    for b in last..=text.len() {
        v[b] = ci;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str) -> Vec<Alert> {
        let alerts = Engine::new().check(text);
        for a in &alerts {
            assert_eq!(crate::textmap::slice_utf16(text, a.u16_start, a.u16_end), a.original, "offsets of {}", a.title);
        }
        alerts
    }
    fn pairs(text: &str) -> Vec<(String, String)> {
        check(text).into_iter().map(|a| (a.original, a.suggestions.first().cloned().unwrap_or_else(|| "(none)".into()))).collect()
    }
    fn accept(text: &str, a: &Alert) -> String {
        crate::textmap::splice_utf16(text, a.u16_start, a.u16_end - a.u16_start, &a.suggestions[0])
    }

    #[test]
    fn a_long_sentence_is_split_at_its_joint_and_only_the_joint_is_underlined() {
        let text = "The committee reviewed the three proposals on Tuesday and asked each team for a revised budget by Friday, and it plans to announce the winner at the all-hands meeting on the first of March, which gives everyone time to prepare their slides and book travel.";
        let alerts = check(text);
        let a = alerts.iter().find(|a| a.kind == "Readability").expect("Harper flags a 45-word sentence");
        assert_eq!((a.title.as_str(), a.category), ("Split the long sentence", Category::Clarity));
        assert_eq!((a.original.as_str(), a.suggestions[0].as_str()), ("Friday, and it", "Friday. It"));
        let after = accept(text, a);
        assert!(after.contains("by Friday. It plans to announce"), "{after}");
        assert_eq!(crate::features::spotcheck::content_loss(text, &after).0, 0, "nothing removed");
        // No joint, or only one that would leave half a sentence: nothing to offer, so nothing to see.
        let flat = "The committee reviewed the three proposals on Tuesday then asked each team for a revised budget by Friday then planned to announce the winner at the all-hands meeting on the first of March which gives everyone time to prepare slides and book travel.";
        assert!(check(flat).iter().all(|a| a.kind != "Readability"));
        let half = "Because the venue had to be booked six months ahead and the caterer needed a final headcount and the speakers could only confirm after their visa interviews, but the sponsors still wanted a date before the end of the quarter so the date moved to May 14.";
        assert!(check(half).iter().all(|a| a.kind != "Readability"));
    }

    #[test]
    fn wordy_phrases_are_underlined_on_their_own_words() {
        let text = "I am writing in order to let you know that the office will be closed on Monday. Due to the fact that the building is being repaired, the parking lot will also be closed. In the event that you need your laptop, please pick it up prior to Friday.";
        let blue: Vec<Alert> = check(text).into_iter().filter(|a| a.category == Category::Clarity).collect();
        let got: Vec<(&str, &str)> = blue.iter().map(|a| (a.original.as_str(), a.suggestions[0].as_str())).collect();
        assert_eq!(got, vec![("in order to", "to"), ("Due to the fact that", "Because"), ("In the event that", "If"), ("prior to", "before")]);
        assert_eq!(pairs("It is important to note that attendance is mandatory."), vec![("It is important to note that attendance".to_string(), "Attendance".to_string())]);
        assert_eq!(pairs("The majority of people voted, and the majority of the votes were early."), vec![("The majority of".to_string(), "Most".to_string()), ("the majority of".to_string(), "most of".to_string())]);
        assert!(pairs("She wrote, \"in order to win, we wait,\" and left.").is_empty(), "a quotation is not ours to edit");
    }

    #[test]
    fn names_chat_words_and_swearing_are_not_mistakes() {
        for ok in ["Best,\nSam", "We had a small issue, but Priya found the cause.", "We signed two new customers, Acme and Globex.", "I pulled out of school and shut the fuck up.", "This week was rough lol.", "We had 400 signups in the first hour."] {
            assert!(pairs(ok).is_empty(), "{ok}: {:?}", pairs(ok));
        }
        assert!(pairs("Priya sent it. We thanked Priya.").is_empty(), "a name seen inside a sentence is a name at the start too");
        // Real slips still count, a misspelled weekday included.
        assert!(pairs("We met on Wendesday at noon.").contains(&("Wendesday".into(), "Wednesday".into())));
        assert!(pairs("We wrote to the Goverment about it.").contains(&("Goverment".into(), "Government".into())), "{:?}", pairs("We wrote to the Goverment about it."));
        assert!(pairs("Teh end is near.").contains(&("Teh".into(), "The".into())));
        assert!(pairs("I was no closer ot my goals.").contains(&("ot".into(), "to".into())), "{:?}", pairs("I was no closer ot my goals."));
        assert!(pairs("Now im keeping it open.").contains(&("im".into(), "I'm".into())));
    }

    #[test]
    fn one_softener_is_fine_and_notes_without_a_fix_are_rare() {
        for ok in ["I think it's in good shape.", "I just have two small questions about the budget.", "It is working really well so far.", "I remember how very still he stood beside me.", "yeah i just think it's kind of a lot"] {
            assert!(check(ok).iter().all(|a| !matches!(a.category, Category::Delivery | Category::Engagement)), "{ok}: {:?}", pairs(ok));
        }
        assert!(check("We got good photos and got two things done. It was good.").iter().all(|a| a.category != Category::Engagement));
    }

    #[test]
    fn harper_finds_a_misspelling_with_a_suggestion() {
        let mut e = Engine::new();
        let alerts = e.check("This is an test of teh engine.");
        let teh = alerts.iter().find(|a| a.original == "teh").expect("teh flagged");
        assert_eq!(teh.category, Category::Correctness);
        assert!(teh.suggestions.iter().any(|s| s == "the"), "{:?}", teh.suggestions);
        assert_eq!(teh.title, "Correct your spelling");
        // char offsets and utf16 offsets agree for ASCII
        assert_eq!((teh.start, teh.end), (teh.u16_start, teh.u16_end));
        assert_eq!(&"This is an test of teh engine."[teh.start..teh.end], "teh");
    }

    #[test]
    fn utf16_offsets_follow_emoji() {
        let mut e = Engine::new();
        let text = "😀😀 I has teh cat.";
        let alerts = e.check(text);
        let teh = alerts.iter().find(|a| a.original == "teh").expect("teh flagged");
        // two emoji = 2 chars but 4 utf16 units
        assert_eq!(teh.u16_start, teh.start + 2);
        assert_eq!(crate::textmap::slice_utf16(text, teh.u16_start, teh.u16_end), "teh");
    }

    #[test]
    fn delivery_rules_flag_hedging() {
        let mut e = Engine::new();
        let alerts = e.check("I think that we should just ship it.");
        assert!(alerts.iter().any(|a| a.category == Category::Delivery && a.title == "Sound more confident"));
        assert!(alerts.iter().any(|a| a.category == Category::Delivery && a.original.trim() == "just"));
    }

    #[test]
    fn categories_cover_every_lint_kind() {
        for k in [LintKind::Spelling, LintKind::Readability, LintKind::Enhancement, LintKind::Punctuation] {
            let _ = category_for(k);
        }
        assert_eq!(category_for(LintKind::Spelling), Category::Correctness);
        assert_eq!(category_for(LintKind::Readability), Category::Clarity);
        assert_eq!(category_for(LintKind::Enhancement), Category::Engagement);
    }

    #[test]
    fn clean_text_has_no_correctness_alerts() {
        let mut e = Engine::new();
        let alerts = e.check("The quick brown fox jumps over the lazy dog.");
        assert!(alerts.iter().all(|a| a.category != Category::Correctness), "{:?}", alerts);
    }

    #[test]
    fn real_sample_text_produces_alerts_without_panicking() {
        let text = "I took the biggest risk of my ENTIRE LIFE.\n\nbut to make you understand, i have to take you back, to exactly 42 days ago.\n\nthe last day to withdraw from classes. Up til this point I had been working on publik after going viral over the summer for cloning apps, i wasnt getting me any closer ot my goals.\n\nI pulled out of school, and shut the fuck up. I didnt tell my family, not my friends, and not my peers. I had very little money.\n\nI lived in an apartment with a blanket over the window to block out the light cycle, watching people around me go to class while I sent thousands of emils. It didnt feel great.\n\nThen after thousands of similar emails had gone into the void, a founder replied. We got on a call and by the next day the deal was done. We raised over half a million dollars to kill slop companies.\n\nI think that I will be able to lead yall into a future where software is free and im keeping it accessible. SUBSCRIPTIONS, im coming after each and every one of you.";
        let mut e = Engine::new();
        let alerts = e.check(text);
        let originals: Vec<&str> = alerts.iter().map(|a| a.original.as_str()).collect();
        assert!(alerts.len() >= 8, "expected many alerts, got {:?}", originals);
        assert!(originals.iter().any(|o| *o == "emils" || *o == "didnt" || *o == "wasnt"), "{:?}", originals);
        for a in &alerts {
            assert_eq!(crate::textmap::slice_utf16(text, a.u16_start, a.u16_end), a.original, "offsets must round-trip for {}", a.title);
        }
    }
}
