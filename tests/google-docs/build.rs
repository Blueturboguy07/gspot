//! Takes the code under test out of GSpot's sources, unchanged but for `cfg(windows)`, which is
//! switched on. When a name here has moved, the build stops and says which one.
use std::{env, fs, path::Path};

/// From the line that starts with `from` (and the comments and attributes on top of it) to the end of the item
/// that starts with `last`. An item ends at the first line that is `end` alone, or on its own line with `;`.
fn take(file: &str, src: &str, from: &str, last: &str, end: &str) -> String {
    let lines: Vec<&str> = src.lines().collect();
    let find = |what: &str, after: usize| {
        (after..lines.len()).find(|&i| lines[i].starts_with(what)).unwrap_or_else(|| panic!("{file} has no line that starts with {what:?} any more: update tests/google-docs/build.rs"))
    };
    let mut a = find(from, 0);
    let b = find(last, a);
    while a > 0 && (lines[a - 1].trim_start().starts_with("///") || lines[a - 1].trim_start().starts_with("#[")) {
        a -= 1;
    }
    let z = if lines[b].ends_with(';') { b } else { find(end, b) };
    lines[a..=z].join("\n") + "\n\n"
}

fn main() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/src");
    let out = env::var("OUT_DIR").unwrap();
    let read = |name: &str| {
        let p = src.join(name);
        println!("cargo:rerun-if-changed={}", p.display());
        fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n")
    };
    let write = |name: &str, text: String| {
        let text = text.replace("#[cfg(windows)]", "#[cfg(all())]").replace("#[cfg(not(windows))]", "#[cfg(any())]").replace("cfg!(not(windows))", "false").replace("cfg!(windows)", "true");
        fs::write(Path::new(&out).join(name), text).unwrap();
    };

    let uia = read("uia.rs");
    let one = |from: &str| take("uia.rs", &uia, from, from, "}");
    write(
        "uia.rs",
        format!(
            "impl Watcher {{\n{}}}\n\n{}{}{}",
            take("uia.rs", &uia, "    fn in_google_docs(", "    fn in_google_docs(", "    }"),
            // What GSpot takes for the text of a box.
            one("pub fn text(el"),
            one("fn press_ctrl("),
            take("uia.rs", &uia, "fn open_clipboard(", "pub fn highlighted(", "}"),
        ),
    );

    let commands = read("commands.rs");
    let one = |from: &str| take("commands.rs", &commands, from, from, "}");
    write(
        "commands.rs",
        [
            one("fn err<"),
            one("pub struct MadeFor"),
            // The command that the panel calls, without the line that registers it with Tauri.
            one("pub fn replace_range(").lines().filter(|l| !l.starts_with("#[cfg_attr(")).map(|l| format!("{l}\n")).collect(),
            take("commands.rs", &commands, "const NO_TEXT", "fn doc_snapshot(", "}"),
            one("pub fn replace_range_inner("),
            one("fn whole_args("),
            one("fn resolve_text("),
            one("fn read_highlighted("),
            one("pub async fn run_feature_inner("),
            one("pub fn set_settings(").lines().filter(|l| !l.starts_with("#[tauri::command")).map(|l| format!("{l}\n")).collect(),
        ]
        .concat(),
    );
}
