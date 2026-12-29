// @vitest-environment jsdom
// The panel, used by hand next to Google Docs and next to ordinary text boxes. The person clicks
// what is on the screen; the host is a stand-in that keeps to the contract of `lib/ipc.ts`:
// Google Docs answers no text, so on Windows a tool that is sent no `text` there makes the host
// press Ctrl+C. The stand-in counts those presses and keeps a real page, so that each test looks at
// what happened to the document of the person and not at how the panel works inside.
import { act } from "react";
import type { Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppState, Doc } from "../lib/types";

// The bug button needs a real browser (colors, boxes); here it is a stand-in. ci and report.test.ts look at it.
vi.mock("../lib/publik-report.js", () => { (globalThis as any).PublikReport = { mount: () => () => {}, openReport: () => {}, note: () => {}, step: () => () => {} }; return {}; });

const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";

const NOTE = "Last week we met the new supplier and we agreed on a price that works for both of us.";
const FIRST = "The river was high that spring, and nobody in the village slept well.";
const SECOND = "My grandmother kept a bag packed next to the door until May.";

const TOOLS = ["paraphrase", "humanize", "translate", "explain", "tone", "reactions", "detector", "plagiarism"];

/** Every tool: where it is in the rail, what the person presses to start it, and its name for the host. */
const EIGHT = [
  { tool: "Paraphraser", start: "Professional", feature: "paraphrase" },
  { tool: "Humanizer", start: "The Naturalist", feature: "humanize" },
  { tool: "Translate", start: "Translate all", feature: "translate" },
  { tool: "Explain It", start: "Explain the whole page", feature: "explain" },
  { tool: "Tone Detector", start: "Check highlighted text", feature: "tone" },
  { tool: "Reader Reactions", start: "Predict reactions", feature: "reactions" },
  { tool: "AI Detector", start: "Check this text", feature: "detector" },
  { tool: "Plagiarism", start: "Check this text", feature: "plagiarism" },
] as const;
/** The same in Google Docs, where Explain It and Translate say that they work on the highlight. */
const IN_DOCS = EIGHT.map((e) => (e.tool === "Explain It" ? { ...e, start: "Explain highlighted text" } : e.tool === "Translate" ? { ...e, start: "Translate highlighted text" } : e));
/** The three tools with a Replace button: as they start in Google Docs, and as they start in Notepad. */
const REWRITERS = IN_DOCS.slice(0, 3);
const NOTEPAD_REWRITERS = EIGHT.slice(0, 3);

interface Box { id: string; app: string; docs: boolean; /** Google Docs only. */ page: { before: string; highlight: string; after: string }; /** Ordinary boxes. */ text: string; selection: [number, number] }

const googleDoc = (highlight: string, before = "Chapter one.\n\n", after = "\n\nChapter two."): Box => ({ id: "docs", app: "Microsoft Edge", docs: true, page: { before, highlight, after }, text: "", selection: [0, 0] });
const notepad = (text: string, id = "notepad"): Box => ({ id, app: "Notepad", docs: false, page: { before: "", highlight: "", after: "" }, text, selection: [0, 0] });
const pageText = (b: Box) => (b.docs ? b.page.before + b.page.highlight + b.page.after : b.text);

const answerFor = (feature: string, text: string) => `${feature} answer for [${text}]`;

class Desktop {
  front: Box;
  /** What Ctrl+C read, one entry for each press. */
  copies: string[] = [];
  runs: { feature: string; text: string }[] = [];
  held: (() => void)[] = [];
  hold = false;
  /** What the host says Replace will lose or refuse, read from the formatting of the highlight. */
  note: string | null = null;
  /** The host says that Replace would refuse this highlight. */
  blocked = false;
  /** What AI Chat sent to the model: the last message of each send. */
  chats: string[] = [];
  /** How often the panel asked the host to replace; `holdReplace` keeps each call open. */
  replaces = 0;
  holdReplace = false;
  /** The host refuses the next Replace with this sentence and changes nothing. */
  refusal: string | null = null;
  /** What the host answers to the next tools; `null` for `answerFor` of the text. */
  answer: string | null = null;
  /** How the host says it wrote; `null` for the way it writes to the box in front. */
  method: "ax" | "paste" | null = null;
  /** What the panel sent with each Replace. */
  sent: string[] = [];
  settings: Record<string, unknown> = {
    llm: { provider: "publik", base_url: "", api_key: "", model: "m" }, dock_side: "left", rail_side: "right", user_name: "Ann Lee", search: { brave_key: "" },
    custom_voices: [], custom_audiences: [], dismissed: [], target_language: "Spanish", citation_style: "MLA", show_gbutton: true, show_underlines: true,
    onboarded: true, auto_spot_check: true, keep_panel_open: false, publik: { disclosure_version: 1, first_run_owed: false }, skip_apps: [],
  };
  emit: (event: string, payload: unknown) => Promise<void> = async () => {};
  constructor(first: Box, private windows: boolean) { this.front = first; }

