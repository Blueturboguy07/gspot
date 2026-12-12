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
    } else if let Some(d) = doubled_letter_fix(original, &fixes) {
        // Harper offers "mi spelled" for "mispelled", "misled" for "mispeled", "writhing" for "writting".
        fixes.retain(|f| !f.eq_ignore_ascii_case(&d));
        fixes.insert(0, d);
    }
    Some(fixes)
}

fn is_swear(w: &str) -> bool {
    FstDictionary::curated().get_word_metadata_str(&w.to_lowercase()).map(|m| m.is_swear()).unwrap_or(false)
}

/// The most common misspelling: one letter typed twice, or once where it doubles ("mispelled",
/// "writting", "adress"), at most two of them. Words of six letters or more ("noone" is "no one",
/// not "none"). One clear dictionary word, or the one Harper also offers; None when unclear.
fn doubled_letter_fix(original: &str, fixes: &[String]) -> Option<String> {
    let low = original.to_lowercase();
    if low.chars().count() < 6 || !low.chars().all(char::is_alphabetic) {
        return None;
    }
    let dict = FstDictionary::curated();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(low.clone());
    let mut frontier = vec![low];
    for _ in 0..2 {
        let mut next: Vec<String> = Vec::new();
        for w in &frontier {
            let cs: Vec<char> = w.chars().collect();
            for k in 0..cs.len() {
                let mut d = cs.clone();
                d.insert(k, cs[k]);
                next.push(d.into_iter().collect());
                if k + 1 < cs.len() && cs[k + 1] == cs[k] {
                    let mut u = cs.clone();
                    u.remove(k);
                    next.push(u.into_iter().collect());
                }
            }
        }
        next.retain(|w| seen.insert(w.clone()));
        let mut hits: Vec<&String> = next.iter().filter(|w| dict.contains_exact_word_str(w) && !is_swear(w)).collect();
        hits.sort();
        hits.dedup();
        let pick = match hits.as_slice() {
            [] => None,
            [one] => Some(one.to_string()),
            many => fixes.iter().map(|f| f.to_lowercase()).find(|f| many.iter().any(|h| h.as_str() == f.as_str())),
        };
        if let Some(p) = pick {
            let upper = original.chars().next().map(char::is_uppercase).unwrap_or(false);
            let mut cs = p.chars();
            return Some(if upper { cs.next().map(|f| f.to_uppercase().collect::<String>() + cs.as_str()).unwrap_or_default() } else { p });
        }
        if !hits.is_empty() {
            return None;
        }
        frontier = next;
    }
    None
}

/// Drop choices that make the sentence wrong or rude (blind test #19): a possessive for a plain
/// typo ("dicuss" → "discus's"), a swear word ("dick's"), "There's" before "is" ("There's is").
fn clean_suggestions(kind: LintKind, source: &[char], end: usize, original: &str, fixes: &mut Vec<String>) {
    let spelling = matches!(kind, LintKind::Spelling | LintKind::Typo);
    let next: String = source[end.min(source.len())..].iter().skip_while(|c| c.is_whitespace()).take_while(|c| c.is_alphanumeric() || matches!(c, '\'' | '’')).collect::<String>().to_lowercase();
    // Not "been" or "had": "It's been", "It's had" are right.
    let be_next = matches!(next.as_str(), "is" | "are" | "was" | "were" | "am" | "has" | "have" | "be");
    let typed_apostrophe = original.contains(['\'', '’']);
    let swear_typed = is_swear(original);
    let mut seen = std::collections::HashSet::new();
    fixes.retain_mut(|f| {
        if !original.ends_with(char::is_whitespace) {
            let keep = f.trim_end().len();
            f.truncate(keep); // Harper's "They're " would leave two spaces
        }
        let possessive = f.ends_with("'s") || f.ends_with("’s");
        let keep = !(possessive && be_next)
            && !(spelling && possessive && !typed_apostrophe && f.replace(['\'', '’'], "").to_lowercase() != original.to_lowercase())
            && !(spelling && !swear_typed && is_swear(f.as_str()));
        keep && seen.insert(f.clone())
    });
}

