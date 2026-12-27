import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { noteError } from "./report";
import type { AppState, KeyProbe, MadeFor, PublikStatus, Settings, Session } from "./types";

// Outside Tauri (a plain browser, used for layout screenshots and tests) the
// commands answer from a fixture instead of the host.
export const hasTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
const call: typeof tauriInvoke = hasTauri
  ? tauriInvoke
  : (async (cmd: string, args?: Record<string, unknown>) => (await import("./mock")).mockInvoke(cmd, args)) as typeof tauriInvoke;
// What fails here is what the app shows: its headline goes with a bug report.
const invoke = <T>(cmd: string, args?: Record<string, unknown>) => call<T>(cmd, args).catch((e) => { noteError(e); throw e; });

export const ipc = {
  getState: () => invoke<AppState>("get_state"),
  acceptAlert: (id: string, suggestion = 0) => invoke<{ method: string; new_text: string }>("accept_alert", { id, suggestion }),
  dismissAlert: (id: string) => invoke<void>("dismiss_alert", { id }),
  /** Puts the answer `text` in the place of the words that it was made for, and only there. `source`: those
   *  words, when the host read them by copy (Google Docs on Windows). */
  replaceRange: (text: string, madeFor: MadeFor, source?: string) => invoke<{ method: string; new_text: string }>("replace_range", { start: madeFor.start, end: madeFor.end, text, source, madeFor }),
  runFeature: <T = any>(name: string, args: Record<string, unknown> = {}) => invoke<T>("run_feature", { name, args }),
  chatSend: (reqId: string, messages: { role: string; content: string }[]) => invoke<string>("chat_send", { reqId, messages }),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { settings }),
  getHistory: () => invoke<Session[]>("get_history"),
  openPanel: (view?: string, focus = false) => invoke<void>("open_panel", { view, focus }),
  hidePanel: () => invoke<void>("hide_panel"),
  tuckPanel: () => invoke<void>("tuck_panel"),
  permissionPrompt: () => invoke<boolean>("permission_prompt"),
  permissionStatus: () => invoke<boolean>("permission_status"),
  cardSize: (id: string, w: number, h: number) => invoke<void>("card_size", { id, w, h }),
  cardClose: () => invoke<void>("card_close"),
  cardClicked: () => invoke<void>("card_clicked"),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  publikStatus: () => invoke<PublikStatus>("publik_status"),
  publikAccept: () => invoke<PublikStatus>("publik_accept_disclosure"),
  publikDismissFirstRun: () => invoke<PublikStatus>("publik_dismiss_first_run"),
  publikForget: () => invoke<PublikStatus>("publik_forget"),
  publikRefresh: () => invoke<PublikStatus>("publik_refresh"),
  probeKey: (key: string) => invoke<KeyProbe>("probe_key", { key }),
  quit: () => invoke<void>("quit_app"),
};

export function on<T>(event: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  if (!hasTauri) return Promise.resolve(() => {});
  return listen<T>(event, (e) => cb(e.payload));
}