  doc(active = true): Doc {
    const b = this.front;
    const frame = { x: 0, y: 0, w: 600, h: 400 };
    return { id: b.id, app_name: b.app, bundle_id: b.docs ? "msedge.exe" : "notepad.exe", pid: 7, role: "Edit", text: b.text, sel_start: b.selection[0], sel_end: b.selection[1],
      selected_text: b.text.slice(...b.selection), frame, visible: frame, version: 1, active, truncated: false };
  }
  state(): AppState {
    return { doc: this.doc(), alerts: [], history: [], score: null, initials: "AL", spot_running: false, settings: this.settings, publik: { notice: null },
      status: { trusted: true, frontmost: this.front.app, frontmost_bid: "", skipped: false, skip_built_in: false, has_doc: true, linting: false } } as unknown as AppState;
  }

  async invoke(cmd: string, args: any): Promise<unknown> {
    if (cmd === "get_state") return this.state();
    if (cmd === "get_settings") return this.settings;
    if (cmd === "run_feature") return this.run(args.name, args.args ?? {});
    if (cmd === "replace_range") {
      this.replaces++;
      if (this.holdReplace) await new Promise<void>((done) => this.held.push(done));
      return this.replace(args);
    }
    if (cmd === "chat_send") { this.chats.push(args.messages.at(-1).content); return args.reqId; }
    return null;
  }

  private async run(feature: string, args: any): Promise<unknown> {
    // The read that AI Chat asks for: the highlight, the same way as the tools read it.
    if (feature === "highlight") {
      const read = this.front.page.highlight;
      this.copies.push(read);
      if (this.hold) await new Promise<void>((done) => this.held.push(done));
      if (!read.trim()) throw "GSpot sees no text here. Highlight your text first.";
      return { original: read, used_selection: true };
    }
    if (!TOOLS.includes(feature)) return { phrases: [], words: 0, too_short: true };
    const b = this.front;
    let text: string; let original: string | undefined; let selection = false;
    if (typeof args.text === "string") text = args.text;
    else if (b.docs && this.windows) {
      this.copies.push(b.page.highlight);
      if (!b.page.highlight.trim()) throw "GSpot sees no text here. Highlight your text first.";
      if ([...b.page.highlight].length > 12_000) throw "The highlighted text is too long. Highlight 12,000 characters or fewer.";
      text = original = b.page.highlight; selection = true;
    } else if (!args.whole && b.selection[1] > b.selection[0]) { text = b.text.slice(...b.selection); selection = true; }
    else text = b.text;
    this.runs.push({ feature, text });
    if (this.hold) await new Promise<void>((done) => this.held.push(done));
    const said = this.answer ?? answerFor(feature, text);
    return {
      rewritten: said, translation: said, explanation: said, summary: feature === "paraphrase" ? "Here you are." : said, verdict: said, voice: "a voice", style: "", detected_language: "English",
      idioms: [], terms: [], changes: [], tones: [{ name: "Calm", confidence: 0.6 }], remember: [], ask: [], audience: "", authenticity: 80, ai_likelihood: 20, reasons: [], most_ai_sentence: "",
      signals: { burstiness: 0.5, avg_sentence_len: 12, ai_phrases_per_100w: 0, human_markers: 1 }, method: "a test", overall_pct: 10, queries: ["q"], words: 20,
      sources: feature === "plagiarism" ? [{ url: "https://example.com", title: said, site: "example.com", matched_words: 3, matched_pct: 10, snippet: "", citations: { APA: "", MLA: "" } }] : [],
      used_selection: selection, ...(original === undefined ? {} : { original, replace_note: this.note, replace_blocked: this.blocked }),
    };
  }

  private replace(a: { start: number; end: number; text: string; source?: string | null }) {
    const b = this.front;
    if (this.refusal !== null) throw this.refusal;
    this.sent.push(a.text);
    if (a.source != null) {
      if (!b.docs || b.page.highlight !== a.source) throw "The highlighted text is not the text that this answer is for. Highlight that text again, then press Replace.";
      b.page = { before: b.page.before + a.text, highlight: "", after: b.page.after };
      return { method: this.method ?? "paste", new_text: a.text };
    }
    // Without `source` the host writes to the box in front. In Google Docs that is a paste over whatever is highlighted.
    if (b.docs) b.page = { before: b.page.before + a.text, highlight: "", after: b.page.after };
    else b.text = b.text.slice(0, a.start) + a.text + b.text.slice(a.end);
    return { method: this.method ?? (b.docs ? "paste" : "ax"), new_text: a.text };
  }
}

let desk: Desktop;
let root: Root | null = null;
let screen: HTMLElement;

const settle = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

async function openPanel(first: Box, agent = WINDOWS): Promise<void> {
  vi.resetModules();
  Object.defineProperty(window.navigator, "userAgent", { value: agent, configurable: true });
  desk = new Desktop(first, agent === WINDOWS);
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, args) => desk.invoke(cmd, args) as any, { shouldMockEvents: true });
  const events = await import("@tauri-apps/api/event");
  desk.emit = (event, payload) => events.emit(event, payload);
  const { createElement } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { Panel } = await import("./Panel");
  root = createRoot(screen);
  await act(async () => { root!.render(createElement(Panel)); });
  await settle(50);
}

