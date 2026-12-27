//! Tauri commands (and the plain functions behind them, shared with the debug probe).

use crate::engine::Alert;
use crate::features::{self, spotcheck::Depth};
use crate::host::{HostDoc, Shared};
use crate::llm;
use crate::settings::{self, LlmConfig, Provider, Settings};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[cfg(not(windows))]
const NO_TEXT: &str = "The text field is empty.";
#[cfg(windows)]
const NO_TEXT: &str = "GSpot sees no text here. In Google Docs, highlight your text first, then use Paraphraser, Humanizer, Translate, Explain It, Tone Detector, Reader Reactions, AI Detector or Plagiarism.";
const OTHER_TEXT: &str = "Nothing changed: this answer is for other text. Go back to that text, or start the tool again.";

fn doc_snapshot(shared: &Shared) -> Option<(HostDoc, crate::platform::Element)> {
    let st = shared.lock().unwrap();
    match (&st.doc, &st.element) {
        (Some(d), Some(e)) => Some((d.clone(), e.clone())),
        _ => None,
    }
}

pub fn accept_alert_inner(app: &AppHandle, shared: &Shared, id: &str, suggestion: usize) -> Result<crate::apply::ApplyResult, String> {
    let alert: Alert = {
        let st = shared.lock().unwrap();
        crate::host::find_alert(&st.alerts, id).cloned().ok_or("That suggestion is no longer available.")?
    };
    let id = alert.id.as_str();
    let replacement = alert.suggestions.get(suggestion).cloned().ok_or("This suggestion has no automatic fix.")?;
    let (doc, el) = doc_snapshot(shared).ok_or("No text field is connected.")?;
    // The fix goes where the alert's words are now, never at an old position.
    let Some((start, end)) = crate::host::locate(&doc.text, &alert) else {
        let mut st = shared.lock().unwrap();
        st.all_alerts.retain(|a| a.id != id);
        st.spot_alerts.retain(|a| a.id != id);
        st.request_lint();
        st.alerts = st.visible_alerts();
        let alerts = st.alerts.clone();
        drop(st);
        let _ = app.emit("host://alerts", &alerts);
        return Err("The text changed since this suggestion was made. GSpot is checking it again.".into());
    };
    let res = crate::platform::replace_range(&el, doc.pid, start, end - start, &replacement, &doc.text).map_err(|e| {
        shared.lock().unwrap().request_lint();
        err(e)
    })?;
    // Update the model immediately so the panel does not flicker.
    {
        let mut st = shared.lock().unwrap();
        st.after_edit(start, end, &replacement, &doc.text, &res.new_text, Some(id));
        let alerts = st.alerts.clone();
        let doc = st.doc.clone();
        drop(st);
        let _ = app.emit("host://alerts", &alerts);
        if let Some(d) = doc {
            let _ = app.emit("host://document", &d);
        }
    }
    Ok(res)
}

pub fn dismiss_alert_inner(app: &AppHandle, shared: &Shared, id: &str) -> Result<(), String> {
    let mut st = shared.lock().unwrap();
    if let Some(a) = st.alerts.iter().find(|a| a.id == id).cloned() {
        st.settings.dismissed.insert(a.stable_hash);
        let _ = settings::save(&st.settings);
        st.alerts.retain(|x| x.stable_hash != a.stable_hash);
        st.spot_alerts.retain(|x| x.stable_hash != a.stable_hash);
    }
    let alerts = st.alerts.clone();
    drop(st);
    let _ = app.emit("host://alerts", &alerts);
    Ok(())
}

/// `source` is the text that `text` is the answer for, when GSpot read it by copy (Google Docs on Windows).
pub fn replace_range_inner(app: &AppHandle, shared: &Shared, start: usize, end: usize, text: &str, source: Option<&str>) -> Result<crate::apply::ApplyResult, String> {
    let (doc, el) = doc_snapshot(shared).ok_or("No text field is connected.")?;
    let end = end.max(start);
    // A box that reads as empty can be Google Docs, where a paste goes over the highlight.
    #[cfg(windows)]
    if source.is_none() && doc.text.is_empty() {
        return Err(OTHER_TEXT.into());
    }
    #[cfg(windows)]
    if let Some(source) = source {
        let _ = crate::uia::highlighted(&el, Some((source.into(), text.into()))).map_err(err)?.ok_or("This answer is for text in Google Docs. Highlight that text there again, then press Replace.")?;
        return Ok(crate::apply::ApplyResult { method: crate::apply::Method::Paste, new_text: text.into() });
    }
    #[cfg(not(windows))]
    let _ = source;
    let res = crate::platform::replace_range(&el, doc.pid, start, end - start, text, &doc.text).map_err(err)?;
    {
        let mut st = shared.lock().unwrap();
        st.after_edit(start, end, text, &doc.text, &res.new_text, None);
        let alerts = st.alerts.clone();
        let doc = st.doc.clone();
        drop(st);
        let _ = app.emit("host://alerts", &alerts);
        if let Some(d) = doc {
            let _ = app.emit("host://document", &d);
        }
    }
    Ok(res)
}

