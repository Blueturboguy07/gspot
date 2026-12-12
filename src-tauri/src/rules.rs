//! Grammar slips Harper 2.11 does not see: "Their is two things", "There going", "Your welcome",
//! "you're email", "discuss it farther", "its to early", "Me and him goes", and a few more.
//! Plain word rules on the text, no model. Every alert is a red Correctness alert whose
//! first suggestion gives correct text, on the fewest words that must change.

use crate::engine::{stable_hash, Alert, Category};
use crate::textmap::TextMap;
use harper_core::spell::{Dictionary, FstDictionary};
use harper_core::DictWordMetadata;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Harper's spelling fixes by char start: (char end, first suggestion). The rules read
/// "recieved you're email" as "received you're email".
pub type Fixes = HashMap<usize, (usize, String)>;

/// Lower than Harper's (31 and up): at the same start, the rule's alert wins
/// ("Their is" → "There are" over "Their" → "There").
pub const PRIORITY: u8 = 8;

/// The kinds these rules give their alerts.
pub const KINDS: &[&str] = &[
    "ThereAre", "ThereTheyre", "YourYoure", "YoureYour", "FurtherFarther", "ItsToo", "ToToo", "SubjectPronoun", "ThankYou", "SeenSaw", "BetweenYouAndMe", "PluralVerb", "FewerLess", "EveryoneIs",
];