const buttons = () => [...screen.querySelectorAll("button")];
function button(label: string): HTMLButtonElement {
  const exact = buttons().filter((b) => b.textContent!.trim() === label || b.title === label);
  const found = exact.length ? exact : buttons().filter((b) => b.textContent!.includes(label));
  if (!found.length) throw new Error(`no button "${label}" on the screen: ${buttons().map((b) => b.textContent || b.title).join(" | ")}`);
  return found[0]!;
}
const press = async (label: string) => { const b = button(label); await act(async () => { b.click(); }); await settle(10); };
const open = press;
const shown = () => screen.textContent ?? "";
const toast = () => screen.querySelector(".toast")?.textContent ?? "";
/** The person clicks in another box. */
const clickInto = async (box: Box) => { desk.front = box; await act(async () => { await desk.emit("host://document", desk.doc()); }); await settle(10); };
/** The answer to the n-th run that still waits arrives. */
const answerArrives = async (n = 0) => { const [done] = desk.held.splice(n, 1); await act(async () => { done!(); }); await settle(10); };

beforeEach(() => {
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  vi.useFakeTimers();
  Element.prototype.scrollTo ??= () => {};
  screen = document.body.appendChild(document.createElement("div"));
});
afterEach(async () => {
  await act(async () => { root?.unmount(); });
  root = null; screen.remove(); vi.useRealTimers();
});

