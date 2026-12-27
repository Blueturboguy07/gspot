// "Report a Bug" in the panel. publik-report.js draws the button and the page; the call to publik is in Rust
// (src-tauri/src/publik_report.rs). GSpot reads the text of other apps: nothing here may give that text to the page.
// The names of pages are fixed words, and of an error only its headline goes in.
import "./publik-report.js";
import { invoke } from "@tauri-apps/api/core";

/** An error that the app shows, without what a model or a server wrote after its headline. */
export const headline = (error: unknown) => String(error).replace(/(did not return JSON|Ollama error[^:]*):[\s\S]*$/, "$1").replace(/\s*[{<][\s\S]*$/, "");

export const noteError = (error: unknown) => globalThis.PublikReport?.note(headline(error));

const pages: string[] = [];
/** A page of the panel that the person opened, by its fixed name. */
export const opened = (page: string) => void pages.push(page);

const colors: PublikReportColors = { bg: "var(--bg-base)", surface: "var(--bg-subdued)", text: "var(--text-base)", muted: "var(--text-subdued)", line: "var(--border-subdued)", font: "var(--font-sans)" };
type Info = { version: string; os: string | null; draft: { text: string; email: string } };
let ready: Promise<unknown> | null = null;

/** Name, version, system, the call and the text that is not sent yet. The button comes from <BugButton>. */
export function setupReport() {
  if (ready) return ready;
  const mount = (more: PublikReportOptions) => PublikReport.mount({ target: null, ...more });
  const send = (report: PublikReportData) => invoke<PublikReportAnswer>("publik_report", { report });
  // errors: false, because an error of a tool can carry words that the person wrote. noteError() gives the headline.
  mount({ app: "GSpot", errors: false, colors, pages, signedIn: true, send });
  window.addEventListener("error", (e) => noteError(e.message));
  return (ready = invoke<Info>("publik_report_info")
    .then(({ version, os, draft }) => {
      // The module takes a kept text only from this bridge. Rust holds it, because the window of the page before
      // the sign-in is not the panel.
      const keep = (draft: Info["draft"]) => void invoke("publik_report_keep", draft).catch(() => {});
      Object.assign(globalThis, { publikReportBridge: { info: { draft }, send, keep, onOpen: () => {} } });
      mount({ version, os: os ?? undefined });
    })
    .catch(() => {}));
}

/** Opens the page when a menu asked for it, also when it asked before this window was ready. */
export const openIfAsked = () =>
  setupReport()
    .then(() => invoke<boolean>("publik_report_asked"))
    .then((asked) => asked && PublikReport.openReport())
    .catch(() => {});