fn dock_side(app: &AppHandle) -> String {
    app.state::<Shared>().lock().unwrap().settings.dock_side.clone()
}

/// Slide the panel out from the edge tab and switch it to `view`. `focus` also
/// makes it the key window (tray menu); the edge tab and G button leave the
/// host app's text field focused.
pub fn open_panel_inner(app: &AppHandle, view: &str, focus: bool) {
    let side = dock_side(app);
    crate::overlay::set_tucked(app, &side, false, true, focus);
    let _ = app.emit_to("panel", "panel://view", json!({"view": view}));
}

/// Show the panel with the view that it has. "Report a Bug" opens over it.
pub(crate) fn show_panel(app: &AppHandle) {
    let side = dock_side(app);
    crate::overlay::set_tucked(app, &side, false, true, true);
}

/// Slide the panel away behind the edge tab.
pub fn tuck_panel_inner(app: &AppHandle) {
    let side = dock_side(app);
    crate::overlay::set_tucked(app, &side, true, true, false);
}

/// Whole-document variant that still honours an explicit `text` argument (tests, chat chips).
fn whole_args(args: &Value) -> Value {
    json!({"whole": true, "text": args["text"].clone()})
}

fn resolve_text(shared: &Shared, args: &Value) -> Result<(String, String, bool), String> {
    // returns (text, app_name, used_selection)
    if let Some(t) = args["text"].as_str() {
        if !t.trim().is_empty() {
            let app_name = shared.lock().unwrap().doc.as_ref().map(|d| d.app_name.clone()).unwrap_or_default();
            return Ok((t.to_string(), app_name, args["highlighted"] == true));
        }
    }
    let st = shared.lock().unwrap();
    let d = st.doc.as_ref().ok_or("Click into a text field first, then try again.")?;
    // The last text box is no longer in use: never send (and charge for) old text (row 7).
    if !d.active {
        return Err("GSpot is not reading a text box now. Click in the text box that you want to use, then try again.".into());
    }
    let selected = !args["whole"].as_bool().unwrap_or(false) && !d.selected_text.trim().is_empty();
    let text = if selected { &d.selected_text } else { &d.text };
    if text.trim().is_empty() {
        return Err(NO_TEXT.into());
    }
    // The panel hears of a new box or new text a moment later than the host: the answer must be for the words that it saw.
    let seen = &args["made_for"];
    if seen.is_object() && (seen["doc"] != d.id || seen["text"] != *text) {
        return Err("The text changed just now. Try again.".into());
    }
    Ok((text.clone(), d.app_name.clone(), selected))
}

/// Google Docs draws its text, so its field reads as empty: for a tool that the person started,
/// read the highlighted text by copy and pass it on as `text`. GSpot must never copy by itself:
/// AI Rewriter is not in the list, because it scans by itself, and the automatic run of Tone
/// Detector sends its own `text`. `highlight` is AI Chat asking for the words on a press.
#[cfg(windows)]
fn read_highlighted(shared: &Shared, name: &str, args: Value) -> Result<Value, String> {
    let started = matches!(name, "paraphrase" | "humanize" | "translate" | "explain" | "tone" | "reactions" | "detector" | "plagiarism" | "highlight");
    let Some((doc, el)) = doc_snapshot(shared) else { return Ok(args) };
    if !started || args["text"].is_string() || !doc.active || !doc.text.is_empty() {
        return Ok(args);
    }
    let Some((text, check)) = crate::uia::highlighted(&el, None).map_err(err)? else { return Ok(args) };
    if text.trim().is_empty() {
        return Err(NO_TEXT.into());
    }
    // The tools cut longer text, and Replace would then delete the rest of the highlight.
    // Counted as `features::clip` counts.
    if crate::textmap::past_limit(&text, 12_000).is_some() {
        return Err("The highlighted text is too long. Highlight 12,000 characters (about 2,000 words, a line break being one character) or fewer.".into());
    }
    let mut args = if args.is_object() { args } else { json!({}) };
    args["text"] = json!(text);
    args["highlighted"] = json!(true);
    // `Err`: Replace would refuse this highlight, and the panel says so before it is pressed.
    args["replace_blocked"] = json!(check.is_err());
    args["replace_note"] = json!(check.unwrap_or_else(Some));
    Ok(args)
}