describe("Google Docs on Windows: each tool", () => {
  it.each(IN_DOCS)("$tool starts with one press and answers for exactly the highlight", async ({ tool, start, feature }) => {
    const highlight = `  ${FIRST}\n\n${SECOND}\n`;
    await openPanel(googleDoc(highlight));
    await open(tool);
    expect(desk.copies).toEqual([]);
    await press(start);
    expect(desk.copies).toEqual([highlight]);
    expect(desk.runs).toEqual([{ feature, text: highlight }]);
    expect(shown()).toContain(answerFor(feature, highlight));
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${highlight}\n\nChapter two.`);
  });

  it.each(IN_DOCS)("$tool says what the host said when nothing is highlighted, and works after that", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(""));
    await open(tool);
    await press(start);
    expect(shown()).toContain("Highlight your text first");
    expect(desk.runs).toEqual([]);
    // They highlight something and come back to the tool.
    desk.front.page.highlight = FIRST;
    await open("Performance Score");
    await open(tool);
    await press(start);
    expect(shown()).toContain(answerFor(feature, FIRST));
  });

  it("Paraphraser says to highlight text in Google Docs, and not in Notepad", async () => {
    await openPanel(googleDoc(""));
    await open("Paraphraser");
    expect(shown()).toMatch(/Google Docs.*highlight/i);
    await clickInto(notepad(NOTE));
    expect(shown()).not.toMatch(/Google Docs/);
  });

  it("shows the message for a highlight that is too long", async () => {
    await openPanel(googleDoc("a".repeat(12_001)));
    await open("Paraphraser");
    await press("Simple");
    expect(shown()).toContain("12,000");
    expect(desk.runs).toEqual([]);
  });
});

describe("Google Docs on Windows: only a press reads the highlight", () => {
  it("opening every page of the panel and waiting reads nothing", async () => {
    await openPanel(googleDoc(FIRST));
    for (const page of [...EIGHT.map((e) => e.tool), "AI Chat", "Performance Score", "AI Rewriter", "History", "GSpot", "Settings"]) {
      await open(page);
      await settle(15_000);
      expect(desk.copies, `after ${page}`).toEqual([]);
    }
  });

  it("the Spot check button, which cannot read Google Docs, reads nothing and says how to use the highlight", async () => {
    await openPanel(googleDoc(FIRST));
    const said = () => shown().split("In Google Docs, highlight").length;
    const before = said();
    await press("Spot check");
    await settle(5_000);
    expect(desk.copies).toEqual([]);
    expect(said()).toBe(before + 1);
  });

  it.each([0, 500, 1_500, 1_990, 2_010, 3_000])("Tone Detector was about to check Notepad, or was checking it, and the person clicks in Google Docs after %i ms", async (wait) => {
    await openPanel(notepad(NOTE));
    desk.hold = true;
    await open("Tone Detector");
    await settle(wait);
    await clickInto(googleDoc(FIRST));
    await settle(10_000);
    while (desk.held.length) await answerArrives();
    await settle(10_000);
    expect(desk.copies).toEqual([]);
    // Whatever was checked was the text of Notepad.
    for (const r of desk.runs) expect(r.text).toBe(NOTE);
  });

  // The host looks at the box in front first, and the panel hears of it a moment later. In between the
  // two seconds of Tone Detector are over.
  it.each([1_700, 1_900, 1_990])("Google Docs is in front after %i ms, and the panel hears it 400 ms later", async (wait) => {
    await openPanel(notepad(NOTE));
    await open("Tone Detector");
    await settle(wait);
    desk.front = googleDoc(FIRST);
    await settle(400);
    await clickInto(desk.front);
    await settle(10_000);
    expect(desk.copies).toEqual([]);
    for (const r of desk.runs) expect(r.text).toBe(NOTE);
  });

  it("the person goes back and forth between Notepad and Google Docs with Tone Detector open", async () => {
    await openPanel(notepad(NOTE));
    await open("Tone Detector");
    for (const wait of [300, 1_999, 2_001, 700, 4_500]) {
      await clickInto(googleDoc(SECOND));
      await settle(wait);
      await clickInto(notepad(`${NOTE} It took us ${wait} minutes to agree on it.`));
      await settle(wait);
    }
    await clickInto(googleDoc(SECOND));
    await settle(10_000);
    expect(desk.copies).toEqual([]);
    for (const r of desk.runs) expect(r.text).toContain(NOTE);
  });

  it.each(EIGHT.filter((e) => e.tool !== "Tone Detector"))("$tool is still working on Notepad when the person clicks in Google Docs", async ({ tool, start, feature }) => {
    await openPanel(notepad(NOTE));
    desk.hold = true;
    await open(tool);
    await press(start);
    await clickInto(googleDoc(FIRST));
    await settle(5_000);
    await answerArrives();
    await settle(10_000);
    expect(desk.copies).toEqual([]);
    expect(desk.runs).toEqual([{ feature, text: NOTE }]);
  });
});

describe("Google Docs on Windows: Replace", () => {
  it.each(REWRITERS)("$tool: Replace puts the answer where the highlight was", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    await press("Replace");
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${answerFor(feature, FIRST)}\n\nChapter two.`);
    expect(toast()).toMatch(/^Replaced/);
  });

  it.each(REWRITERS)("$tool: another sentence is highlighted now, so Replace changes nothing and says why", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST, "", `\n${SECOND}`));
    await open(tool);
    await press(start);
    desk.front.page = { before: `${FIRST}\n`, highlight: SECOND, after: "" };
    await press("Replace");
    expect(pageText(desk.front)).toBe(`${FIRST}\n${SECOND}`);
    expect(toast()).toMatch(/highlight/i);
    expect(toast()).not.toMatch(/^Replaced/);
  });

  it.each(REWRITERS)("$tool: the person is in Notepad now, so Replace changes nothing there and says why", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    await clickInto(notepad(NOTE));
    await press("Replace");
    expect(desk.front.text).toBe(NOTE);
    expect(toast()).not.toBe("");
    expect(toast()).not.toMatch(/^Replaced/);
  });

  it.each(NOTEPAD_REWRITERS)("$tool: an answer for Notepad never goes over the highlight in Google Docs", async ({ tool, start }) => {
    await openPanel(notepad(NOTE));
    await open(tool);
    await press(start);
    await clickInto(googleDoc(FIRST));
    await press("Replace");
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${FIRST}\n\nChapter two.`);
    expect(toast()).not.toBe("");
    expect(toast()).not.toMatch(/^Replaced/);
  });

  it("Show changes compares the answer with the highlight that it was made from, also after the highlight moved", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    desk.front.page.highlight = SECOND;
    await press("Show changes");
    const before = [...screen.querySelectorAll(".diff > *")].filter((n) => n.tagName !== "INS").map((n) => n.textContent).join("");
    expect(before.replace(/\s+/g, " ").trim()).toBe(FIRST);
  });
});

describe("two apps with the same words, and another app's tone", () => {
  it.each(NOTEPAD_REWRITERS)("$tool: an answer for one app never goes into another app with the same words", async ({ tool, start }) => {
    await openPanel(notepad(NOTE));
    await open(tool);
    await press(start);
    await clickInto(notepad(NOTE, "wordpad"));
    await press("Replace");
    expect(desk.front.text).toBe(NOTE);
    expect(toast()).not.toBe("");
    expect(toast()).not.toMatch(/^Replaced/);
  });

  it("Tone Detector takes Notepad's tone away when the person is in Google Docs", async () => {
    await openPanel(notepad(NOTE));
    await open("Tone Detector");
    await settle(2_500);
    expect(shown()).toContain("Calm");
    await clickInto(googleDoc(FIRST));
    await settle(10_000);
    expect(shown()).not.toContain("Calm");
    expect(desk.copies).toEqual([]);
  });

  it("Tone Detector does not show Notepad's tone when it arrives after the person went to Google Docs", async () => {
    await openPanel(notepad(NOTE));
    desk.hold = true;
    await open("Tone Detector");
    await settle(2_500);
    expect(desk.runs).toEqual([{ feature: "tone", text: NOTE }]);
    await clickInto(googleDoc(FIRST));
    await answerArrives();
    await settle(10_000);
    expect(shown()).not.toContain("Calm");
  });
});

describe("Google Docs on Windows: two runs at once", () => {
  it("two tools on two highlights: each shows, and replaces, its own", async () => {
    await openPanel(googleDoc(FIRST, "", `\n${SECOND}`));
    desk.hold = true;
    await open("Paraphraser");
    await press("Simple");
    desk.front.page = { before: `${FIRST}\n`, highlight: SECOND, after: "" };
    await open("Humanizer");
    await press("The Naturalist");
    await answerArrives(1);
    await answerArrives(0);
    expect(shown()).toContain(answerFor("humanize", SECOND));
    expect(shown()).not.toContain(answerFor("paraphrase", FIRST));
    await press("Replace");
    expect(pageText(desk.front)).toBe(`${FIRST}\n${answerFor("humanize", SECOND)}`);
  });

  // The reload button stays there while a run is on its way: the person highlights the next
  // paragraph and presses it. The first answer is the slower one.
  it.each([
    { tool: "Paraphraser", start: "Simple", feature: "paraphrase" },
    { tool: "Reader Reactions", start: "Predict reactions", feature: "reactions" },
    { tool: "Tone Detector", start: "Check highlighted text", feature: "tone" },
  ])("$tool pressed again for another highlight shows the answer for the last press", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    desk.hold = true;
    await open(tool);
    await press(start);
    desk.front.page.highlight = SECOND;
    await press("Reload");
    // A tool may also refuse the second press while it works: then there is one answer, for the first.
    const wanted = desk.runs.length === 2 ? SECOND : FIRST;
    if (desk.held.length === 2) await answerArrives(1);
    await answerArrives(0);
    expect(shown()).toContain(answerFor(feature, wanted));
  });
});

describe("other boxes on Windows stay as they were", () => {
  it.each(EIGHT.filter((e) => e.tool !== "Tone Detector"))("$tool in Notepad works on the text of the box and copies nothing", async ({ tool, start, feature }) => {
    await openPanel(notepad(NOTE));
    await open(tool);
    await press(start);
    expect(desk.runs).toEqual([{ feature, text: NOTE }]);
    expect(shown()).toContain(answerFor(feature, NOTE));
    expect(desk.copies).toEqual([]);
  });

  it("Tone Detector still checks Notepad by itself: once, two seconds after typing stops, and again after a change", async () => {
    await openPanel(notepad(NOTE));
    await open("Tone Detector");
    await settle(1_500);
    expect(desk.runs).toEqual([]);
    await settle(1_000);
    expect(desk.runs).toEqual([{ feature: "tone", text: NOTE }]);
    expect(shown()).toContain("Calm");
    await settle(20_000);
    expect(desk.runs).toHaveLength(1);
    expect(buttons().map((b) => b.textContent)).not.toContain("Check highlighted text");
    const longer = `${NOTE} We sign on Monday.`;
    desk.front = notepad(longer);
    await act(async () => { await desk.emit("host://document", { ...desk.doc(), version: 2 }); });
    await settle(2_500);
    expect(desk.runs.slice(1)).toEqual([{ feature: "tone", text: longer }]);
  });

  it("Replace in Notepad changes the whole text, or only the selected words", async () => {
    await openPanel(notepad(NOTE));
    await open("Paraphraser");
    await press("Simple");
    await press("Replace");
    expect(desk.front.text).toBe(answerFor("paraphrase", NOTE));

    const words = "the new supplier";
    const at = NOTE.indexOf(words);
    await clickInto({ ...notepad(NOTE), selection: [at, at + words.length] });
    await press("Back");
    await press("Simple");
    await press("Replace");
    expect(desk.front.text).toBe(NOTE.replace(words, answerFor("paraphrase", words)));
  });
});

describe("the Mac stays as it was", () => {
  // On the Mac GSpot reads Google Docs through its own bridge, so the text is there like in any other box.
  it("shows nothing about Google Docs in an empty box", async () => {
    await openPanel(notepad(""), MAC);
    for (const page of ["GSpot", "Tone Detector", "Paraphraser", "Humanizer"]) {
      await open(page);
      expect(shown(), page).not.toMatch(/Google Docs/);
      expect(buttons().map((b) => b.textContent)).not.toContain("Check highlighted text");
    }
    await open("Tone Detector");
    expect(shown()).toContain("Add more text to get tone insights.");
  });

  it("Tone Detector checks by itself, and Replace writes the answer", async () => {
    await openPanel(notepad(NOTE), MAC);
    await open("Tone Detector");
    await settle(2_500);
    expect(desk.runs).toEqual([{ feature: "tone", text: NOTE }]);
    await open("Humanizer");
    await press("The Naturalist");
    await press("Replace");
    expect(desk.front.text).toBe(answerFor("humanize", NOTE));
    expect(toast()).toBe("Replaced");
  });
});

// --- What a person must experience after the nine Google Docs faults ----------------------------

/** The panel folds (a click in the page) and the person opens it again with the tab or the G button. */
const foldAndReopen = async () => { await act(async () => { await desk.emit("panel://view", { view: "review" }); }); await settle(10); };
/** The text of the answer box, or "" when no answer is on the screen. */
const answerBox = () => screen.querySelector(".result-box")?.textContent ?? "";
const replaceButton = () => buttons().find((b) => /^Replace (selection|text)$/.test(b.textContent!.trim()));

describe("Translate says what it will translate", () => {
  const labels = () => buttons().map((b) => b.textContent!.trim()).filter((t) => t.startsWith("Translate ") && t !== "Translate");

  it("Google Docs: only the highlighted text; Notepad: all of it; and back", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Translate");
    expect(labels()).toEqual(["Translate highlighted text"]);
    await clickInto(notepad(NOTE));
    expect(labels()).toEqual(["Translate all"]);
    await clickInto(googleDoc(SECOND));
    expect(labels()).toEqual(["Translate highlighted text"]);
  });

  it("Notepad with selected words offers the selection, and all of it", async () => {
    const at = NOTE.indexOf("supplier");
    await openPanel({ ...notepad(NOTE), selection: [at, at + 8] });
    await open("Translate");
    expect(labels()).toEqual(["Translate selection", "Translate all"]);
  });

  it("the Mac keeps Translate all, also in an empty box", async () => {
    await openPanel(notepad(""), MAC);
    await open("Translate");
    expect(labels()).toEqual(["Translate all"]);
  });
});

describe("the panel says before Replace that formatting is lost", () => {
  const LOST = "Replace pastes plain text, so bold, links and other formatting in the highlight will be lost.";

  it.each(REWRITERS)("$tool: the sentence is there with the answer, before the person presses Replace", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    desk.note = LOST;
    await open(tool);
    expect(shown()).not.toContain(LOST);
    await press(start);
    expect(replaceButton()).toBeDefined();
    expect(shown()).toContain(LOST);
    // It stands above the button, so it is read first.
    expect(shown().indexOf(LOST)).toBeLessThan(shown().indexOf(replaceButton()!.textContent!));
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${FIRST}\n\nChapter two.`);
  });

  it.each(REWRITERS)("$tool: a highlight without formatting gets no warning, also after one that had some", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    desk.note = LOST;
    await open(tool);
    await press(start);
    await press("Back");
    desk.note = null;
    desk.front.page.highlight = SECOND;
    await press(start);
    expect(replaceButton()).toBeDefined();
    expect(shown()).not.toContain("formatting");
  });

  it.each(NOTEPAD_REWRITERS)("$tool: Notepad never gets the warning", async ({ tool, start }) => {
    await openPanel(notepad(NOTE));
    desk.note = LOST;
    await open(tool);
    await press(start);
    expect(replaceButton()).toBeDefined();
    expect(shown()).not.toContain("formatting");
  });
});