/// Harper rules whose finds are plain mistakes ("need too fix", "could of"), shown in red,
/// whatever kind Harper gives them.
const CORRECTNESS_RULES: &[&str] = &["ToTwoToo", "ModalOf", "NounVerbConfusion", "Everyday", "ThenThan", "AnA"];

/// Harper rules that swap one word for another: the card says which, in plain words.
const SWAP_RULES: &[&str] = &[
    "ToTwoToo", "TheirToThere", "ThereToTheir", "TheirToTheyre", "ItsContraction", "ItsPossessive", "ThenThan", "NounVerbConfusion", "ToLoseTooLoose", "AnA", "ModalOf", "Everyday", "PronounVerbAgreement",
    "PronounInflectionBe",
];

/// The card's message without Harper's backticks and grammar terms (blind test #17):
/// "Use “to” here, not “too”." instead of "Use the infinitive marker `to` here instead of the adverb `too`, ...".
fn plain_message(rule: &str, original: &str, suggestion: Option<&str>, message: &str) -> String {
    match suggestion {
        Some(s) if !s.is_empty() && SWAP_RULES.contains(&rule) => format!("Use “{s}” here, not “{original}”."),
        Some(s) if matches!(rule, "SpellCheck" | "SplitWords") && !s.contains(char::is_whitespace) => "This word looks misspelled.".into(),
        _ => plain_quotes(message),
    }
}