/// The model configuration a feature actually calls: for publik API the key
/// and root come from the credential file the gate wrote (never from settings.json).
pub fn effective_llm(settings: &Settings) -> Result<LlmConfig, String> {
    match settings.llm.provider {
        Provider::Publik => {
            let cred = crate::publik::credential().ok_or("This computer is not signed in to publik. Quit and open GSpot again to sign in, or paste your own key in Settings → AI.")?;
            Ok(LlmConfig { provider: Provider::Publik, base_url: cred.base_url.clone(), api_key: cred.key.clone(), model: if settings.llm.model.trim().is_empty() { cred.model.clone() } else { settings.llm.model.clone() } })
        }
        Provider::Ollama => Ok(settings.llm.clone()),
        _ => {
            if settings.llm.api_key.trim().is_empty() {
                return Err("No API key yet. Open Settings → AI and paste your key, or turn on publik API.".into());
            }
            Ok(settings.llm.clone())
        }
    }
}

/// Spot check the connected document (or `text` for tests): sentence-level
/// Clarity suggestions merged into the alert list and re-anchored to whatever
/// the document says once the model answers.
/// Take the spot-check slot for the connected document: `Ok(None)` while
/// another check runs (synchronous, so no lock is held across an await).
fn claim_spot(shared: &Shared) -> Result<Option<(String, String, features::spotcheck::Cache)>, String> {
    let mut st = shared.lock().unwrap();
    let (id, text) = st.doc.as_ref().map(|d| (d.id.clone(), d.text.clone())).ok_or("Click into a text field first, then try again.")?;
    if text.trim().is_empty() {
        return Err(NO_TEXT.into());
    }
    if st.spot_running {
        return Ok(None);
    }
    st.spot_running = true;
    Ok(Some((id, text, st.spot_cache.clone())))
}