describe("an answer on the screen is still there when the panel folds and opens again", () => {
  it.each(IN_DOCS)("Google Docs, $tool: folded and opened three times", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    for (let i = 0; i < 3; i++) {
      await foldAndReopen();
      await settle(9_000);
      expect(shown()).toContain(answerFor(feature, FIRST));
    }
    expect(desk.copies).toEqual([FIRST]);
    expect(desk.runs).toHaveLength(1);
  });

  it.each(IN_DOCS)("Google Docs, $tool: folded and opened while the run is still on its way", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    desk.hold = true;
    await open(tool);
    await press(start);
    await foldAndReopen();
    await answerArrives();
    expect(shown()).toContain(answerFor(feature, FIRST));
    expect(desk.copies).toEqual([FIRST]);
    expect(desk.runs).toHaveLength(1);
  });

  it.each(EIGHT.filter((e) => e.tool !== "Tone Detector"))("Notepad, $tool: the answer stays", async ({ tool, start, feature }) => {
    await openPanel(notepad(NOTE));
    await open(tool);
    await press(start);
    await foldAndReopen();
    expect(shown()).toContain(answerFor(feature, NOTE));
    expect(desk.runs).toHaveLength(1);
  });

  it.each(REWRITERS)("$tool: Replace still works after the panel was folded", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    await foldAndReopen();
    await press("Replace");
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${answerFor(feature, FIRST)}\n\nChapter two.`);
  });

  it("the person looked into Notepad and came back to Google Docs before folding", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    await clickInto(notepad(NOTE));
    await clickInto(googleDoc(FIRST));
    await foldAndReopen();
    expect(answerBox()).toBe(answerFor("paraphrase", FIRST));
  });

  // Was a fault, fixed on 2026-12-23: the answer stays on the screen when the person clicks in another
  // box (to paste it there with Copy, for one), and folding and opening then throws it away.
  it("the person clicked into Notepad with the answer on the screen, then folded and opened", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    await clickInto(notepad(NOTE));
    expect(answerBox()).toBe(answerFor("paraphrase", FIRST));
    await foldAndReopen();
    expect(answerBox()).toBe(answerFor("paraphrase", FIRST));
  });

  // Was a fault, fixed on 2026-12-23: AI Chat's replies are gone after the panel folds and opens.
  it("an AI Chat reply is still there", async () => {
    await openPanel(googleDoc(FIRST));
    await open("AI Chat");
    await press("Summarize this page");
    expect(shown()).toContain("Summarize this page.");
    await foldAndReopen();
    expect(shown()).toContain("Summarize this page.");
  });

  it("with no answer on the screen, opening shows the suggestions as before", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await foldAndReopen();
    expect(buttons().map((b) => b.textContent)).not.toContain("Simple");
    await open("Paraphraser");
    await press("Simple");
    await press("Back");
    await foldAndReopen();
    expect(buttons().map((b) => b.textContent)).not.toContain("Simple");
  });
});

describe("when Replace could not do anything, the panel says why", () => {
  const REASONS = [
    "Replace would delete the picture in this highlight, so highlight only text and start the tool again, or press Copy and paste it yourself.",
    "Replace would break the table, so highlight text inside one cell and start the tool again, or press Copy and paste it yourself.",
    "This document did not take the new text. Check that you can edit it, and that it is not in Viewing mode.",
    "Another program is using the clipboard. Try again.",
  ];

  it.each(REASONS)("the whole sentence of the host, long enough to read it: %s", async (reason) => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    desk.refusal = reason;
    await press("Replace");
    expect(toast()).toBe(reason);
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${FIRST}\n\nChapter two.`);
    // A slow reader: 25 characters a second.
    await settle(reason.length * 40 - 100);
    expect(toast()).toBe(reason);
    await settle(60_000);
    expect(toast()).toBe("");
    // The answer is still there for Copy.
    expect(answerBox()).toBe(answerFor("paraphrase", FIRST));
  });

  it.each(REWRITERS)("$tool: GSpot is not in the document any more", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    await act(async () => { await desk.emit("host://document", desk.doc(false)); });
    await settle(10);
    await press("Replace");
    expect(toast()).toMatch(/Nothing changed.*not in your document.*Click in it/);
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${FIRST}\n\nChapter two.`);
  });

  it("a second Replace says why again, also right after the first", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    desk.refusal = REASONS[3]!;
    await press("Replace");
    await settle(2_000);
    desk.refusal = REASONS[2]!;
    await press("Replace");
    await settle(2_000);
    expect(toast()).toBe(REASONS[2]);
  });
});

const attach = "Attach the current selection";
const composer = () => screen.querySelector<HTMLTextAreaElement>(".chat__input")!;
async function type(text: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
  await act(async () => { set.call(composer(), text); composer().dispatchEvent(new Event("input", { bubbles: true })); });
}
const pressEnter = async () => { await act(async () => { composer().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); }); await settle(10); };

describe("AI Chat in Google Docs uses the highlight, and only on a press", () => {
  const highlight = `${FIRST}\n\n${SECOND}`;

  it("Summarize this page sends the whole highlight", async () => {
    await openPanel(googleDoc(highlight));
    await open("AI Chat");
    expect(desk.copies).toEqual([]);
    await press("Summarize this page");
    expect(desk.copies).toEqual([highlight]);
    expect(desk.chats).toEqual([`Summarize this page.\n\n${highlight}`]);
  });

  it("the attach button puts the whole highlight after what the person typed", async () => {
    await openPanel(googleDoc(highlight));
    await open("AI Chat");
    await type("What is this about?");
    expect(desk.copies).toEqual([]);
    await press(attach);
    expect(composer().value).toBe(`What is this about?\n\n${highlight}`);
    await pressEnter();
    expect(desk.chats).toEqual([`What is this about?\n\n${highlight}`]);
    expect(desk.copies).toEqual([highlight]);
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${highlight}\n\nChapter two.`);
  });

  it.each(["Summarize this page", attach])("%s with nothing highlighted sends nothing and says so", async (label) => {
    await openPanel(googleDoc(""));
    await open("AI Chat");
    await press(label);
    expect(desk.chats).toEqual([]);
    expect(composer().value).toBe("");
    expect(toast()).toContain("Highlight your text first");
  });

  it("opening AI Chat, waiting, typing and sending read nothing from the document", async () => {
    await openPanel(googleDoc(highlight));
    await open("AI Chat");
    await settle(30_000);
    await type("Hello");
    await pressEnter();
    expect(desk.chats).toEqual(["Hello"]);
    expect(desk.copies).toEqual([]);
  });

  it("Notepad: attach takes the selected words, Summarize reads no highlight", async () => {
    const box = notepad(NOTE);
    box.selection = [0, 9];
    await openPanel(box);
    await open("AI Chat");
    await press(attach);
    expect(composer().value).toBe(NOTE.slice(0, 9));
    await press("Summarize this page");
    expect(desk.chats).toEqual(["Summarize this page."]);
    expect(desk.copies).toEqual([]);
  });
});

