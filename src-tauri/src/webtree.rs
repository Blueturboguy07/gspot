//! Web pages and browsers on macOS.
//!
//! Chrome and the other Chromium browsers build the accessibility tree of a web page only for
//! an assistive app that asks for it: until then they answer "no value" for the focused element,
//! and a text box in a page is invisible to GSpot (blind test r2, row 1). They build it once an
//! app sets `AXEnhancedUserInterface` on them (what VoiceOver does). Electron apps ask for
//! `AXManualAccessibility` instead; other apps ignore it. GSpot asks each process once, the
//! first time it is in front.
//!
//! A browser's own text fields (the address bar, the find bar) are not writing surfaces: only
//! a text box inside a page counts (row 7).

#![cfg(target_os = "macos")]

use crate::ax::AXElement;
use std::sync::Mutex;

/// Browsers by bundle id (prefix match covers beta, dev and canary builds).
const BROWSERS: &[&str] = &[
    "com.google.Chrome",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "company.thebrowser.Browser",
    "company.thebrowser.dia",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "org.chromium.Chromium",
    "ai.perplexity.comet",
    "com.openai.atlas",
    "com.yandex.desktop.yandex-browser",
    "com.sigmaos.sigmaos.macos",
    "com.pushplaylabs.sidekick",
    "org.mozilla.firefox",
    "org.mozilla.nightly",
    "app.zen-browser.zen",
    "net.waterfox.waterfox",
    "com.apple.Safari",
    "com.apple.SafariTechnologyPreview",
    "com.kagi.kagimacOS",
    "com.duckduckgo.macos.browser",
];

/// Browsers whose page tree stays off until `AXEnhancedUserInterface` is set (Chromium and
/// Gecko engines). Safari, Orion and DuckDuckGo use WebKit, which always builds it.
const NEEDS_FULL_TREE: &[&str] = &[
    "com.google.Chrome",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "company.thebrowser.Browser",
    "company.thebrowser.dia",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "org.chromium.Chromium",
    "ai.perplexity.comet",
    "com.openai.atlas",
    "com.yandex.desktop.yandex-browser",
    "com.sigmaos.sigmaos.macos",
    "com.pushplaylabs.sidekick",
    "org.mozilla.firefox",
    "org.mozilla.nightly",
    "app.zen-browser.zen",
    "net.waterfox.waterfox",
];

/// Processes already asked for the full tree (`AXEnhancedUserInterface`).
static FULL: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// Processes already asked with `AXManualAccessibility`.
static MANUAL: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// The last answer of `in_page`, so the parent walk runs once per focused element.
static LAST_IN_PAGE: Mutex<Option<(AXElement, bool)>> = Mutex::new(None);

fn listed(list: &[&str], bid: &str) -> bool {
    !bid.is_empty() && list.iter().any(|b| bid == *b || bid.starts_with(&format!("{b}.")))
}

/// Is this app a web browser?
pub fn is_browser(bid: &str) -> bool {
    listed(BROWSERS, bid)
}

/// Must GSpot ask this browser for its page tree?
pub fn needs_full_tree(bid: &str) -> bool {
    listed(NEEDS_FULL_TREE, bid)
}

/// Record `pid` in `list`; false when it was there already.
fn first_time(list: &Mutex<Vec<i32>>, pid: i32) -> bool {
    let Ok(mut done) = list.lock() else { return false };
    if done.contains(&pid) {
        return false;
    }
    if done.len() >= 256 {
        done.remove(0);
    }
    done.push(pid);
    true
}

/// Has this process been asked for its full tree?
pub fn asked_full(pid: i32) -> bool {
    FULL.lock().map(|d| d.contains(&pid)).unwrap_or(true)
}

/// Ask a process for its full page tree (`AXEnhancedUserInterface`), once.
pub fn ask_full(pid: i32) {
    if pid <= 0 || !first_time(&FULL, pid) {
        return;
    }
    let r = AXElement::application(pid).set_bool("AXEnhancedUserInterface", true);
    // Chrome answers an error code here and still turns the tree on a moment later.
    log::info!("web pages: full accessibility tree asked from pid {pid}: {r:?}");
}

/// The app in front, seen for the first time: a browser gets asked for its page tree, every
/// other app for its Electron tree (an app without Electron ignores the attribute).
pub fn wake(pid: i32, bid: &str) {
    if pid <= 0 || pid == std::process::id() as i32 {
        return;
    }
    if needs_full_tree(bid) {
        ask_full(pid);
    } else if !is_browser(bid) && first_time(&MANUAL, pid) {
        let r = AXElement::application(pid).set_bool("AXManualAccessibility", true);
        if r.is_ok() {
            log::info!("electron app: accessibility tree asked from pid {pid} ({bid})");
        }
    }
}

/// Is the element inside a web page (an `AXWebArea`)? A browser's address bar and find bar are not.
pub fn in_page(el: &AXElement) -> bool {
    if let Ok(last) = LAST_IN_PAGE.lock() {
        if let Some((e, v)) = last.as_ref() {
            if e.same_as(el) {
                return *v;
            }
        }
    }
    let mut yes = false;
    let mut cur = Some(el.clone());
    for _ in 0..80 {
        let Some(c) = cur else { break };
        match c.role().as_deref() {
            Some("AXWebArea") => {
                yes = true;
                break;
            }
            Some("AXWindow") | Some("AXApplication") | None => break,
            _ => {}
        }
        cur = c.parent();
    }
    if let Ok(mut last) = LAST_IN_PAGE.lock() {
        *last = Some((el.clone(), yes));
    }
    yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_and_gecko_browsers_get_asked_for_the_page_tree() {
        for b in ["com.google.Chrome", "com.google.Chrome.canary", "com.google.Chrome.for.Testing", "com.microsoft.edgemac.Dev", "com.brave.Browser", "company.thebrowser.Browser", "org.mozilla.firefox"] {
            assert!(is_browser(b) && needs_full_tree(b), "{b}");
        }
        assert!(is_browser("com.apple.Safari") && !needs_full_tree("com.apple.Safari"), "WebKit builds the tree itself");
        for app in ["com.apple.Notes", "com.apple.TextEdit", "com.tinyspeck.slackmacgap", "", "com.google.ChromeRemoteDesktop.x"] {
            assert!(!is_browser(app), "{app}");
        }
        assert!(!is_browser("com.google.Chromecast"), "a prefix must end at a dot");
    }
}