/// `to` → “to”.
fn plain_quotes(message: &str) -> String {
    let mut open = true;
    message
        .chars()
        .map(|c| {
            if c != '`' {
                return c;
            }
            open = !open;
            if open {
                '”'
            } else {
                '“'
            }
        })
        .collect()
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
        // The same lints, in the same order, as `self.group.lint(&doc)`, with each rule's name.
        let lints: Vec<_> = self.group.organized_lints(&doc).into_iter().flat_map(|(rule, lints)| lints.into_iter().map(move |l| (rule.clone(), l))).collect();
        let mut out: Vec<Alert> = Vec::with_capacity(lints.len());
        let mut fixes = crate::rules::Fixes::new();
        for (rule, lint) in lints {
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
            clean_suggestions(kind, source, end, &original, &mut suggestions);
            if matches!(kind, LintKind::Spelling | LintKind::Typo) && !original.contains(char::is_whitespace) {
                if let Some(f) = suggestions.first() {
                    fixes.insert(start, (end, f.clone()));
                }
            }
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
            let plain_mistake = CORRECTNESS_RULES.contains(&rule.as_str());
            let category = if plain_mistake { Category::Correctness } else { category_for(kind) };
            let title = if plain_mistake && matches!(kind, LintKind::WordChoice | LintKind::Miscellaneous) {
                "Use the right word".to_string()
            } else {
                title_for(kind, &original, suggestions.first().map(|s| s.as_str()), &lint.message)
            };
            let message = if matches!(kind, LintKind::Readability) {
                format!("{} Two sentences read faster. The split keeps every word.", plain_quotes(lint.message.trim()))
            } else {
                plain_message(&rule, &original, suggestions.first().map(|s| s.as_str()), &lint.message)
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
        out.extend(crate::rules::check(text, &map, &fixes));
        out.extend(wordy_rules(text, &map));
        out.extend(delivery_rules(text, &map));
        out.extend(engagement_rules(text, &map));
        // Remove overlapping duplicates (keep the first, higher-priority entry).
        // At the same start a rule alert (priority 8) wins over Harper's ("Their is" over "Their").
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
pub(crate) fn char_prefix(text: &str) -> Vec<usize> {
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

    // ------------------------------------------------ rules.rs and the blind test (round 2)

    const BLIND_TEXT: &str = "I recieved you're email yesterday and I definately want to dicuss it farther. Their is two things we need too fix.";

    /// The text after the first suggestion of every alert is accepted, from the end to the start.
    fn accept_all(text: &str) -> String {
        let mut alerts = check(text);
        alerts.sort_by(|a, b| b.u16_start.cmp(&a.u16_start));
        let mut out = text.to_string();
        let mut limit = usize::MAX;
        for a in &alerts {
            if a.suggestions.is_empty() || a.u16_end > limit {
                continue;
            }
            out = accept(&out, a);
            limit = a.u16_start;
        }
        out
    }

    #[test]
    fn the_blind_test_text_comes_out_right() {
        assert_eq!(accept_all(BLIND_TEXT), "I received your email yesterday and I definitely want to discuss it further. There are two things we need to fix.", "{:?}", pairs(BLIND_TEXT));
        let got = pairs(BLIND_TEXT);
        for (o, s) in [("recieved", "received"), ("you're", "your"), ("definately", "definitely"), ("dicuss", "discuss"), ("farther", "further"), ("Their is", "There are"), ("too", "to")] {
            assert!(got.contains(&(o.to_string(), s.to_string())), "{o} -> {s} in {got:?}");
        }
        assert!(check(BLIND_TEXT).iter().all(|a| a.category == Category::Correctness), "{got:?}");
        // After GSpot's own fix "Their" -> "There" the sentence still needs "are".
        assert_eq!(pairs("There is two things we need to fix."), vec![("There is".to_string(), "There are".to_string())]);
        assert_eq!(pairs("There's two things we need to fix."), vec![("There's".to_string(), "There are".to_string())]);
        let line = "Me and him goes to class everyday, its to early for me.";
        assert_eq!(accept_all(line), "He and I go to class every day, it's too early for me.", "{:?}", pairs(line));
        assert!(check(line).iter().all(|a| a.category == Category::Correctness), "{:?}", pairs(line));
    }

    /// (rule kind, text, words underlined, first suggestion)
    const RULE_FINDS: &[(&str, &str, &str, &str)] = &[
        ("ThereAre", "Their is two things we need to fix.", "Their is", "There are"),
        ("ThereAre", "There is two things we need to fix.", "There is", "There are"),
        ("ThereAre", "There's two things we need to fix.", "There's", "There are"),
        ("ThereAre", "There was three people at the door.", "There was", "There were"),
        ("ThereAre", "I think there is several reasons for that.", "there is", "there are"),
        ("ThereAre", "There is many reasons to stay.", "There is", "There are"),
        ("ThereAre", "There's 3 issues with the build.", "There's", "There are"),
        ("ThereAre", "There is two big problems here.", "There is", "There are"),
        ("ThereAre", "There is two of us now.", "There is", "There are"),
        ("ThereAre", "Honestly, there's hundreds of them.", "there's", "there are"),
        ("ThereAre", "And their is two ways to do it.", "their is", "there are"),
        ("ThereTheyre", "There going home now.", "There", "They're"),
        ("ThereTheyre", "I think there coming tomorrow.", "there", "they're"),
        ("ThereTheyre", "There looking for you.", "There", "They're"),
        ("YourYoure", "Your welcome to join us.", "Your", "You're"),
        ("YourYoure", "Your going to love it.", "Your", "You're"),
        ("YourYoure", "Thanks! Your welcome.", "Your", "You're"),
        ("YourYoure", "Your not ready yet.", "Your", "You're"),
        ("YourYoure", "I know your trying to help.", "your", "you're"),
        ("YourYoure", "Your supposed to call first.", "Your", "You're"),
        ("YourYoure", "Your right.", "Your", "You're"),
        ("YourYoure", "Your the best.", "Your", "You're"),
        ("YourYoure", "Your gonna love it.", "Your", "You're"),
        ("YoureYour", "I received you're email yesterday.", "you're", "your"),
        ("YoureYour", "Thanks for you're help.", "you're", "your"),
        ("YoureYour", "What is you're name?", "you're", "your"),
        ("YoureYour", "How's you're mom doing?", "you're", "your"),
        ("YoureYour", "You're email was great.", "You're", "Your"),
        ("YoureYour", "Do you're own thing.", "you're", "your"),
        ("YoureYour", "I like you're idea.", "you're", "your"),
        ("YoureYour", "Is this in you're car?", "you're", "your"),
        ("YoureYour", "I need you're advice on this.", "you're", "your"),
        ("FurtherFarther", "I want to discuss it farther.", "farther", "further"),
        ("FurtherFarther", "We will look into it farther next week.", "farther", "further"),
        ("FurtherFarther", "Closed until farther notice.", "farther", "further"),
        ("FurtherFarther", "Please send farther details.", "farther", "further"),
        ("FurtherFarther", "Can you explain this farther?", "farther", "further"),
        ("FurtherFarther", "She wants to farther her career.", "farther", "further"),
        ("FurtherFarther", "We need to talk about this farther.", "farther", "further"),
        ("ItsToo", "Its to early for me.", "Its to", "It's too"),
        ("ItsToo", "I left because its to late.", "its to", "it's too"),
        ("ItsToo", "Its too late now.", "Its", "It's"),
        ("ToToo", "It's to early for this.", "to", "too"),
        ("ToToo", "That is to bad.", "to", "too"),
        ("ToToo", "I'm to tired to go.", "to", "too"),
        ("ToToo", "The room was way to small.", "to", "too"),
        ("ToToo", "It seems to expensive for us.", "to", "too"),
        ("ToToo", "It's just to much.", "to", "too"),
        ("ToToo", "The test was to hard.", "to", "too"),
        ("SubjectPronoun", "Me and him goes to class every day.", "Me and him goes", "He and I go"),
        ("SubjectPronoun", "Me and her went to the store.", "Me and her", "She and I"),
        ("SubjectPronoun", "Me and him are friends.", "Me and him", "He and I"),
        ("SubjectPronoun", "Him and me was late.", "Him and me was", "He and I were"),
        ("ThankYou", "Thanks you for the help.", "Thanks", "Thank"),
        ("SeenSaw", "I seen him yesterday.", "seen", "saw"),
        ("SeenSaw", "We seen it on TV.", "seen", "saw"),
        ("BetweenYouAndMe", "Between you and I, it was bad.", "I", "me"),
        ("BetweenYouAndMe", "This stays between him and I.", "I", "me"),
        ("BetweenYouAndMe", "It means a lot to you and I.", "I", "me"),
        ("PluralVerb", "The results is ready.", "is", "are"),
        ("PluralVerb", "My parents was happy.", "was", "were"),
        ("FewerLess", "Less people came than expected.", "Less", "Fewer"),
        ("FewerLess", "We had less mistakes this time.", "less", "fewer"),
        ("EveryoneIs", "Everyone are invited.", "are", "is"),
        ("EveryoneIs", "Everyone have their own opinion.", "have", "has"),
        ("EveryoneIs", "Everybody were there.", "were", "was"),
    ];

    /// Sentences no rule may flag: correct ones close to a rule's mistake, and a few slips the
    /// rules leave alone on purpose ("There's two hours left", "Life is to short").
    const RULE_CLEAN: &[&str] = &[
        "There is one thing we need to fix.", "There are two things we need to fix.", "There were three people.", "The store there is two blocks away.", "The house over there is two stories tall.",
        "There is two-thirds of a cake left.", "There's two hours left.", "There is 2 GB of space.", "There's a lot of people here.", "There is lots of time.", "Is there two of them?",
        "There is both good and bad news.", "There's some milk.", "There is no reason.", "Their house is big.", "They're going home.", "There being no objection, the motion passed.",
        "Is there going to be a party?", "There's going to be trouble.", "People out there going crazy.", "There goes my plan.", "There, going home now.", "I went there going fast.",
        "There is two dollars left.", "There's 10 minutes to go.", "You're welcome.", "You're right.", "You're home.", "You're family.", "You're friends with Sam.", "You're going to love it.",
        "You're a genius.", "You're not ready.", "Your welcome package is in the mail.", "Thanks for your welcome.", "Your welcome email went out.", "Turn to your right.", "On your right.",
        "Your right hand is cold.", "It's your doing.", "Your writing is great.", "Your going-away party was fun.", "Bring your A game.", "I think you're right.", "I know you're busy.",
        "I hope you're well.", "I see you're new here.", "I heard you're moving.", "I'm glad you're home.", "If you're sure, go ahead.", "You're toast.", "You're in trouble.",
        "You're part of the team.", "You're done.", "You're kind.", "You're fun.", "You're hired.", "You're it.", "You're next.", "You're up.", "You're welcome back anytime.",
        "It looks like you're ready.", "I love you're here.", "I can tell you're tired.", "When you're ready, call me.", "Now you're talking.", "You're the boss.", "You're my best friend.",
        "You're both right.", "You're all set.", "I'm surprised you're single.", "You're French.", "You're human.", "You're twenty.", "You're 21.", "You're history.", "You're team captain now.",
        "Your not knowing was a problem.", "Thanks for your not smoking.", "Your so-called friend left.", "your own thing", "You're owned.", "I got you're right.", "Let me know if you're free.",
        "I bet you're tired.", "Tell me when you're done.", "You're kidding.", "You're welcome, man.", "You're crazy.", "You're too kind.", "I said you're welcome.", "You're dead meat.",
        "Here's what you're missing.", "What you're seeing is normal.", "That's what you're for.", "We walked farther than we planned.", "The town is farther away.", "How much farther is it?",
        "She lives farther down the road.", "I can't walk any farther.", "They drove farther north.", "The farther side of the lake.", "He threw it farther.", "We went farther.",
        "She ran farther than him.", "The farther bank was steep.", "Let's discuss it further.", "We explored farther up the river.", "Push the boat farther out.", "Move it farther from the wall.",
        "Nothing could be farther from the truth.", "It's too early.", "Its color is too bright.", "The plan is to clean the house.", "The goal is to slow down.", "I want to go to bed early.",
        "I got to bed late.", "The plan is to fast for a day.", "We look to good governance.", "The trip is to early America.", "Way to go!", "The way to big savings is here.",
        "I have to leave early.", "It is to be expected.", "He came to early voting.", "This is to show that it works.", "The answer is to wait.", "I want to be early.", "We moved to high ground.",
        "I wrote to many people.", "The letters are to many people.", "Give it to me.", "Its to-do list is long.", "The dog wagged its tail too.", "It is due to bad weather.",
        "We went from bad to worse.", "He is to blame.", "Feel free to ask.", "I am going to sleep early.", "She is to marry him.", "This is to hard rock what jazz is to pop.",
        "He and I go to class.", "Me and him, we go way back.", "Me too.", "Me and my friends went out.", "Between me and him, it was fine.", "Him and I went.", "Thanks, you were great.",
        "Thank you for the help.", "I have seen him.", "Have you seen it?", "I've seen him.", "Where have you seen it?", "Are you seen by a doctor?", "You seen?", "I'm seen as a leader.",
        "Between you and me, it was bad.", "You and I should talk.", "I gave it to you and I left.", "This is for you and I hope you like it.", "He and I agree.", "The news is good.",
        "The series is over.", "One of the results is ready.", "The number of results is small.", "The United States is big.", "The lens is dirty.", "The bus is late.",
        "The glasses are on the table.", "The data is clear.", "The basics is all you need.", "Physics is hard.", "The means is not clear.", "The odds are good.", "This is the results page.",
        "The class is full.", "The process is slow.", "His success is clear.", "The address is wrong.", "Less than ten people came.", "I have less money.", "More or less people came.",
        "Use less water.", "No less people than last year.", "Less sales-driven teams win.", "It costs less.", "The less people know, the better.", "Less hours in the day.", "We have less time.",
        "I care less and less.", "Everyone is invited.", "Does everyone have a pen?", "Let everyone have a turn.", "Everyone have a great weekend!", "Everyone, are you ready?",
        "Did everyone get one?", "Everyone stand up!", "There waiting for us was a car.", "There coming down the road was a truck.", "There having been no objection, we left.",
        "There lying in the grass was a snake.", "I drift here and there trying to forget.", "Thank you for your hospitality and your welcome.", "We pay less sales tax now.",
        "I can't feed myself, still less pets.", "Farther, a light shone.", "It's to me that you should speak.", "He seems to like it.", "It's getting to be late.",
        "She looks to big brands for funding.", "The deadline was moved to late March.", "It doesn't amount to much.", "It went from good to bad and then worse.", "Life is to short for that.",
        "Did you get to bed early?", "Is your A/B test running?", "Your not-for-profit status is fine.", "I appreciate your welcome.", "It's like you're family.", "Don't forget you're human.",
        "Keep your cool.", "I get you're upset.", "I get you're tired.", "When you're done, call.", "We discussed it as we walked farther on.", "Talk farther away from the mic.",
        "The company lowered its too high prices.", "There is 365 days in a year.", "There's 24/7 support.", "There is 3D printing.", "The status is fine.", "The crisis is over.",
        "The campus is big.", "The congress is in session.", "I want everyone to have one.", "Everyone has their own opinion.",
    ];

    /// Every find of `kind` is underlined with its fix in red; no sentence of RULE_CLEAN gets one.
    fn rule_works(kind: &str) {
        let mut e = Engine::new();
        let finds: Vec<_> = RULE_FINDS.iter().filter(|f| f.0 == kind).collect();
        assert!(!finds.is_empty(), "{kind} has no cases");
        for (_, text, original, fix) in finds {
            let alerts = e.check(text);
            let a = alerts.iter().find(|a| a.original == *original).unwrap_or_else(|| panic!("{kind}: {text} gave {:?}", alerts.iter().map(|a| (&a.original, &a.suggestions)).collect::<Vec<_>>()));
            assert_eq!(a.suggestions.first().map(|s| s.as_str()), Some(*fix), "{text}");
            assert_eq!(a.category, Category::Correctness, "{text}");
            assert_eq!(crate::textmap::slice_utf16(text, a.u16_start, a.u16_end), a.original, "{text}");
            assert!(!a.message.contains('`') && !a.message.is_empty(), "{text}: {}", a.message);
        }
        for text in RULE_CLEAN {
            let wrong: Vec<(String, String)> = e.check(text).into_iter().filter(|a| a.kind == kind).map(|a| (a.original, a.suggestions.join("|"))).collect();
            assert!(wrong.is_empty(), "{kind} on a correct sentence: {text} {wrong:?}");
        }
    }

    #[test]
    fn rule_there_are() {
        rule_works("ThereAre");
    }
    #[test]
    fn rule_there_theyre() {
        rule_works("ThereTheyre");
    }
    #[test]
    fn rule_your_youre() {
        rule_works("YourYoure");
    }
    #[test]
    fn rule_youre_your() {
        rule_works("YoureYour");
    }
    #[test]
    fn rule_farther_further() {
        rule_works("FurtherFarther");
    }
    #[test]
    fn rule_its_too() {
        rule_works("ItsToo");
    }
    #[test]
    fn rule_to_too() {
        rule_works("ToToo");
    }
    #[test]
    fn rule_me_and_him() {
        rule_works("SubjectPronoun");
        // Casual writing keeps its "me and him".
        assert!(check("me and him goes to class.").iter().all(|a| a.kind != "SubjectPronoun"));
    }
    #[test]
    fn rule_thanks_you() {
        rule_works("ThankYou");
    }
    #[test]
    fn rule_seen_saw() {
        rule_works("SeenSaw");
    }
    #[test]
    fn rule_between_you_and_me() {
        rule_works("BetweenYouAndMe");
    }
    #[test]
    fn rule_plural_is() {
        rule_works("PluralVerb");
    }
    #[test]
    fn rule_less_fewer() {
        rule_works("FewerLess");
    }
    #[test]
    fn rule_everyone_is() {
        rule_works("EveryoneIs");
    }

    #[test]
    fn every_rule_kind_has_cases_and_quotes_are_left_alone() {
        for k in crate::rules::KINDS {
            assert!(RULE_FINDS.iter().any(|f| f.0 == *k), "{k}");
        }
        assert!(check("She said, \"Your welcome to join us,\" and left.").iter().all(|a| !crate::rules::KINDS.contains(&a.kind.as_str())));
    }

    #[test]
    fn rules_add_nothing_to_the_repo_corpora() {
        let mut e = Engine::new();
        for raw in [include_str!("../../tests/tuning/corpus.json"), include_str!("../../tests/tuning/everyday.json"), include_str!("../../tests/e2e/fixtures/spotcheck_corpus.json")] {
            let docs: Vec<serde_json::Value> = serde_json::from_str(raw).expect("corpus json");
            assert!(!docs.is_empty());
            for d in &docs {
                let text = d["text"].as_str().expect("text");
                let new: Vec<(String, String)> = e.check(text).into_iter().filter(|a| crate::rules::KINDS.contains(&a.kind.as_str())).map(|a| (a.original, a.suggestions.join("|"))).collect();
                assert!(new.is_empty(), "{}: {new:?}", d["name"]);
            }
        }
    }

    #[test]
    fn choices_that_make_the_sentence_wrong_or_rude_are_dropped() {
        // Blind test #19: "dick's" and "discus's" for "dicuss"; "There's" for "Their" before "is".
        let a = check("I want to dicuss it.").into_iter().find(|a| a.original == "dicuss").expect("dicuss");
        assert_eq!(a.suggestions[0], "discuss");
        assert!(a.suggestions.iter().all(|s| !s.contains('\'') && !s.contains("dick")), "{:?}", a.suggestions);
        let a = check(BLIND_TEXT).into_iter().find(|a| a.original == "dicuss").expect("dicuss in the blind text");
        assert!(a.suggestions.iter().all(|s| !s.contains('\'')), "{:?}", a.suggestions);
        let a = check("Their is a problem with the plan.").into_iter().find(|a| a.original == "Their").expect("Their");
        assert_eq!(a.suggestions[0], "There");
        assert!(a.suggestions.iter().all(|s| !s.ends_with("'s") && !s.ends_with(' ')), "{:?}", a.suggestions);
        // "It's been" and "It's had" are right, so "It's" stays there.
        let a = check("Its been a long week.").into_iter().find(|a| a.original == "Its").expect("Its");
        assert_eq!(a.suggestions[0], "It's");
    }

    #[test]
    fn card_messages_are_plain_and_too_for_to_is_a_mistake() {
        // Blind test #17: no backticks or grammar terms on the card; "need too fix" is red.
        let alerts = check(BLIND_TEXT);
        for a in &alerts {
            assert!(!a.message.contains('`'), "{}", a.message);
        }
        let too = alerts.iter().find(|a| a.original == "too").expect("too");
        assert_eq!((too.category, too.title.as_str(), too.message.as_str()), (Category::Correctness, "Use the right word", "Use “to” here, not “too”."));
        let a = check("Their house is big. I could of done it better.");
        let modal = a.iter().find(|a| a.original == "could of").expect("could of");
        assert_eq!((modal.category, modal.message.as_str()), (Category::Correctness, "Use “could have” here, not “could of”."));
        assert_eq!(plain_quotes("Use the infinitive marker `to` here."), "Use the infinitive marker “to” here.");
        for text in ["The dog wagged it's tail.", "This is better then the old one.", "We have alot of work today.", "I need an car."] {
            for a in check(text) {
                assert!(!a.message.contains('`'), "{text}: {}", a.message);
            }
        }
    }

    #[test]
    fn a_doubled_letter_slip_gets_the_right_word_first() {
        // Seen live: "mispelled" -> "mi spelled" and "mispeled" -> "misled" came first.
        for (text, typo, want) in [
            ("Plain input with a mispelled word.", "mispelled", "misspelled"),
            ("A box with a mispeled word.", "mispeled", "misspelled"),
            ("I am writting a letter.", "writting", "writing"),
            ("Send it to my adress please.", "adress", "address"),
            ("We will begin tommorow at noon.", "tommorow", "tomorrow"),
        ] {
            let got = pairs(text);
            assert!(got.contains(&(typo.to_string(), want.to_string())), "{text}: {got:?}");
            let a = check(text).into_iter().find(|a| a.original == typo).expect("typo");
            assert_eq!(a.message, "This word looks misspelled.", "{text}");
        }
        // A real missing space stays a missing space; short words keep Harper's order.
        assert!(pairs("I will say thankyou to them.").contains(&("thankyou".into(), "thank you".into())), "{:?}", pairs("I will say thankyou to them."));
        assert!(pairs("There was noone there.").contains(&("noone".into(), "no one".into())), "{:?}", pairs("There was noone there."));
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