describe("Replace under an answer for Google Docs", () => {
  const WHY = "Replace would break the table, so highlight text inside one cell and start the tool again, or press Copy and paste it yourself.";

  it.each(REWRITERS)("$tool: a double click asks the host once, and the text changes once", async ({ tool, start, feature }) => {
    await openPanel(googleDoc(FIRST));
    await open(tool);
    await press(start);
    desk.holdReplace = true;
    const b = replaceButton()!;
    await act(async () => { b.click(); });
    await settle(120);
    await act(async () => { b.click(); });
    await settle(10);
    while (desk.held.length) await answerArrives();
    expect(desk.replaces).toBe(1);
    expect(pageText(desk.front)).toBe(`Chapter one.\n\n${answerFor(feature, FIRST)}\n\nChapter two.`);
  });

  it.each(REWRITERS)("$tool: a refused highlight disables the button and says why before any press", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    desk.blocked = true;
    desk.note = WHY;
    await open(tool);
    await press(start);
    expect(replaceButton()!.disabled).toBe(true);
    expect(shown()).toContain(WHY);
    await act(async () => { replaceButton()!.click(); });
    await settle(10);
    expect(desk.replaces).toBe(0);
    expect(buttons().find((b) => b.textContent!.trim() === "Copy")?.disabled).toBe(false);
  });

  it.each(REWRITERS)("$tool: a warning alone leaves the button usable", async ({ tool, start }) => {
    await openPanel(googleDoc(FIRST));
    desk.note = "Replace pastes plain text, so links will be lost.";
    await open(tool);
    await press(start);
    expect(replaceButton()!.disabled).toBe(false);
    expect(shown()).toContain(desk.note);
  });
});