const NUMBERS: &[&str] = &[
    "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "fifteen", "twenty", "thirty", "forty", "fifty", "hundred",
];
const MANY: &[&str] = &["several", "many", "multiple", "numerous", "various", "countless"];
const HEAPS: &[&str] = &["dozens", "hundreds", "thousands", "millions", "billions"];
/// Amounts read as one sum ("There's two hours left"): common, and not worth a red line.
const UNITS: &[&str] = &[
    "hours", "minutes", "seconds", "days", "weeks", "months", "years", "dollars", "bucks", "cents", "pounds", "euros", "miles", "feet", "inches", "meters", "kilometers", "percent", "times", "decades", "nights",
    "points", "degrees", "grams", "kilos", "liters", "gallons", "yards", "blocks", "steps", "pages", "words", "bytes", "megabytes", "gigabytes",
];
/// Words after which a new clause can start ("and there is", "I think there is").
const CLAUSE_WORDS: &[&str] = &[
    "and", "but", "so", "because", "cause", "cuz", "if", "when", "since", "that", "though", "although", "while", "unless", "until", "whether", "or", "yet", "as", "where", "why", "once", "now", "then", "think", "know",
    "guess", "hope", "believe", "sure", "said", "says", "mean", "bet", "feel", "realize", "figure", "swear", "wish", "say",
];
const ING_VERBS: &[&str] = &[
    "going", "coming", "doing", "getting", "trying", "looking", "making", "taking", "leaving", "saying", "talking", "playing", "working", "running", "starting", "moving", "sending", "asking", "telling", "planning",
    "thinking", "eating", "sleeping", "watching", "staying", "living", "selling", "buying", "building", "using", "calling", "writing", "reading", "driving", "walking", "flying", "heading", "hoping", "giving",
    "laughing", "fighting", "arguing", "dating", "visiting", "bringing", "joking", "kidding",
];
const YOUR_TO: &[&str] = &["going", "trying", "supposed", "about", "able", "allowed", "meant", "welcome"];
const DETS_AFTER_TO: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "my", "our", "your", "his", "her", "their", "its", "all", "every", "each", "any", "some",
];
/// Prepositions that are never conjunctions: "for you're help" can only be "for your help".
const HARD_PREP: &[&str] = &[
    "for", "of", "in", "on", "at", "with", "about", "from", "to", "by", "into", "onto", "through", "without", "under", "over", "upon", "across", "against", "during", "within", "toward", "towards", "regarding", "behind",
    "beside", "inside", "among", "between",
];
/// Verbs that take a thing, not a clause: "received you're email" can only be "your email".
const TRANS_VERBS: &[&str] = &[
    "receive", "received", "receives", "got", "get", "gets", "read", "sent", "send", "sends", "love", "loved", "loves", "like", "liked", "likes", "need", "needed", "needs", "have", "had", "has", "take", "took", "takes",
    "use", "used", "uses", "check", "checked", "checks", "forgot", "forget", "lost", "lose", "found", "find", "appreciate", "appreciated", "enjoy", "enjoyed", "miss", "missed", "fix", "fixed", "change", "changed",
    "update", "updated", "review", "reviewed", "open", "opened", "answer", "answered", "ask", "asked", "call", "called", "share", "shared", "borrow", "borrowed", "bring", "brought", "keep", "kept", "save", "saved",
    "sign", "signed", "accept", "accepted", "delete", "deleted", "edit", "edited", "watch", "watched", "follow", "followed", "tried", "try", "meet", "met", "visit", "visited", "text", "texted", "email", "emailed",
    "thank", "thanks",
];
const WH: &[&str] = &["what's", "whats", "where's", "wheres", "how's", "hows"];
const WH_WORDS: &[&str] = &["what", "where", "how", "when", "who"];
const FINITE: &[&str] = &[
    "is", "was", "has", "had", "will", "would", "can", "could", "should", "might", "must", "looks", "sounds", "seems", "says", "said", "made", "makes", "came", "comes", "went", "goes", "got", "gets", "needs", "called",
    "wants", "isn't", "wasn't", "doesn't", "didn't", "won't", "can't", "hasn't", "works", "worked", "broke", "died", "left", "told", "asked", "sent", "texted", "emailed", "arrived",
];
/// Words after "you're" that make a sentence ("you're family", "you're toast").
const YOURE_OK: &[&str] = &[
    "welcome", "home", "family", "friends", "part", "toast", "trouble", "history", "gold", "magic", "fire", "dynamite", "fam", "it", "everything", "nothing", "something", "anything", "someone", "anyone", "everyone",
    "all", "both", "each", "one", "more", "less", "half", "next", "last", "first", "okay", "ok", "alright", "safe", "sure", "back", "out", "up", "in", "on", "off", "over", "down", "away", "here", "there", "now", "then",
    "still", "also", "only", "just", "really", "very", "so", "too", "not", "never", "always", "already", "gonna", "kidding", "joking", "right", "wrong", "mine", "me", "him", "her", "us", "them", "cool", "good", "fine",
    "great", "crazy", "nuts", "lucky", "late", "early", "man", "dude", "bro", "sir", "mate", "girl", "boy", "human", "blessed", "live", "number", "class", "team", "head", "captain", "lead", "staff", "faculty",
    "management", "security", "royalty", "talent", "competition", "company", "material", "proof", "evidence", "living", "being", "becoming",
];
const FIG_NOUNS: &[&str] = &[
    "information", "info", "details", "detail", "notice", "questions", "question", "discussion", "discussions", "study", "studies", "research", "review", "investigation", "analysis", "action", "actions", "instructions",
    "updates", "update", "changes", "delays", "delay", "reading", "comment", "comments", "evidence", "testing", "tests", "help", "assistance", "clarification", "explanation", "consideration", "improvement",
    "improvements", "development", "steps", "education", "training", "inquiry", "inquiries", "notification", "guidance", "feedback", "input", "documentation",
];
/// Thinking and talking verbs: "discuss it farther" means more, not a longer way.
const FIG_VERBS: &[&str] = &[
    "discuss", "discussed", "discussing", "discusses", "explain", "explained", "explaining", "explains", "elaborate", "elaborated", "elaborating", "clarify", "clarified", "clarifying", "investigate", "investigated",
    "investigating", "examine", "examined", "examining", "review", "reviewed", "reviewing", "study", "studied", "studying", "research", "researched", "researching", "analyze", "analyzed", "analyzing", "analyse",
    "analysed", "consider", "considered", "considering", "debate", "debated", "debating", "question", "questioned", "probe", "probed", "develop", "developed", "developing", "refine", "refined", "refining", "improve",
    "improved", "improving", "test", "tested", "testing", "assist", "assisted", "comment", "commented", "describe", "described", "define", "defined", "evaluate", "evaluated", "assess", "assessed", "negotiate",
    "negotiated", "inquire", "inquired", "talk", "talked", "talking", "chat", "chatted", "expand", "expanded", "detail", "detailed",
];
const INTO_VERBS: &[&str] = &["look", "looked", "looks", "looking", "dig", "digging", "dug", "delve", "delved", "inquire", "inquired"];
const ABOUT_VERBS: &[&str] = &["talk", "talked", "talking", "think", "thinking", "thought", "ask", "asked", "learn", "learned", "read"];
const FIG_AFTER: &[&str] = &[
    "with", "at", "in", "next", "later", "tomorrow", "today", "soon", "before", "after", "during", "if", "when", "and", "but", "so", "then", "please", "once", "tonight", "this", "on",
];
/// Words of movement or place: "walk farther", "farther up the river" are about distance.
const FAR_STOP: &[&str] = &[
    "into", "up", "down", "along", "away", "out", "off", "back", "toward", "towards", "from", "across", "through", "over", "under", "past", "ahead", "behind", "inside", "outside", "go", "went", "walk", "walked", "run",
    "ran", "drive", "drove", "move", "moved", "travel", "traveled", "push", "pushed", "throw", "threw", "take", "took",
];
const POSSESSIVES: &[&str] = &["my", "your", "his", "her", "our", "their", "its", "the", "this", "that"];
/// Adjectives of degree that are never verbs ("to early" is "too early"; "to clean" is a verb).
const DEGREE: &[&str] = &[
    "early", "late", "much", "many", "big", "small", "large", "expensive", "cheap", "difficult", "hard", "easy", "tired", "young", "old", "hot", "cold", "far", "soon", "bad", "good", "high", "low", "busy", "scared",
    "afraid", "sick", "full", "heavy", "loud", "strong", "weak", "complicated", "complex", "confusing", "boring", "sad", "nervous", "lazy", "stupid", "dangerous", "risky", "crowded", "noisy", "bright", "dark", "deep",
    "thick", "tight", "sweet", "salty", "spicy", "soft", "steep", "tall", "wide", "fat", "skinny", "quick", "tiny", "huge", "often", "few", "shy", "proud", "smart", "important", "serious", "harsh", "rough", "weird",
    "strange", "obvious", "simple", "vague", "pricey", "costly", "messy", "stressful", "intense", "overwhelming", "slowly", "quickly",
];
const AFTER_DEGREE: &[&str] = &[
    "to", "for", "and", "but", "so", "now", "though", "anyway", "already", "today", "tonight", "lol", "honestly", "right", "yet", "anymore", "sometimes",
];
const BE_FORMS: &[&str] = &[
    "is", "was", "are", "were", "be", "been", "being", "am", "it's", "that's", "he's", "she's", "i'm", "im", "you're", "we're", "they're", "seem", "seems", "seemed", "feel", "feels", "felt", "get", "gets", "got",
    "getting", "look", "looks", "looked", "sound", "sounds", "sounded", "became", "become", "becomes", "becoming", "way", "far", "isn't", "wasn't", "aren't", "weren't", "not",
];
const INTENS: &[&str] = &[
    "just", "really", "simply", "still", "already", "a", "bit", "little", "kinda", "kind", "of", "getting", "way", "far", "much", "all", "so", "even",
];
const TO_PLURAL: &[(&str, &str)] = &[
    ("is", "are"),
    ("was", "were"),
    ("has", "have"),
    ("does", "do"),
    ("doesn't", "don't"),
    ("isn't", "aren't"),
    ("wasn't", "weren't"),
    ("hasn't", "haven't"),
    ("goes", "go"),
];
const PLURAL_OK: &[&str] = &[
    "are", "were", "have", "had", "do", "did", "don't", "didn't", "go", "went", "got", "get", "like", "love", "want", "need", "play", "played", "used", "can", "could", "will", "would", "should", "might", "must", "made",
    "make", "came", "come", "saw", "see", "said", "say", "took", "take", "left", "live", "lived", "work", "worked", "walk", "walked", "always", "never", "both", "all", "just", "really", "usually", "ate", "eat", "met",
    "meet", "talk", "talked", "study", "studied", "hang", "hung", "argue", "argued", "fight", "fought", "won", "lost",
];
const SEEN_OBJ: &[&str] = &[
    "him", "her", "it", "them", "that", "this", "the", "a", "an", "my", "your", "his", "their", "our", "some", "something", "nothing", "everything", "me", "us", "you", "those", "these", "one", "two", "what", "someone",
    "somebody", "anyone", "nobody", "everybody", "everyone", "no",
];
const SUBJECTS: &[&str] = &["i", "we", "they", "you", "he", "she"];
const PREP_ME: &[&str] = &[
    "between", "for", "with", "to", "from", "about", "like", "among", "against", "without", "behind", "near", "toward", "towards", "of", "at", "beside",
];
const PLURAL_DETS: &[&str] = &["the", "these", "those", "my", "our", "your", "his", "her", "their", "all"];
const SG_PL_VERB: &[(&str, &str)] = &[
    ("is", "are"),
    ("was", "were"),
    ("has", "have"),
    ("isn't", "aren't"),
    ("wasn't", "weren't"),
    ("hasn't", "haven't"),
    ("doesn't", "don't"),
];
/// Ends in -s but takes "is": "The news is", "Physics is".
const NOT_PLURAL: &[&str] = &[
    "news", "series", "species", "means", "headquarters", "crossroads", "barracks", "gallows", "whereabouts", "mathematics", "physics", "economics", "politics", "ethics", "athletics", "gymnastics", "statistics",
    "linguistics", "logistics", "electronics", "graphics", "aerobics", "measles", "mumps", "diabetes", "billiards", "darts", "kudos", "lens", "chaos", "bus", "gas", "atlas", "canvas", "iris", "thesis", "works", "odds",
    "analytics", "genetics", "acoustics", "dynamics", "mechanics", "optics", "robotics", "semantics", "basics", "aesthetics", "thanks", "premises", "savings", "earnings", "proceeds", "pants", "data", "media",
    "criteria",
];
const EVERYONE: &[&str] = &["everyone", "everybody", "someone", "somebody", "anyone", "anybody", "nobody"];
const STOP_BEFORE_LESS: &[&str] = &["no", "more", "or", "much", "any", "the", "far", "even", "a", "lot", "still"];
const JOINERS: &[&str] = &["and", "but", "so", "because", "that", "if", "when"];

