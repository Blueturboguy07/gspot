/** The webview's OS. Windows (WebView2) needs no Accessibility grant, so its UI hides that control. */
export const IS_WINDOWS = typeof navigator !== "undefined" && /Windows/i.test(navigator.userAgent);

/** Google Docs draws its text: on Windows GSpot reads it only by copying the highlight. */
export const DOCS_HINT = "In Google Docs, highlight your text, then use Paraphraser, Humanizer or Tone Detector.";