describe("AI Chat: one press, one read", () => {
  it("a second press on the attach button while the first still reads attaches the highlight once", async () => {
    await openPanel(googleDoc(FIRST));
    await open("AI Chat");
    desk.hold = true;
    await press(attach);
    await press(attach);
    while (desk.held.length) await answerArrives();
    expect(desk.copies).toEqual([FIRST]);
    expect(composer().value).toBe(FIRST);
  });

  it("the attach button works again, after a read that found nothing and after one that did", async () => {
    await openPanel(googleDoc(""));
    await open("AI Chat");
    await press(attach);
    desk.front.page.highlight = FIRST;
    await press(attach);
    desk.front.page.highlight = SECOND;
    await press(attach);
    expect(composer().value).toBe(`${FIRST}\n\n${SECOND}`);
  });

  it("says in Google Docs that only the highlight is read, and not in Notepad", async () => {
    const hint = "chat reads only the highlight";
    await openPanel(googleDoc(FIRST));
    await open("AI Chat");
    expect(shown()).toContain(hint);
    await clickInto(notepad(NOTE));
    expect(shown()).not.toContain(hint);
  });
});

// --- After the six faults of 2026-12-24 ------------------------------------------------------

/** A small random generator with a fixed seed (mulberry32), so that a failure comes back. */
function seeded(seed: number): (n: number) => number {
  return (n) => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (((t ^ (t >>> 14)) >>> 0) % 4294967296) % n;
  };
}