fn has(list: &[&str], w: &str) -> bool {
    list.iter().any(|x| *x == w)
}

fn lookup(list: &[(&'static str, &'static str)], w: &str) -> Option<&'static str> {
    list.iter().find(|(k, _)| *k == w).map(|(_, v)| *v)
}

fn meta(w: &str) -> Option<DictWordMetadata> {
    let dict = FstDictionary::curated();
    let m = dict.get_word_metadata_str(w).map(|m| m.into_owned());
    m
}

/// A plural count noun: "things", "results", "people"; not "news", "series" or a name.
fn plural_noun(w: &str) -> bool {
    if has(NOT_PLURAL, w) {
        return false;
    }
    let Some(m) = meta(w) else { return false };
    match m.noun.as_ref() {
        Some(n) => n.is_plural == Some(true) && n.is_singular != Some(true) && n.is_mass != Some(true) && n.is_proper != Some(true),
        None => false,
    }
}

/// Only ever a noun: not an adjective, adverb, pronoun, determiner, preposition or verb form.
fn nounish(w: &str) -> bool {
    if w.is_empty() || !w.chars().all(char::is_alphabetic) || w.ends_with("ing") {
        return false;
    }
    let Some(m) = meta(w) else { return false };
    let Some(n) = m.noun.as_ref() else { return false };
    if n.is_proper == Some(true) {
        return false;
    }
    if m.adjective.is_some() || m.adverb.is_some() || m.pronoun.is_some() || m.determiner.is_some() || m.preposition || m.conjunction.is_some() {
        return false;
    }
    if let Some(v) = m.verb.as_ref() {
        if v.verb_forms.map(|f| !f.is_empty()).unwrap_or(false) {
            return false;
        }
    }
    true
}