async fn spot_check_inner(app: &AppHandle, shared: &Shared, cfg: Option<&LlmConfig>, args: &Value) -> Result<Value, String> {
    if let Some(t) = args["text"].as_str().filter(|t| !t.trim().is_empty()) {
        let mut cache = features::spotcheck::Cache::new();
        let started = std::time::Instant::now();
        let depth = if args["auto"].as_bool().unwrap_or(false) { Depth::Auto } else { Depth::Full };
        let o = features::spotcheck::run(cfg, t, &mut cache, depth).await.map_err(err)?;
        let mut v = serde_json::to_value(o).unwrap();
        v["ms"] = json!(started.elapsed().as_millis() as u64);
        return Ok(v);
    }
    // A manual check that lands while the host's automatic one is running
    // waits for it (the cache then answers for every unchanged sentence).
    let mut waited = 0u32;
    let (doc_id, text, mut cache) = loop {
        match claim_spot(shared)? {
            Some(v) => break v,
            None => {
                waited += 1;
                if waited > 450 {
                    return Ok(json!({"busy": true}));
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    };
    // The Spot check button asks for everything, and the document stays that way until the
    // person moves to another field: accepting one suggestion must not hide the others.
    let depth = {
        let mut st = shared.lock().unwrap();
        st.spot_full |= !args["auto"].as_bool().unwrap_or(false);
        if st.spot_full { Depth::Full } else { Depth::Auto }
    };
    let started = std::time::Instant::now();
    let result = features::spotcheck::run(cfg, &text, &mut cache, depth).await;
    let mut st = shared.lock().unwrap();
    st.spot_running = false;
    st.spot_cache = cache;
    let o = result.map_err(err)?;
    let same_doc = st.doc.as_ref().map(|d| d.id == doc_id).unwrap_or(false);
    if !same_doc {
        return Ok(json!({"stale": true, "checked": o.checked}));
    }
    let mut alerts = o.alerts.clone();
    if let Some(d) = st.doc.clone() {
        if d.text != text {
            features::spotcheck::re_anchor(&mut alerts, &d.text);
        }
        // Only alerts whose words are still in the text: a fixed word must not come back.
        st.all_alerts.retain(|a| crate::textmap::slice_utf16(&d.text, a.u16_start, a.u16_end) == a.original);
    }
    st.spot_alerts = alerts;
    st.spot_doc_id = doc_id;
    st.alerts = st.visible_alerts();
    let list = st.alerts.clone();
    drop(st);
    let _ = app.emit("host://alerts", &list);
    Ok(json!({
        "sentences": o.sentences, "checked": o.checked, "from_cache": o.from_cache, "batches": o.batches,
        "skipped": o.skipped, "rejected": o.rejected, "rejections": o.rejections, "suggestions": o.alerts.len(), "ms": started.elapsed().as_millis() as u64,
    }))
}

/// Host-driven spot check: the host loop calls this once typing pauses, for
/// any panel view (or a tucked panel). Errors go to the log, not the user.
pub async fn spot_check_auto(app: AppHandle, shared: Shared, cfg: LlmConfig) {
    if let Err(e) = spot_check_inner(&app, &shared, Some(&cfg), &json!({"auto": true})).await {
        log::warn!("auto spot check: {e}");
    }
}

pub async fn run_feature_inner(app: &AppHandle, shared: &Shared, name: &str, args: Value) -> Result<Value, String> {
    let settings: Settings = shared.lock().unwrap().settings.clone();
    let llm_cfg = effective_llm(&settings);
    let cfg = llm_cfg.clone().unwrap_or_else(|_| settings.llm.clone());
    let needs_llm = !matches!(name, "create_audience" | "rewriter_scan" | "plagiarism" | "score" | "spot_check");
    if needs_llm {
        llm_cfg.clone()?;
    }
    #[cfg(windows)]
    let args = read_highlighted(shared, name, args)?;
    let mut out = match name {
        // Without a model the spot check still runs its deterministic wordy-phrase rewrites.
        "spot_check" => spot_check_inner(app, shared, llm_cfg.as_ref().ok(), &args).await?,
        "paraphrase" => {
            let (text, _, sel) = resolve_text(shared, &args)?;
            let style = args["style"].as_str().unwrap_or("Professional");
            let mut v = features::paraphrase(&cfg, &text, style).await.map_err(err)?;
            v["used_selection"] = json!(sel);
            v
        }
        "humanize" => {
            let (text, _, sel) = resolve_text(shared, &args)?;
            let mut v = features::humanize(&cfg, &text, args["voice_name"].as_str().unwrap_or("The Everyday Voice"), args["voice_description"].as_str().unwrap_or("")).await.map_err(err)?;
            v["used_selection"] = json!(sel);
            v
        }
        "create_voice" => {
            let sample = args["sample"].as_str().map(String::from).unwrap_or_else(|| resolve_text(shared, &whole_args(&args)).map(|t| t.0).unwrap_or_default());
            let v = features::create_voice(&cfg, &sample, args["name"].as_str().unwrap_or("")).await.map_err(err)?;
            let voice = settings::Voice { id: format!("v{}", chrono::Utc::now().timestamp_millis()), name: v["name"].as_str().unwrap_or("My voice").into(), description: v["description"].as_str().unwrap_or("").into(), custom: true };
            let mut st = shared.lock().unwrap();
            st.settings.custom_voices.push(voice.clone());
            let _ = settings::save(&st.settings);
            serde_json::to_value(voice).unwrap()
        }
        "reactions" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            features::reader_reactions(&cfg, &text, args["audience"].as_str().unwrap_or("Online followers"), args["audience_desc"].as_str().unwrap_or("")).await.map_err(err)?
        }
        "create_audience" => {
            let a = settings::Audience { id: format!("a{}", chrono::Utc::now().timestamp_millis()), name: args["name"].as_str().unwrap_or("My audience").into(), description: args["description"].as_str().unwrap_or("").into(), custom: true };
            let mut st = shared.lock().unwrap();
            st.settings.custom_audiences.push(a.clone());
            let _ = settings::save(&st.settings);
            serde_json::to_value(a).unwrap()
        }
        "translate" => {
            let (text, _, sel) = resolve_text(shared, &args)?;
            let mut v = features::translate(&cfg, &text, args["target"].as_str().unwrap_or(&settings.target_language)).await.map_err(err)?;
            v["used_selection"] = json!(sel);
            v
        }
        "explain" => {
            let (text, _, sel) = resolve_text(shared, &args)?;
            let mut v = features::explain(&cfg, &text, !sel).await.map_err(err)?;
            v["used_selection"] = json!(sel);
            v
        }
        "tone" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            features::tone(&cfg, &text).await.map_err(err)?
        }
        "detector" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            features::detector::detect(&cfg, &text).await.map_err(err)?
        }
        "rewriter_scan" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            let found = crate::aiphrases::find(&text);
            let words = crate::score::word_count(&text);
            json!({"phrases": found, "words": words, "too_short": words < 8})
        }
        "rewrite_phrase" => features::rewrite_phrase(&cfg, args["sentence"].as_str().unwrap_or(""), args["phrase"].as_str().unwrap_or("")).await.map_err(err)?,
        "summarize" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            json!({"summary": features::summarize(&cfg, &text).await.map_err(err)?})
        }
        "plagiarism" => {
            let (text, _, _) = resolve_text(shared, &whole_args(&args))?;
            features::plagiarism::check(&settings.search, crate::publik::search_credential(&settings).as_ref(), &text).await.map_err(err)?
        }
        "score" => {
            let st = shared.lock().unwrap();
            let d = st.doc.as_ref().ok_or("Click into a text field first.")?;
            serde_json::to_value(crate::score::compute(&d.text, &st.alerts)).unwrap()
        }
        // Only reads: the words come back as `original`, or the error says that there are none.
        "highlight" => {
            resolve_text(shared, &args)?;
            json!({})
        }
        "ping_llm" => {
            let r = llm::complete(&cfg, "Reply with the single word: pong", &[llm::msg("user", "ping")], false, 0.0).await.map_err(err)?;
            json!({"reply": r})
        }
        _ => return Err(format!("unknown feature {name}")),
    };
    if args["highlighted"] == true {
        // The panel shows what Replace will put in.
        #[cfg(windows)]
        for field in ["rewritten", "translation"] {
            if let (Some(source), Some(answer)) = (args["text"].as_str(), out[field].as_str()) {
                let shown = crate::uia::as_put(source, answer);
                out[field] = json!(shown);
            }
        }
        out["original"] = args["text"].clone();
        out["replace_note"] = args["replace_note"].clone();
        out["replace_blocked"] = args["replace_blocked"].clone();
    }
    let _ = app;
    Ok(out)
}