describe("a finished Replace is called Replaced, however it was written", () => {
  it.each(["paste", "ax"] as const)("Notepad, written by %s", async (method) => {
    for (const { tool, start } of NOTEPAD_REWRITERS) {
      await openPanel(notepad(NOTE));
      desk.method = method;
      await open(tool);
      await press(start);
      await press("Replace");
      expect(toast(), tool).toBe("Replaced");
      await act(async () => { root!.unmount(); });
      root = null;
    }
  });

  it("Google Docs", async () => {
    await openPanel(googleDoc(FIRST));
    await open("Paraphraser");
    await press("Simple");
    await press("Replace");
    expect(toast()).toBe("Replaced");
  });

  it("gd7_every_finished_replace_is_called_replaced (seed 21)", async () => {
    const r = seeded(21);
    for (let round = 0; round < 24; round++) {
      const docs = r(2) === 0;
      const agent = docs || r(2) === 0 ? WINDOWS : MAC;
      const i = r(3);
      const { tool, start } = (docs ? REWRITERS : NOTEPAD_REWRITERS)[i]!;
      const method = (["paste", "ax", null] as const)[r(3)]!;
      await openPanel(docs ? googleDoc(FIRST) : notepad(NOTE), agent);
      desk.method = method;
      await open(tool);
      await press(start);
      await press("Replace");
      const why = `round ${round}: ${tool}, docs ${docs}, ${agent === MAC ? "Mac" : "Windows"}, ${method}`;
      expect(desk.sent, why).toHaveLength(1);
      expect(toast(), why).toBe("Replaced");
      await act(async () => { root!.unmount(); });
      root = null;
    }
  });
});

describe("the panel shows the host's text as it is, and Replace sends what is shown", () => {
  it("gd1_the_panel_shows_and_sends_the_text_of_the_host_line_end_for_line_end (seed 22)", async () => {
    const r = seeded(22);
    const WORDS = ["Ann", "Mill Road", "a  b", "<b>", "&amp;", "* item", "Grüße", "😀", "2.", "# no heading"];
    for (let round = 0; round < 18; round++) {
      const lines = Array.from({ length: 1 + r(4) }, () => Array.from({ length: 1 + r(3) }, () => WORDS[r(WORDS.length)]).join(" "));
      const answer = lines.reduce((all, line) => all + (r(4) === 0 ? "\n\n" : "\n") + line);
      const { tool, start } = REWRITERS[r(3)]!;
      await openPanel(googleDoc(FIRST));
      desk.answer = answer;
      await open(tool);
      await press(start);
      const why = `round ${round}: ${tool} ${JSON.stringify(answer)}`;
      expect(answerBox(), why).toBe(answer);
      await press("Replace");
      expect(desk.sent, why).toEqual([answer]);
      expect(pageText(desk.front), why).toBe(`Chapter one.\n\n${answer}\n\nChapter two.`);
      await act(async () => { root!.unmount(); });
      root = null;
    }
  });
});