fn adjective(w: &str) -> bool {
    meta(w).map(|m| m.adjective.is_some()).unwrap_or(false)
}

fn third_person(w: &str) -> bool {
    meta(w).map(|m| m.is_verb_third_person_singular_present_form()).unwrap_or(false)
}

fn is_lower(s: &str) -> bool {
    s.chars().any(char::is_alphabetic) && !s.chars().any(char::is_uppercase)
}

/// `word` with the first letter's case of `like`.
fn cap(like: &str, word: &str) -> String {
    if like.chars().next().map(char::is_uppercase).unwrap_or(false) {
        let mut cs = word.chars();
        cs.next().map(|f| f.to_uppercase().collect::<String>() + cs.as_str()).unwrap_or_default()
    } else {
        word.to_string()
    }
}

struct Tok {
    start: usize,
    end: usize,
    text: String,
    low: String,
    norm: String,
}

struct Ctx {
    chars: Vec<char>,
    t: Vec<Tok>,
}

impl Ctx {
    fn new(text: &str, fixes: &Fixes) -> Self {
        static WORD: OnceLock<Regex> = OnceLock::new();
        let re = WORD.get_or_init(|| Regex::new(r"[A-Za-z0-9]+(?:['’][A-Za-z]+)*").unwrap());
        let prefix = crate::engine::char_prefix(text);
        let mut t = Vec::new();
        for m in re.find_iter(text) {
            let (start, end) = (prefix[m.start()], prefix[m.end()]);
            let low = m.as_str().to_lowercase().replace('’', "'");
            let norm = match fixes.get(&start) {
                Some((e, f)) if *e == end => f.to_lowercase().replace('’', "'"),
                _ => low.clone(),
            };
            t.push(Tok {
                start,
                end,
                text: m.as_str().to_string(),
                low,
                norm,
            });
        }
        Ctx { chars: text.chars().collect(), t }
    }
    fn n(&self) -> usize {
        self.t.len()
    }
    /// Lowercase word i, or "" when there is none (a wrapped `i - 1` included).
    fn low(&self, i: usize) -> &str {
        self.t.get(i).map(|t| t.low.as_str()).unwrap_or("")
    }
    /// Word i with Harper's spelling fix applied.
    fn norm(&self, i: usize) -> &str {
        self.t.get(i).map(|t| t.norm.as_str()).unwrap_or("")
    }
    fn gap(&self, i: usize) -> &[char] {
        let Some(t) = self.t.get(i) else { return &[] };
        let from = if i == 0 { 0 } else { self.t[i - 1].end };
        &self.chars[from..t.start]
    }
    /// Word i follows word i-1 with only spaces between.
    fn plain(&self, i: usize) -> bool {
        if i == 0 || i >= self.n() {
            return false;
        }
        let g = self.gap(i);
        !g.is_empty() && g.iter().all(|c| *c == ' ' || *c == '\u{a0}')
    }
    /// Word i starts a sentence or a line.
    fn starts(&self, i: usize) -> bool {
        i == 0 || (i < self.n() && self.gap(i).iter().any(|c| matches!(c, '.' | '!' | '?' | '\n' | ';' | ':' | '•')))
    }
    /// A clause can start at word i: a sentence start, after a comma, or after "and", "I think".
    fn subject_slot(&self, i: usize) -> bool {
        if i >= self.n() {
            return false;
        }
        self.starts(i) || self.gap(i).contains(&',') || (self.plain(i) && has(CLAUSE_WORDS, self.norm(i.wrapping_sub(1))))
    }
    /// Only punctuation (or the end) after word i.
    fn ends_after(&self, i: usize) -> bool {
        let Some(t) = self.t.get(i) else { return false };
        if i + 1 >= self.n() {
            let rest = &self.chars[t.end..];
            return rest.iter().all(|c| c.is_whitespace()) || rest.iter().take(2).any(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')'));
        }
        self.gap(i + 1).iter().any(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')' | '\n'))
    }
    fn span(&self, a: usize, b: usize) -> String {
        self.chars[self.t[a].start..self.t[b].end].iter().collect()
    }
}