#[tauri::command]
pub fn get_state(state: State<'_, Shared>) -> Value {
    let st = state.lock().unwrap();
    json!({
        "doc": st.doc,
        "alerts": st.alerts,
        "status": st.status,
        "settings": st.settings,
        "history": st.history,
        "score": st.doc.as_ref().map(|d| crate::score::compute(&d.text, &st.alerts)),
        "initials": settings::initials(&st.settings.user_name),
        "publik": crate::publik::status(&st.settings),
        "spot_running": st.spot_running,
    })
}

// The paste can wait seconds for another program: on Windows, not on the thread that draws the windows.
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub fn accept_alert(app: AppHandle, state: State<'_, Shared>, id: String, suggestion: Option<usize>) -> Result<crate::apply::ApplyResult, String> {
    // One after the other, as on that thread: the next Accept looks for its words after this change.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    accept_alert_inner(&app, &state, &id, suggestion.unwrap_or(0))
}

#[tauri::command]
pub fn dismiss_alert(app: AppHandle, state: State<'_, Shared>, id: String) -> Result<(), String> {
    dismiss_alert_inner(&app, &state, &id)
}

/// The words that an answer is for, at `start..end` of the text box `doc`, as the panel saw them.
#[derive(serde::Deserialize)]
pub struct MadeFor {
    doc: String,
    text: String,
}

