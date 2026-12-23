/** The webview's OS. Windows (WebView2) needs no Accessibility grant, so its UI hides that control. */
export const IS_WINDOWS = typeof navigator !== "undefined" && /Windows/i.test(navigator.userAgent);

/** Google Docs draws its text: on Windows GSpot reads it only by copying the highlight. */
export const DOCS_HINT = "In Google Docs, highlight your text, then use Paraphraser, Humanizer, Translate, Explain It, Tone Detector, Reader Reactions, AI Detector or Plagiarism.";

/** The box reads as empty, as Google Docs does on Windows: a tool can only work on the highlight. */
export const readsOnlyHighlight = (text: string) => IS_WINDOWS && text === "";