struct Found {
    start: usize,
    end: usize,
    suggestion: String,
    kind: &'static str,
    title: &'static str,
    message: String,
}

fn found(c: &Ctx, a: usize, b: usize, suggestion: String, kind: &'static str, title: &'static str, message: String) -> Found {
    Found {
        start: c.t[a].start,
        end: c.t[b].end,
        suggestion,
        kind,
        title,
        message,
    }
}

/// "Their is two things" / "There's two things" → "There are two things".
fn there_are(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        let w = c.low(i);
        let (be, q, last) = if (w == "there" || w == "their") && c.plain(i + 1) && matches!(c.low(i + 1), "is" | "was") {
            (c.low(i + 1), i + 2, i + 1)
        } else if w == "there's" || w == "their's" {
            ("is", i + 1, i)
        } else {
            continue;
        };
        if w.starts_with("there") && !c.subject_slot(i) {
            continue;
        }
        if !c.plain(q) {
            continue;
        }
        let qw = c.low(q);
        let nxt = q + 1;
        let count = has(NUMBERS, qw) || has(MANY, qw) || (qw.len() < 7 && qw.chars().all(|ch| ch.is_ascii_digit()) && qw.parse::<u64>().map(|v| v >= 2).unwrap_or(false));
        let ok = if has(HEAPS, qw) {
            c.plain(nxt) && c.low(nxt) == "of"
        } else if count && c.plain(nxt) {
            let w2 = c.low(nxt);
            (has(NUMBERS, qw) && matches!(w2, "of" | "more")) || (plural_noun(w2) && !has(UNITS, w2)) || (adjective(w2) && c.plain(nxt + 1) && plural_noun(c.low(nxt + 1)) && !has(UNITS, c.low(nxt + 1)))
        } else {
            false
        };
        if !ok {
            continue;
        }
        let sugg = format!("{} {}", cap(&c.t[i].text, "there"), if be == "is" { "are" } else { "were" });
        let phrase = c.span(q, nxt.min(c.n() - 1));
        let message = format!("“{phrase}” is plural, so use “{sugg}”.");
        out.push(found(c, i, last, sugg, "ThereAre", "Fix subject-verb agreement", message));
    }
}

/// "There going home now." → "They're going home now."
fn there_theyre(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "there" || !c.plain(i + 1) || !has(ING_VERBS, c.low(i + 1)) {
            continue;
        }
        if !(c.starts(i) || (c.plain(i) && has(CLAUSE_WORDS, c.norm(i.wrapping_sub(1))))) {
            continue;
        }
        if c.low(i + 1) == "going" && c.low(i + 2) == "to" && c.low(i + 3) == "be" {
            continue; // "there going to be": "there's going to be"
        }
        if matches!(c.norm(i.wrapping_sub(1)), "and" | "or" | "nor") && matches!(c.norm(i.wrapping_sub(2)), "here" | "then" | "there") {
            continue; // "here and there trying to forget"
        }
        // "There coming down the road was a truck": the place comes first, the subject later.
        let mut k = i + 2;
        let mut inverted = false;
        while k < c.n() && k <= i + 8 && !c.starts(k) {
            if matches!(c.low(k), "was" | "were") {
                inverted = true;
            }
            k += 1;
        }
        if inverted {
            continue;
        }
        out.push(found(
            c,
            i,
            i,
            cap(&c.t[i].text, "they're"),
            "ThereTheyre",
            "Use the right word",
            "Use “they're” (they are) here, not “there”.".into(),
        ));
    }
}