// Google Docs can take seconds to answer: on Windows, not on the thread that draws the windows.
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub fn replace_range(app: AppHandle, state: State<'_, Shared>, start: usize, end: usize, text: String, source: Option<String>, made_for: MadeFor) -> Result<crate::apply::ApplyResult, String> {
    // The panel looked already, but it hears of a new box a moment later than the host.
    let is_there = |d: &HostDoc| d.id == made_for.doc && crate::textmap::slice_utf16(&d.text, start, end) == made_for.text;
    if source.is_none() && !state.lock().unwrap().doc.as_ref().is_some_and(is_there) {
        return Err(OTHER_TEXT.into());
    }
    // The tools trim their answers: the spaces and line breaks around the replaced words stay.
    let was = &made_for.text;
    let text = format!("{}{}{}", &was[..was.len() - was.trim_start().len()], text.trim(), &was[was.trim_end().len()..]);
    replace_range_inner(&app, &state, start, end, &text, source.as_deref())
}

#[tauri::command]
pub async fn run_feature(app: AppHandle, state: State<'_, Shared>, name: String, args: Value) -> Result<Value, String> {
    let shared = state.inner().clone();
    run_feature_inner(&app, &shared, &name, args).await
}

#[tauri::command]
pub async fn chat_send(app: AppHandle, state: State<'_, Shared>, req_id: String, messages: Value) -> Result<String, String> {
    let (cfg, system) = {
        let st = state.lock().unwrap();
        let (doc_text, app_name, sel) = st.doc.as_ref().map(|d| (d.text.clone(), d.app_name.clone(), d.selected_text.clone())).unwrap_or_default();
        (effective_llm(&st.settings), features::chat_system(&st.settings.user_name, &app_name, &doc_text, &sel))
    };
    let cfg = match cfg {
        Ok(c) => c,
        Err(e) => {
            let _ = app.emit_to("panel", "llm://chunk", json!({"req_id": req_id, "delta": "", "done": true, "error": e}));
            return Err(e);
        }
    };
    let msgs = features::as_messages(&messages);
    let app2 = app.clone();
    let rid = req_id.clone();
    let result = llm::stream(&cfg, &system, &msgs, 0.5, |delta| {
        let _ = app2.emit_to("panel", "llm://chunk", json!({"req_id": rid, "delta": delta, "done": false}));
    })
    .await;
    match result {
        Ok(full) => {
            let _ = app.emit_to("panel", "llm://chunk", json!({"req_id": req_id, "delta": "", "done": true}));
            Ok(full)
        }
        Err(e) => {
            let _ = app.emit_to("panel", "llm://chunk", json!({"req_id": req_id, "delta": "", "done": true, "error": e.to_string()}));
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, Shared>) -> Settings {
    state.lock().unwrap().settings.clone()
}

#[tauri::command]
pub fn set_settings(app: AppHandle, state: State<'_, Shared>, settings: Settings) -> Result<(), String> {
    // Docking moves the panel to the edge. On Windows that is only for a new side: after any other
    // setting it jumped over the document, out from under the pointer, and could fold.
    let redock;
    {
        let mut st = state.lock().unwrap();
        let before = st.settings.llm.provider.clone();
        redock = cfg!(not(windows)) || st.settings.dock_side != settings.dock_side;
        st.settings = settings.clone();
        settings::save(&st.settings).map_err(err)?;
        // Re-apply the dismissed filter.
        st.alerts = st.visible_alerts();
        // Settings → AI is the same answer the gate asked for: keep the two in step.
        crate::publik::sync_choice(&before, &st.settings.llm.provider);
    }
    if redock {
        crate::overlay::dock_panel(&app, &settings.dock_side);
    }
    let _ = app.emit("settings://changed", &settings);
    Ok(())
}

#[tauri::command]
pub fn get_history(state: State<'_, Shared>) -> Vec<crate::history::Session> {
    state.lock().unwrap().history.clone()
}

#[tauri::command]
pub fn open_panel(app: AppHandle, view: Option<String>, focus: Option<bool>) {
    open_panel_inner(&app, view.as_deref().unwrap_or("review"), focus.unwrap_or(false));
}

#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    tuck_panel_inner(&app);
}

#[tauri::command]
pub fn tuck_panel(app: AppHandle) {
    tuck_panel_inner(&app);
}

#[tauri::command]
pub fn permission_prompt() -> bool {
    crate::platform::prompt_trust()
}

#[tauri::command]
pub fn permission_status() -> bool {
    crate::platform::is_trusted()
}

#[tauri::command]
pub fn card_size(state: State<'_, Shared>, id: String, w: f64, h: f64) {
    state.lock().unwrap().card.size = Some((id, w, h));
}

/// Accept or Dismiss was pressed on the card.
#[tauri::command]
pub fn card_close(state: State<'_, Shared>) {
    state.lock().unwrap().card.close = true;
}

/// The card was clicked. On macOS a click on any of our windows brings GSpot to the front;
/// hand the front back, so the person can type on. Windows keeps the focus where it was.
#[tauri::command]
pub fn card_clicked(state: State<'_, Shared>) {
    let pid = state.lock().unwrap().doc.as_ref().map(|d| d.pid);
    #[cfg(target_os = "macos")]
    if let Some(pid) = pid {
        crate::ax::activate_app(pid);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pid;
}

#[tauri::command]
pub fn open_url(url: String) {
    open_url_inner(&url);
}

/// Open a link or settings page with the system's handler.
pub fn open_url_inner(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(windows)]
    {
        // url.dll hands the URL to the default browser without a shell, so
        // `&` in a query string is not read as a command separator.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).creation_flags(CREATE_NO_WINDOW).spawn();
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[tauri::command]
pub fn ui_ready(state: State<'_, Shared>, label: String) {
    let mut st = state.lock().unwrap();
    if !st.ui_ready.contains(&label) {
        st.ui_ready.push(label);
    }
}

#[tauri::command]
pub fn ui_log(state: State<'_, Shared>, message: String) {
    log::warn!("ui: {message}");
    let mut st = state.lock().unwrap();
    st.ui_log.push(message);
    if st.ui_log.len() > 50 {
        st.ui_log.remove(0);
    }
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

// ---------------------------------------------------------------- publik API + key set-up

/// Persist a settings change made on the Rust side and tell every window.
fn save_settings(app: &AppHandle, shared: &Shared, f: impl FnOnce(&mut Settings)) -> Settings {
    let mut st = shared.lock().unwrap();
    f(&mut st.settings);
    let _ = settings::save(&st.settings);
    st.alerts = st.visible_alerts();
    let s = st.settings.clone();
    drop(st);
    let _ = app.emit("settings://changed", &s);
    s
}

pub fn publik_status_inner(shared: &Shared) -> Value {
    let st = shared.lock().unwrap();
    crate::publik::status(&st.settings)
}

/// The user tapped "Turn on publik API" on the disclosure: select this computer's
/// publik key (the gate signed it in at start) and remember the answer for the gate.
pub async fn publik_accept_inner(app: &AppHandle, shared: &Shared) -> Result<Value, String> {
    let existing = crate::publik::credential().ok_or("This computer is not signed in to publik. Quit and open GSpot again to sign in.")?;
    save_settings(app, shared, |s| {
        s.llm = LlmConfig { provider: Provider::Publik, base_url: existing.base_url.clone(), api_key: String::new(), model: existing.model.clone() };
        s.publik.disclosure_version = crate::publik::DISCLOSURE_VERSION;
        s.publik.first_run_owed = false;
    });
    crate::publik::set_choice(Some("publik"));
    let _ = tauri::async_runtime::spawn_blocking(crate::publik::refresh_wallet).await;
    Ok(publik_status_inner(shared))
}

pub fn publik_dismiss_first_run_inner(app: &AppHandle, shared: &Shared) -> Value {
    save_settings(app, shared, |s| s.publik.first_run_owed = false);
    publik_status_inner(shared)
}

/// Forget this computer's key: the sign-in goes, the model setting moves to an own
/// key, and the next start shows Sign in with publik again.
pub fn publik_forget_inner(app: &AppHandle, shared: &Shared) -> Value {
    crate::publik::forget_credential();
    save_settings(app, shared, |s| {
        s.publik.first_run_owed = false;
        crate::publik::apply_choice(s, Some("own_key"));
    });
    publik_status_inner(shared)
}

pub async fn publik_refresh_inner(shared: &Shared) -> Result<Value, String> {
    let _ = tauri::async_runtime::spawn_blocking(crate::publik::refresh_wallet).await;
    Ok(publik_status_inner(shared))
}

/// Bring-your-own-key with one field: detect the provider from the key's
/// prefix, list the account's models, pick a sensible default, and ping it.
pub async fn probe_key_inner(key: &str) -> Result<Value, String> {
    let k = key.trim();
    if k.is_empty() {
        return Err("Paste a key first.".into());
    }
    let (provider, base, prefs): (Provider, &str, &[&str]) = if k.starts_with("sk-ant-") {
        (Provider::Anthropic, "https://api.anthropic.com", &["claude-sonnet-5-5", "claude-sonnet-4-5", "claude-opus-5-5", "claude-haiku-4-5", "claude-3-5-sonnet"])
    } else if k.starts_with("sk-or-") {
        (Provider::OpenAI, "https://openrouter.ai/api/v1", &["openai/gpt-5.6-terra", "anthropic/claude-sonnet-5-5", "openai/gpt-5.5", "openai/gpt-4o-mini", "openai/gpt-4o"])
    } else if k.starts_with("gsk_") {
        (Provider::OpenAI, "https://api.groq.com/openai", &["llama-3.3-70b-versatile", "llama-3.1-8b-instant", "mixtral-8x7b-32768"])
    } else if k.starts_with("AIza") {
        (Provider::OpenAI, "https://generativelanguage.googleapis.com/v1beta/openai", &["gemini-2.5-flash", "gemini-2.5-pro", "gemini-2.0-flash"])
    } else {
        (Provider::OpenAI, "https://api.openai.com", &["gpt-5.6-terra", "gpt-5.6-luna", "gpt-5.5", "gpt-4.1-mini", "gpt-4o-mini", "gpt-4o"])
    };
    let mut cfg = LlmConfig { provider: provider.clone(), base_url: base.into(), api_key: k.into(), model: String::new() };
    let models = match provider {
        Provider::Anthropic => llm::anthropic_models(&cfg).await,
        _ => llm::openai_models(&cfg).await,
    }
    .map_err(|e| format!("The key was not accepted: {e}"))?;
    let pick = prefs
        .iter()
        .find(|p| models.iter().any(|m| m == *p))
        .map(|s| s.to_string())
        .or_else(|| prefs.iter().find_map(|p| models.iter().find(|m| m.starts_with(p)).cloned()))
        .or_else(|| models.iter().find(|m| !m.contains("embed") && !m.contains("whisper") && !m.contains("tts") && !m.contains("image")).cloned())
        .ok_or("The key works, but no chat model is available on it.")?;
    cfg.model = pick;
    let reply = llm::complete(&cfg, "Reply with the single word: pong", &[llm::msg("user", "ping")], false, 0.0).await.map_err(|e| format!("The key works but the model test failed: {e}"))?;
    Ok(json!({
        "provider": serde_json::to_value(&provider).unwrap(),
        "base_url": base,
        "model": cfg.model,
        "models": models.len(),
        "reply": reply.trim(),
    }))
}

/// Is a local Ollama running, and which model would the e2e rig use? Debug
/// probe only (`/ollama`): the product offers no local model.
pub async fn detect_ollama_inner() -> Value {
    let base = "http://127.0.0.1:11434";
    let models = llm::ollama_models(base).await.unwrap_or_default();
    let prefs = ["qwen2.5:7b", "qwen3:8b", "llama3.1:8b", "gemma3:4b", "qwen2.5:3b", "mistral:7b"];
    let pick = prefs
        .iter()
        .find(|p| models.iter().any(|m| m == *p))
        .map(|s| s.to_string())
        .or_else(|| models.iter().find(|m| !m.contains("embed") && !m.contains("smollm")).cloned())
        .or_else(|| models.first().cloned());
    json!({"running": !models.is_empty(), "base_url": base, "models": models, "pick": pick})
}

#[tauri::command]
pub fn publik_status(state: State<'_, Shared>) -> Value {
    publik_status_inner(&state)
}

#[tauri::command]
pub async fn publik_accept_disclosure(app: AppHandle, state: State<'_, Shared>) -> Result<Value, String> {
    let shared = state.inner().clone();
    publik_accept_inner(&app, &shared).await
}

#[tauri::command]
pub fn publik_dismiss_first_run(app: AppHandle, state: State<'_, Shared>) -> Value {
    publik_dismiss_first_run_inner(&app, &state)
}

#[tauri::command]
pub fn publik_forget(app: AppHandle, state: State<'_, Shared>) -> Value {
    publik_forget_inner(&app, &state)
}

#[tauri::command]
pub async fn publik_refresh(state: State<'_, Shared>) -> Result<Value, String> {
    let shared = state.inner().clone();
    publik_refresh_inner(&shared).await
}

#[tauri::command]
pub async fn probe_key(key: String) -> Result<Value, String> {
    probe_key_inner(&key).await
}