/// "Your welcome", "Your going to love it" → "You're".
fn your_youre(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "your" || !c.plain(i + 1) {
            continue;
        }
        let w = c.low(i + 1);
        let w2 = if c.plain(i + 2) { c.low(i + 2) } else { "" };
        let hit = if w == "gonna" {
            true
        } else if has(YOUR_TO, w) && w2 == "to" {
            !(w == "welcome" && has(DETS_AFTER_TO, c.low(i + 3)))
        } else if w == "welcome" && (c.starts(i) || c.gap(i).contains(&',')) && (c.ends_after(i + 1) || matches!(w2, "back" | "anytime" | "aboard" | "here")) {
            true
        } else if w == "not" && !w2.is_empty() && !w2.ends_with("ing") {
            true
        } else if matches!(w, "right" | "wrong") && c.starts(i) && (c.ends_after(i + 1) || w2 == "about") {
            true
        } else {
            matches!(w, "the" | "a" | "an") && is_lower(&c.t[i + 1].text) && !w2.is_empty()
        };
        if hit {
            out.push(found(c, i, i, cap(&c.t[i].text, "you're"), "YourYoure", "Use the right word", "Use “you're” (you are) here, not “your”.".into()));
        }
    }
}

/// "I received you're email", "Thanks for you're help" → "your".
fn youre_your(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "you're" || !c.plain(i + 1) {
            continue;
        }
        let nt = &c.t[i + 1];
        let w = nt.low.as_str();
        let hit = if w == "own" {
            true
        } else {
            if !is_lower(&nt.text) || has(YOURE_OK, w) {
                continue;
            }
            let prev = if c.plain(i) { c.norm(i - 1) } else { "" };
            let sing = nounish(w) && !plural_noun(w);
            if has(HARD_PREP, prev) && (nounish(w) || (adjective(w) && c.plain(i + 2) && nounish(c.low(i + 2)) && !has(YOURE_OK, c.low(i + 2)))) {
                true
            } else if has(TRANS_VERBS, prev) && sing {
                true
            } else if (has(WH, prev) || (matches!(prev, "is" | "was") && c.plain(i.wrapping_sub(1)) && has(WH_WORDS, c.norm(i.wrapping_sub(2))))) && nounish(w) {
                true
            } else {
                sing && c.plain(i + 2) && has(FINITE, c.low(i + 2))
            }
        };
        if hit {
            out.push(found(
                c,
                i,
                i,
                cap(&c.t[i].text, "your"),
                "YoureYour",
                "Use the right word",
                "Use “your” (belongs to you) here, not “you're” (you are).".into(),
            ));
        }
    }
}

/// "discuss it farther", "farther details", "to farther her career" → "further".
fn farther_further(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "farther" {
            continue;
        }
        let mut hit = false;
        if c.plain(i + 1) && has(FIG_NOUNS, c.low(i + 1)) {
            hit = true;
        } else if c.plain(i) && c.low(i.wrapping_sub(1)) == "to" && c.plain(i + 1) && has(POSSESSIVES, c.low(i + 1)) {
            hit = true;
        } else if c.ends_after(i) || (c.plain(i + 1) && has(FIG_AFTER, c.low(i + 1))) {
            // A thinking or talking verb up to five words back, in the same clause.
            for j in (i.saturating_sub(5)..i).rev() {
                if !c.plain(j + 1) {
                    break;
                }
                let w = c.norm(j);
                if has(FIG_VERBS, w) || (w == "into" && has(INTO_VERBS, c.norm(j.wrapping_sub(1)))) || (w == "about" && has(ABOUT_VERBS, c.norm(j.wrapping_sub(1)))) {
                    hit = true;
                    break;
                }
                if has(FAR_STOP, w) {
                    break;
                }
            }
        }
        if hit {
            out.push(found(
                c,
                i,
                i,
                cap(&c.t[i].text, "further"),
                "FurtherFarther",
                "Use the right word",
                "Use “further” for more or extra. “Farther” is for distance.".into(),
            ));
        }
    }
}

/// After the degree word at k: the end of the clause, or "to"/"for"/"and" ("too early for me").
fn degree_ok_after(c: &Ctx, k: usize) -> bool {
    c.ends_after(k) || (c.plain(k + 1) && has(AFTER_DEGREE, c.low(k + 1)))
}

/// "its to early" → "it's too early"; "its too late" → "it's too late".
fn its_too(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "its" || !c.plain(i + 1) || !matches!(c.low(i + 1), "to" | "too") || !c.plain(i + 2) {
            continue;
        }
        if !has(DEGREE, c.low(i + 2)) || !degree_ok_after(c, i + 2) {
            continue;
        }
        if c.low(i + 1) == "to" {
            out.push(found(
                c,
                i,
                i + 1,
                cap(&c.t[i].text, "it's too"),
                "ItsToo",
                "Use the right word",
                "Use “it's” (it is) and “too” (more than enough) here.".into(),
            ));
        } else {
            out.push(found(c, i, i, cap(&c.t[i].text, "it's"), "ItsToo", "Use the right word", "Use “it's” (it is) here, not “its”.".into()));
        }
    }
}

/// "It's to early", "I'm to tired to go", "way to small" → "too".
fn to_too(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "to" || !c.plain(i) || !c.plain(i + 1) {
            continue;
        }
        let w = c.low(i + 1);
        if !has(DEGREE, w) || !degree_ok_after(c, i + 1) {
            continue;
        }
        if matches!(w, "many" | "few" | "much") && !c.ends_after(i + 1) && !matches!(c.low(i + 2), "for" | "to") {
            continue; // "I wrote to many people"
        }
        let mut j = i - 1;
        while j > 0 && has(INTENS, c.norm(j)) && c.plain(j) {
            j -= 1;
        }
        if !has(BE_FORMS, c.norm(j)) && !matches!(c.norm(i - 1), "way" | "far") {
            continue;
        }
        if c.norm(j) == "its" {
            continue;
        }
        out.push(found(c, i, i, cap(&c.t[i].text, "too"), "ToToo", "Use the right word", "Use “too” (more than enough) here, not “to”.".into()));
    }
}

fn subject_form(w: &str) -> &'static str {
    match w {
        "me" | "i" => "I",
        "him" => "he",
        "her" => "she",
        "them" => "they",
        _ => "we",
    }
}

/// "Me and him goes to class" → "He and I go to class". Not in casual writing.
fn me_and_him(c: &Ctx, casual: &dyn Fn(usize) -> bool, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        let a = c.low(i);
        if !matches!(a, "me" | "him" | "her" | "them" | "us") || !c.starts(i) {
            continue;
        }
        if !(c.plain(i + 1) && c.low(i + 1) == "and" && c.plain(i + 2) && c.plain(i + 3)) {
            continue;
        }
        let b = c.t[i + 2].text.as_str();
        let bl = c.low(i + 2);
        if !matches!(bl, "me" | "him" | "her" | "them" | "us" | "i") || bl == a || (bl == "i" && b != "I") || (a == "me" && bl == "i") {
            continue;
        }
        if a != "me" && bl == "i" {
            continue; // "Him and I" is half right; leave it to the writer
        }
        if c.plain(i + 4) && c.low(i + 4) == "and" {
            continue;
        }
        if casual(c.t[i].start) {
            continue;
        }
        let (pa, pb) = (subject_form(a), subject_form(bl));
        let subj = if a == "me" {
            format!("{pb} and I")
        } else if matches!(bl, "me" | "i") {
            format!("{pa} and I")
        } else {
            format!("{pa} and {pb}")
        };
        let subj = cap("X", &subj);
        let v = c.low(i + 3);
        let (last, sugg) = if let Some(p) = lookup(TO_PLURAL, v) {
            (i + 3, format!("{subj} {p}"))
        } else if has(PLURAL_OK, v) || (v.ends_with("ed") && v.len() > 4) {
            (i + 2, subj.clone())
        } else if v.ends_with('s') && !v.ends_with("ss") && v.len() > 3 && third_person(v) {
            let base = if let Some(stem) = v.strip_suffix("ies") {
                format!("{stem}y")
            } else if ["ches", "shes", "sses", "xes", "zes", "oes"].iter().any(|e| v.ends_with(*e)) {
                v[..v.len() - 2].to_string()
            } else {
                v[..v.len() - 1].to_string()
            };
            (i + 3, format!("{subj} {base}"))
        } else {
            continue;
        };
        let message = format!("Use “{subj}” as the subject of the sentence.");
        out.push(found(c, i, last, sugg, "SubjectPronoun", "Correct the grammar", message));
    }
}

/// "Thanks you for the help." → "Thank you".
fn thanks_you(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) == "thanks" && c.plain(i + 1) && c.low(i + 1) == "you" && c.subject_slot(i) {
            out.push(found(c, i, i, cap(&c.t[i].text, "thank"), "ThankYou", "Correct the grammar", "Say “thank you” or “thanks”.".into()));
        }
    }
}

/// "I seen him yesterday." → "I saw him".
fn seen_saw(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "seen" || !c.plain(i) || !has(SUBJECTS, c.low(i - 1)) || !c.plain(i + 1) {
            continue;
        }
        if !c.subject_slot(i - 1) || !has(SEEN_OBJ, c.low(i + 1)) {
            continue;
        }
        out.push(found(c, i, i, "saw".into(), "SeenSaw", "Correct the grammar", "Use “saw” here, or “have seen”.".into()));
    }
}

/// "Between you and I" → "between you and me".
fn between_you_and_me(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        let p = c.low(i);
        if !has(PREP_ME, p) || !(c.plain(i + 1) && c.plain(i + 2) && c.plain(i + 3)) {
            continue;
        }
        if !matches!(c.low(i + 1), "you" | "him" | "her" | "them" | "us") || c.low(i + 2) != "and" || c.t[i + 3].text != "I" {
            continue;
        }
        if p != "between" && !c.ends_after(i + 3) {
            continue; // "I gave it to you and I left"
        }
        let message = format!("Use “me” after “{p}”.");
        out.push(found(c, i + 3, i + 3, "me".into(), "BetweenYouAndMe", "Correct the grammar", message));
    }
}

/// "The results is ready." → "The results are ready."
fn plural_is(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if !has(PLURAL_DETS, c.low(i)) || matches!(c.low(i.wrapping_sub(1)), "of" | "one" | "each" | "any" | "none" | "all") {
            continue;
        }
        if !(c.starts(i) || (c.plain(i) && has(JOINERS, c.norm(i.wrapping_sub(1))))) {
            continue;
        }
        if !(c.plain(i + 1) && c.plain(i + 2)) {
            continue;
        }
        let n = &c.t[i + 1];
        if !is_lower(&n.text) || !n.low.ends_with('s') || !plural_noun(&n.low) {
            continue;
        }
        let Some(to) = lookup(SG_PL_VERB, c.low(i + 2)) else { continue };
        let message = format!("“{}” is plural, so use “{}”.", n.text, to);
        out.push(found(c, i + 2, i + 2, cap(&c.t[i + 2].text, to), "PluralVerb", "Fix subject-verb agreement", message));
    }
}

/// "Less people came" → "Fewer people came".
fn less_fewer(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if c.low(i) != "less" || !c.plain(i + 1) {
            continue;
        }
        if c.plain(i) && has(STOP_BEFORE_LESS, c.low(i - 1)) {
            continue;
        }
        let n = &c.t[i + 1];
        if !is_lower(&n.text) || !plural_noun(&n.low) || has(UNITS, &n.low) {
            continue;
        }
        // "less sales-driven", "less sales tax": the plural word only describes the next one.
        if c.chars.get(n.end) == Some(&'-') || (c.plain(i + 2) && nounish(c.low(i + 2)) && !plural_noun(c.low(i + 2))) {
            continue;
        }
        out.push(found(c, i, i, cap(&c.t[i].text, "fewer"), "FewerLess", "Use the right word", "Use “fewer” with things you can count.".into()));
    }
}

/// "Everyone are invited." → "Everyone is invited."
fn everyone_is(c: &Ctx, out: &mut Vec<Found>) {
    for i in 0..c.n() {
        if !has(EVERYONE, c.low(i)) || !c.plain(i + 1) {
            continue;
        }
        if !(c.starts(i) || (c.plain(i) && (has(JOINERS, c.norm(i.wrapping_sub(1))) || c.norm(i.wrapping_sub(1)) == "since"))) {
            continue;
        }
        let to = match c.low(i + 1) {
            "are" => "is",
            "were" => "was",
            "don't" => "doesn't",
            // Not "Everyone have a great weekend!": only "have their own".
            "have" if c.plain(i + 2) && matches!(c.low(i + 2), "their" | "his" | "her") && c.plain(i + 3) && c.low(i + 3) == "own" => "has",
            _ => continue,
        };
        let message = format!("“{}” takes a singular verb: use “{}”.", c.t[i].text, to);
        out.push(found(c, i + 1, i + 1, cap(&c.t[i + 1].text, to), "EveryoneIs", "Fix subject-verb agreement", message));
    }
}

/// Every rule alert in `text`, as red Correctness alerts. Quoted text is left alone.
pub fn check(text: &str, map: &TextMap, fixes: &Fixes) -> Vec<Alert> {
    let c = Ctx::new(text, fixes);
    let mut hits: Vec<Found> = Vec::new();
    let rules: &[fn(&Ctx, &mut Vec<Found>)] = &[
        there_are, there_theyre, your_youre, youre_your, farther_further, its_too, to_too, thanks_you, seen_saw, between_you_and_me, plural_is, less_fewer, everyone_is,
    ];
    for rule in rules {
        rule(&c, &mut hits);
    }
    let sents = crate::features::spotcheck::split_sentences(text);
    let casual = |at: usize| sents.iter().find(|s| s.start <= at && at < s.end).map(|s| crate::features::spotcheck::casual_voice(&s.text)).unwrap_or(false);
    me_and_him(&c, &casual, &mut hits);

    static QUOTED: OnceLock<Regex> = OnceLock::new();
    let quoted = QUOTED.get_or_init(|| Regex::new(r#""[^"\n]+"|“[^”\n]+”"#).unwrap());
    let prefix = crate::engine::char_prefix(text);
    let quotes: Vec<(usize, usize)> = quoted.find_iter(text).map(|m| (prefix[m.start()], prefix[m.end()])).collect();
    hits.into_iter()
        .filter(|f| !quotes.iter().any(|(s, e)| f.start < *e && *s < f.end))
        .map(|f| {
            let original: String = c.chars[f.start..f.end].iter().collect();
            let stable = stable_hash(f.kind, &original, Some(f.suggestion.as_str()));
            Alert {
                id: format!("{:x}-{}", stable, f.start),
                category: Category::Correctness,
                kind: f.kind.into(),
                title: f.title.into(),
                message: f.message,
                start: f.start,
                end: f.end,
                u16_start: map.char_to_utf16(f.start),
                u16_end: map.char_to_utf16(f.end),
                original,
                suggestions: vec![f.suggestion],
                priority: PRIORITY,
                stable_hash: stable,
            }
        })
        .collect()
}
